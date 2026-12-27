//! Primitive fitting and classification of a set of facets (js/gaussMap.js).
//!
//! Each primitive has a closed-form fit, refined by Levenberg-Marquardt on the region's vertices (which lie ON the
//! surface for a CAD tessellation; centroids do not), with Cauchy re-weighting so a few stray facets do not drag
//! the fit. Several starts are refined and the one that explains both positions and normals best is kept
//! (refine_best). `classify` fits every type and takes the simplest one within 1% of the region's extent.

use super::geom::*;
use super::mesh::{Mesh, exact_key};
use super::par::par_map;
use super::surface::{Kind, Surface};
use cad_geom::det::DetMath;
use solidcraft_math::sort::SliceSort as _;
use std::collections::HashMap;
use std::sync::Mutex;

/// A fitted surface. `residual` is the weighted RMS distance of the region's vertices.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    pub surface: Surface,
    pub residual: f64,
    /// The cone's combined position + normal cost; infinite when the fitter has none.
    pub score: f64,
    /// The cone's axis cost (spread of the normals' angle to the axis); infinite when none.
    pub axis_cost: f64,
    /// A start for refinement only, never a result itself.
    pub start_only: bool,
    /// residual / the region's extent (set by fit_region_as and classify).
    pub rel_residual: f64,
}

impl Fit {
    fn new(surface: Surface, residual: f64) -> Fit {
        Fit { surface, residual, score: f64::INFINITY, axis_cost: f64::INFINITY, start_only: false, rel_residual: f64::INFINITY }
    }
    fn start(surface: Surface) -> Fit {
        Fit { start_only: true, ..Fit::new(surface, f64::INFINITY) }
    }
    pub fn kind(&self) -> Kind {
        self.surface.kind()
    }
}

/// A region's facets (centroids, normals, areas) and its distinct vertices (area-weighted).
pub struct Gather {
    pub n: usize,
    pub p: Vec<V3>,
    pub nn: Vec<V3>,
    pub w: Vec<f64>,
    pub wsum: f64,
    pub vp: Vec<V3>,
    pub vw: Vec<f64>,
    pub vwsum: f64,
    /// The positional sample's weighted centre (positional): every fit of the region starts from it.
    pmean: V3,
    /// Median |k1| over the region: the torus fitter's tube-radius hint.
    pub kmajor: Option<f64>,
    /// What a cone fit needs whatever the axis: found once.
    cone: std::sync::OnceLock<ConeBase>,
}

pub fn gather(tris: &[usize], mesh: &Mesh) -> Gather {
    let n = tris.len();
    let mut p = Vec::with_capacity(n);
    let mut nn = Vec::with_capacity(n);
    let mut w = Vec::with_capacity(n);
    let mut wsum = 0.0;
    for &t in tris {
        p.push(mesh.centroids[t]);
        nn.push(mesh.normals[t]);
        w.push(mesh.areas[t]);
        wsum += mesh.areas[t];
    }
    let mut index: HashMap<[u64; 3], usize> = HashMap::new();
    let mut vp: Vec<V3> = Vec::new();
    let mut vw: Vec<f64> = Vec::new();
    for (i, &t) in tris.iter().enumerate() {
        for k in 0..3 {
            let q = mesh.corner(t, k);
            match index.get(&exact_key(q)) {
                Some(&j) => vw[j] += w[i] / 3.0,
                None => {
                    index.insert(exact_key(q), vp.len());
                    vp.push(q);
                    vw.push(w[i] / 3.0);
                }
            }
        }
    }
    let vwsum = vw.iter().sum();
    let c = &mesh.curvature;
    let mut a: Vec<f64> = tris.iter().filter(|&&t| c.valid[t]).map(|&t| c.k1[t].abs()).collect();
    let kmajor = if a.len() >= 3 {
        a.sort_by_erased(|x, y| cmp_f64(*x, *y));
        Some(a[a.len() / 2])
    } else {
        None
    };
    let pmean = if vp.is_empty() { wmean(&p, &w, wsum) } else { wmean(&vp, &vw, vwsum) };
    Gather { n, p, nn, w, wsum, vp, vw, vwsum, pmean, kmajor, cone: Default::default() }
}

/// The positional sample: the region's vertices.
struct Pos<'a> {
    p: &'a [V3],
    w: &'a [f64],
    wsum: f64,
}
impl<'a> Pos<'a> {
    fn n(&self) -> usize {
        self.p.len()
    }
}
fn positional(g: &Gather) -> Pos<'_> {
    if !g.vp.is_empty() { Pos { p: &g.vp, w: &g.vw, wsum: g.vwsum } } else { Pos { p: &g.p, w: &g.w, wsum: g.wsum } }
}

fn fit_plane(g: &Gather) -> Fit {
    let pos = positional(g);
    let origin = g.pmean;
    let (_, vectors) = eigen3(wcov(pos.p, pos.w, pos.wsum, origin));
    let mut normal = vectors[0];
    let mean_n = wmean(&g.nn, &g.w, g.wsum);
    if dot(normal, mean_n) < 0.0 {
        normal = neg(normal);
    }
    let mut e = 0.0;
    for (q, &w) in pos.p.iter().zip(pos.w) {
        let d = dot(sub(*q, origin), normal);
        e += w * d * d;
    }
    Fit::new(Surface::Plane { origin, normal }, (e / pos.wsum).sqrt())
}

fn fit_cylinder(g: &Gather, axis: V3) -> Option<Fit> {
    let pos = positional(g);
    let origin = g.pmean;
    let xh = perp(axis);
    let yh = normalize(cross(axis, xh));
    let mut a = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    let mut uu = Vec::with_capacity(pos.n());
    let mut vv = Vec::with_capacity(pos.n());
    for (q, &w) in pos.p.iter().zip(pos.w) {
        let d = sub(*q, origin);
        let z = dot(d, axis);
        let r = sub(d, scale(axis, z));
        let (u, v) = (dot(r, xh), dot(r, yh));
        uu.push(u);
        vv.push(v);
        let row = [2.0 * u, 2.0 * v, 1.0];
        let rhs = u * u + v * v;
        for j in 0..3 {
            b[j] += w * rhs * row[j];
            for k in 0..3 {
                a[j][k] += w * row[j] * row[k];
            }
        }
    }
    let sol = solve3(a, b)?;
    let r2 = sol[2] + sol[0] * sol[0] + sol[1] * sol[1];
    if !(r2 > 0.0) || !r2.is_finite() {
        return None;
    }
    let radius = r2.sqrt();
    let point = add(origin, add(scale(xh, sol[0]), scale(yh, sol[1])));
    let mut e = 0.0;
    for i in 0..pos.n() {
        let d = ((uu[i] - sol[0]).det_powi(2) + (vv[i] - sol[1]).det_powi(2)).sqrt() - radius;
        e += pos.w[i] * d * d;
    }
    Some(Fit::new(Surface::Cylinder { axis, point, radius }, (e / pos.wsum).sqrt()))
}

/// The point every facet's tangent plane passes through (least squares): a cone's apex.
fn cone_apex_from_planes(g: &Gather) -> Option<V3> {
    let mut a = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    for i in 0..g.n {
        let w = g.w[i];
        let r = g.nn[i];
        let d = dot(r, g.p[i]);
        for j in 0..3 {
            b[j] += w * d * r[j];
            for k in 0..3 {
                a[j][k] += w * r[j] * r[k];
            }
        }
    }
    solve3(a, b).filter(|x| finite3(*x))
}

const TRIM_FRACTION: f64 = 0.2;
const MAX_HALF: f64 = 1.5533; // 89 degrees

/// A cone's axis cost: the spread of the normals' angle to the axis (the variance of n . axis), without the 20%
/// furthest from its mean on 8 facets or more. It depends on the axis alone, so the axis search ranks a candidate
/// by it before fitting the cone (refine_axis).
#[allow(clippy::needless_range_loop)] // weights and values of parallel arrays, summed in order
fn axis_spread(g: &Gather, ax: V3) -> f64 {
    let along: Vec<f64> = g.nn.iter().map(|&n| dot(n, ax)).collect();
    let (mut sd, mut sdd) = (0.0, 0.0);
    for i in 0..g.n {
        let a = along[i];
        sd += g.w[i] * a;
        sdd += g.w[i] * a * a;
    }
    let var_na = (sdd / g.wsum - (sd / g.wsum).det_powi(2)).max(0.0);
    if g.n < 8 {
        return var_na;
    }
    // the `keep` nearest the mean (ties in index order), summed in index order
    let mean = sd / g.wsum;
    let keep = 4usize.max((g.n as f64 * (1.0 - TRIM_FRACTION)).floor() as usize);
    let off = |i: usize| (along[i] - mean).abs();
    let mut offs: Vec<f64> = (0..g.n).map(off).collect();
    let last = *offs.select_nth_unstable_by(keep - 1, f64::total_cmp).1;
    let mut ties = keep - offs[..keep].iter().filter(|&&o| o < last).count();
    let (mut tw, mut ts, mut tss) = (0.0, 0.0, 0.0);
    for i in 0..g.n {
        let o = off(i);
        if o > last || (o == last && ties == 0) {
            continue;
        }
        if o == last {
            ties -= 1;
        }
        let a = along[i];
        tw += g.w[i];
        ts += g.w[i] * a;
        tss += g.w[i] * a * a;
    }
    if tw > 0.0 { (tss / tw - (ts / tw).det_powi(2)).max(0.0) } else { var_na }
}

/// What a cone fit needs of a region whatever the axis (Gather::cone): its centre, the point its facets' tangent
/// planes pass through and how nearly they do (x the extent), and its spread round the centre.
#[derive(Clone, Copy)]
struct ConeBase {
    origin: V3,
    plane_apex: Option<V3>,
    concur: f64,
    scl: f64,
}

fn cone_base(g: &Gather) -> ConeBase {
    let pos = positional(g);
    let origin = g.pmean;
    let plane_apex = cone_apex_from_planes(g);
    let mut concur = f64::INFINITY;
    if let Some(pa) = plane_apex {
        let (mut acc, mut accw, mut ext) = (0.0, 0.0, 0.0f64);
        for i in 0..g.n {
            acc += g.w[i] * dot(g.nn[i], sub(pa, g.p[i])).abs();
            accw += g.w[i];
            ext = ext.max(norm(sub(g.p[i], origin)));
        }
        if accw > 0.0 && ext > 0.0 {
            concur = (acc / accw) / ext;
        }
    }
    let s2: f64 = (0..pos.n()).map(|i| pos.w[i] * dot(sub(pos.p[i], origin), sub(pos.p[i], origin))).fold(0.0, |a, b| a + b);
    let s = (s2 / pos.wsum).sqrt();
    ConeBase { origin, plane_apex, concur, scl: if s > 0.0 { s } else { 1.0 } }
}

/// Axial coordinate and distance from the axis of `q`.
fn axial(q: V3, axis: V3, origin: V3) -> (f64, f64) {
    let d = sub(q, origin);
    let z = dot(d, axis);
    (z, norm(sub(d, scale(axis, z))))
}

/// `spread`: axis_spread(g, axis), when the caller has it.
fn fit_cone(g: &Gather, axis: V3, spread: Option<f64>) -> Option<Fit> {
    let pos = positional(g);
    let ConeBase { origin, plane_apex, concur, scl } = *g.cone.get_or_init(|| cone_base(g));
    let mut s_abs = 0.0;
    for i in 0..g.n {
        s_abs += g.w[i] * dot(g.nn[i], axis).abs();
    }
    let mut angles = vec![(s_abs / g.wsum).clamp(0.0, 1.0).det_asin()];
    if let Some(pa) = plane_apex.filter(|_| pos.n() >= 3 && concur < 1e-4) {
        for sgn in [1.0, -1.0] {
            let (mut acc, mut accw) = (0.0, 0.0);
            for i in 0..pos.n() {
                let d = sub(pos.p[i], pa);
                let l = norm(d);
                if !(l > 1e-14) {
                    continue;
                }
                let c = sgn * dot(d, axis) / l;
                acc += pos.w[i] * c.clamp(-1.0, 1.0).det_acos();
                accw += pos.w[i];
            }
            if accw > 0.0 {
                let a = acc / accw;
                if a > 1e-4 && a < MAX_HALF {
                    angles.push(a);
                    break;
                }
            }
        }
    }
    let mut best: Option<(V3, V3, f64)> = None;
    let mut best_cost = f64::INFINITY;
    for &cand in &angles {
        if !(cand > 1e-4) || cand > MAX_HALF {
            continue;
        }
        let tan_a = cand.det_tan();
        let (ca, sa) = (cand.det_cos(), cand.det_sin());
        for sg in [1.0, -1.0] {
            let cnd = scale(axis, sg);
            let mut z0 = 0.0;
            for i in 0..pos.n() {
                let (z, r) = axial(pos.p[i], cnd, origin);
                z0 += pos.w[i] * (z - r / tan_a);
            }
            z0 /= pos.wsum;
            let axial_apex = add(origin, scale(cnd, z0));
            for ap in plane_apex.into_iter().chain([axial_apex]) {
                let mut e = 0.0;
                for i in 0..pos.n() {
                    let (z, r) = axial(pos.p[i], cnd, ap);
                    let d = r * ca - z * sa;
                    e += pos.w[i] * d * d;
                }
                if e < best_cost {
                    best_cost = e;
                    best = Some((cnd, ap, cand));
                }
            }
        }
    }
    let (ax, apex, half) = best?;
    if !finite3(apex) {
        return None;
    }
    let (ca, sa) = (half.det_cos(), half.det_sin());
    let e = best_cost;
    let mut en = 0.0;
    for i in 0..g.n {
        let pp = sub(g.p[i], apex);
        let z = dot(pp, ax);
        let mut r = sub(pp, scale(ax, z));
        let rn = norm(r);
        if rn > 1e-12 {
            r = scale(r, 1.0 / rn);
        }
        let nrm = sub(scale(r, ca), scale(ax, sa));
        let c = dot(g.nn[i], nrm);
        en += g.w[i] * (1.0 - c * c).max(0.0);
    }
    // the same for -axis
    let var_na = spread.unwrap_or_else(|| axis_spread(g, ax));
    let mut fit = Fit::new(Surface::Cone { axis: ax, apex, half_angle: half }, (e / g.wsum).sqrt());
    fit.score = (e / pos.wsum + scl * scl * (en / g.wsum)).sqrt();
    fit.axis_cost = var_na;
    Some(fit)
}

/// The centre of the circle the tube's spine (P - s N) runs round, in the plane across `axis`.
fn spine_centre(g: &Gather, s: f64, axis: V3, m: V3) -> Option<V3> {
    let e1 = perp(axis);
    let e2 = cross(axis, e1);
    let mut a = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    for i in 0..g.n {
        let d = sub(sub(g.p[i], scale(g.nn[i], s)), m);
        let (u, v, w) = (dot(d, e1), dot(d, e2), g.w[i]);
        let row = [u, v, 1.0];
        let rhs = -(u * u + v * v);
        for r in 0..3 {
            for c in 0..3 {
                a[r][c] += w * row[r] * row[c];
            }
            b[r] += w * row[r] * rhs;
        }
    }
    let x = solve3(a, b).filter(|x| finite3(*x))?;
    let (cu, cv) = (-x[0] / 2.0, -x[1] / 2.0);
    Some(add(m, add(scale(e1, cu), scale(e2, cv))))
}

#[derive(Clone, Copy)]
struct Probe {
    planar: f64,
    axis: V3,
    centre: V3,
    r: f64,
    sgn: f64,
}

fn golden(lo: f64, hi: f64, tol: f64, iters: usize, f: &dyn Fn(f64) -> f64) -> f64 {
    let phi = 0.6180339887;
    let (mut a, mut b) = (lo, hi);
    let (mut c1, mut c2) = (b - phi * (b - a), a + phi * (b - a));
    let (mut f1, mut f2) = (f(c1), f(c2));
    let mut it = 0;
    while it < iters && b - a > tol {
        if f1 < f2 {
            b = c2;
            c2 = c1;
            f2 = f1;
            c1 = b - phi * (b - a);
            f1 = f(c1);
        } else {
            a = c1;
            c1 = c2;
            f1 = f2;
            c2 = a + phi * (b - a);
            f2 = f(c2);
        }
        it += 1;
    }
    0.5 * (a + b)
}

/// Torus: offset every facet inward by the tube radius r and the points land on a circle (planar); scan r for the
/// flattest offset cloud, then the major radius from the spine; several starts are refined.
#[allow(clippy::needless_range_loop)] // weights and values of parallel arrays, summed in order
fn fit_torus(g: &Gather) -> Option<Fit> {
    let pos = positional(g);
    let origin = wmean(&g.p, &g.w, g.wsum);
    let mut ext = 0.0f64;
    for q in &g.p {
        ext = ext.max(norm(sub(*q, origin)));
    }
    if !(ext > 0.0) {
        return None;
    }
    let probe = |r: f64, sgn: f64| -> Probe {
        let q = |i: usize| sub(g.p[i], scale(g.nn[i], sgn * r));
        let m = wmean_by(q, &g.w, g.wsum);
        let (values, vectors) = eigen3(wcov_by(q, &g.w, g.wsum, m));
        Probe { planar: values[0].max(0.0).sqrt(), axis: vectors[0], centre: m, r, sgn }
    };
    let hint = g.kmajor.filter(|k| *k > 1e-12).map(|k| 1.0 / k);
    let mut best: Option<Probe> = None;
    let mut minima: Vec<Probe> = Vec::new();
    for sgn in [1.0, -1.0] {
        let lo = match hint {
            Some(h) => (0.02 * ext).max(0.5 * h),
            None => 0.02 * ext,
        };
        let hi = match hint {
            Some(h) => (4.0 * ext).min(2.0 * h),
            None => 2.0 * ext,
        };
        if !(hi > lo) {
            continue;
        }
        let steps = 48;
        let mut scan = Vec::with_capacity(steps + 1);
        let mut bi: Option<Probe> = None;
        for i in 0..=steps {
            let r = lo + (hi - lo) * (i as f64 / steps as f64);
            let pr = probe(r, sgn);
            if bi.is_none_or(|b| pr.planar < b.planar) {
                bi = Some(pr);
            }
            scan.push(pr);
        }
        for i in 1..steps {
            if scan[i].planar <= scan[i - 1].planar && scan[i].planar <= scan[i + 1].planar {
                minima.push(scan[i]);
            }
        }
        let Some(bi) = bi else { continue };
        let span = (hi - lo) / steps as f64;
        let r = golden(lo.max(bi.r - span), hi.min(bi.r + span), 1e-9 * ext, 40, &|x| probe(x, sgn).planar);
        let pr = probe(r, sgn);
        if best.is_none_or(|b| pr.planar < b.planar) {
            best = Some(pr);
        }
    }
    let best = best?;
    if !(best.r > 0.0) {
        return None;
    }
    let ax = normalize(best.axis);
    let c0 = spine_centre(g, best.sgn * best.r, ax, best.centre).unwrap_or(best.centre);
    let np = pos.n();
    let mut rho = vec![0.0; np];
    let mut zz = vec![0.0; np];
    let mut w_all = 0.0;
    for i in 0..np {
        let d = sub(pos.p[i], c0);
        let z = dot(d, ax);
        rho[i] = norm(sub(d, scale(ax, z)));
        zz[i] = z;
        w_all += pos.w[i];
    }
    let tube = |rr: f64, i: usize| ((rho[i] - rr).det_powi(2) + zz[i] * zz[i]).sqrt();
    let spread = |rr: f64| {
        let (mut sd, mut sdd) = (0.0, 0.0);
        for i in 0..np {
            let d = tube(rr, i);
            sd += pos.w[i] * d;
            sdd += pos.w[i] * d * d;
        }
        let mean = sd / w_all;
        (mean, (sdd / w_all - mean * mean).max(0.0))
    };
    let misfit = |rr: f64, rfix: f64| {
        let mut e = 0.0;
        for i in 0..np {
            let d = tube(rr, i) - rfix;
            e += pos.w[i] * d * d;
        }
        e / w_all
    };
    let mut r0 = 0.0;
    for i in 0..np {
        r0 += pos.w[i] * rho[i];
    }
    r0 /= w_all;
    let mut candidates: Vec<(f64, f64)> = Vec::new();
    {
        let big_r = golden((r0 - 2.0 * best.r).max(1e-12), r0 + 2.0 * best.r, 1e-12 * ext, 60, &|x| spread(x).1);
        candidates.push((big_r, spread(big_r).0));
    }
    if let Some(h) = hint {
        let big_r = golden((r0 - 2.0 * h).max(1e-12), r0 + 2.0 * h, 1e-12 * ext, 60, &|x| misfit(x, h));
        candidates.push((big_r, h));
    }
    let mut chosen: Option<(f64, f64)> = None;
    let mut best_e = f64::INFINITY;
    for &(big_r, r) in &candidates {
        if !(big_r > 0.0) || !(r > 0.0) || !big_r.is_finite() || !r.is_finite() || r >= big_r {
            continue;
        }
        let e = misfit(big_r, r);
        if e < best_e {
            best_e = e;
            chosen = Some((big_r, r));
        }
    }
    let fit = chosen.map(|(big_r, r)| {
        let (mut e, mut ws) = (0.0, 0.0);
        for i in 0..np {
            let d = tube(big_r, i) - r;
            e += pos.w[i] * d * d;
            ws += pos.w[i];
        }
        Fit::new(Surface::Torus { axis: ax, center: c0, major: big_r, minor: r }, (e / ws).sqrt())
    });
    // more starts: the other flat offsets, the curvature's tube radius, the candidates above
    let mut starts: Vec<Fit> = Vec::new();
    minima.sort_by_erased(|a, b| cmp_f64(a.planar, b.planar));
    let mut tube_starts: Vec<Probe> = minima.into_iter().take(4).collect();
    if let Some(h) = hint {
        for sgn in [1.0, -1.0] {
            tube_starts.push(probe(h, sgn));
        }
    }
    for m in tube_starts {
        let axm = normalize(m.axis);
        let cm = spine_centre(g, m.sgn * m.r, axm, m.centre).unwrap_or(m.centre);
        let mut rm = 0.0;
        for i in 0..g.n {
            let d = sub(sub(g.p[i], scale(g.nn[i], m.sgn * m.r)), cm);
            let z = dot(d, axm);
            rm += g.w[i] * (dot(d, d) - z * z).max(0.0).sqrt();
        }
        rm /= g.wsum;
        if rm > 0.0 && rm.is_finite() {
            starts.push(Fit::start(Surface::Torus { axis: axm, center: cm, major: rm, minor: m.r }));
        }
    }
    for &(big_r, r) in &candidates {
        if big_r > 0.0 && r > 0.0 && big_r.is_finite() && r.is_finite() {
            starts.push(Fit::start(Surface::Torus { axis: ax, center: c0, major: big_r, minor: r }));
        }
    }
    let mut all: Vec<Fit> = fit.into_iter().collect();
    all.extend(starts);
    refine_best(g, &pos, all, false).or(fit)
}

fn fit_sphere(g: &Gather) -> Option<Fit> {
    // the point nearest every facet's normal line, then (better on vertices) an algebraic sphere through them
    let mut a = [[0.0; 3]; 3];
    let mut b = [0.0; 3];
    for i in 0..g.n {
        let w = g.w[i];
        let n = g.nn[i];
        let pm = [
            [1.0 - n[0] * n[0], -n[0] * n[1], -n[0] * n[2]],
            [-n[1] * n[0], 1.0 - n[1] * n[1], -n[1] * n[2]],
            [-n[2] * n[0], -n[2] * n[1], 1.0 - n[2] * n[2]],
        ];
        for r in 0..3 {
            for c in 0..3 {
                a[r][c] += w * pm[r][c];
                b[r] += w * pm[r][c] * g.p[i][c];
            }
        }
    }
    let mut centre = solve3(a, b)?;
    let pos = positional(g);
    if pos.n() >= 4 {
        let mut m = [[0.0; 4]; 4];
        let mut rhs = [0.0; 4];
        for i in 0..pos.n() {
            let w = pos.w[i];
            let q = pos.p[i];
            let row = [2.0 * q[0], 2.0 * q[1], 2.0 * q[2], 1.0];
            let val = dot(q, q);
            for r in 0..4 {
                rhs[r] += w * val * row[r];
                for c in 0..4 {
                    m[r][c] += w * row[r] * row[c];
                }
            }
        }
        if let Some(sol) = solve_scaled::<4>(m, rhs) {
            let r2 = sol[3] + sol[0] * sol[0] + sol[1] * sol[1] + sol[2] * sol[2];
            if r2 > 0.0 && r2.is_finite() {
                centre = [sol[0], sol[1], sol[2]];
            }
        }
    }
    let (mut radius, mut rw) = (0.0, 0.0);
    for i in 0..pos.n() {
        radius += pos.w[i] * norm(sub(pos.p[i], centre));
        rw += pos.w[i];
    }
    radius = if rw > 0.0 { radius / rw } else { 0.0 };
    if !(radius > 1e-9) || !radius.is_finite() {
        return None;
    }
    let (mut e, mut ew) = (0.0, 0.0);
    for i in 0..pos.n() {
        let d = norm(sub(pos.p[i], centre)) - radius;
        e += pos.w[i] * d * d;
        ew += pos.w[i];
    }
    Some(Fit::new(Surface::Sphere { center: centre, radius }, (e / ew.max(1e-30)).sqrt()))
}

// ── refinement ───────────────────────────────────────────────────────────────

/// Levenberg-Marquardt on residuals `resid(x, out)` with a forward-difference Jacobian: lm, made for each count of
/// parameters (1 to MAX_PARAMS) so its loops over them are fixed-length (unrolled, vectorized); None for more.
pub(crate) fn levenberg_marquardt(
    x0: &[f64],
    m: usize,
    resid: &dyn Fn(&[f64], &mut [f64]),
    steps: &[f64],
    max_iter: usize,
) -> Option<(Vec<f64>, f64)> {
    match x0.len() {
        1 => lm::<1>(x0, m, resid, steps, max_iter),
        2 => lm::<2>(x0, m, resid, steps, max_iter),
        3 => lm::<3>(x0, m, resid, steps, max_iter),
        4 => lm::<4>(x0, m, resid, steps, max_iter),
        5 => lm::<5>(x0, m, resid, steps, max_iter),
        6 => lm::<6>(x0, m, resid, steps, max_iter),
        7 => lm::<7>(x0, m, resid, steps, max_iter),
        _ => None,
    }
}

/// levenberg_marquardt for K parameters. Each sum runs over the residuals in order, as it would with K a variable:
/// the result does not depend on how the loops are compiled.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
fn lm<const K: usize>(x0: &[f64], m: usize, resid: &dyn Fn(&[f64], &mut [f64]), steps: &[f64], max_iter: usize) -> Option<(Vec<f64>, f64)> {
    let (Ok(mut x), Ok(steps)) = (<[f64; K]>::try_from(x0), <[f64; K]>::try_from(steps.get(..K)?)) else { return None };
    let mut f = vec![0.0; m];
    resid(&x, &mut f);
    let sum_sq = |v: &[f64]| v.iter().map(|a| a * a).sum::<f64>();
    let mut cost = sum_sq(&f);
    if !cost.is_finite() {
        return None;
    }
    // the Jacobian, a row of K derivatives per residual
    let mut jac = vec![[0.0; K]; m];
    let mut fp = vec![0.0; m];
    let mut fnew = vec![0.0; m];
    let mut lam = 1e-3;
    let mut it = 0;
    while it < max_iter && cost > 0.0 {
        it += 1;
        for j in 0..K {
            let mut xp = x;
            xp[j] += steps[j];
            resid(&xp, &mut fp);
            for ((row, &a), &b) in jac.iter_mut().zip(&fp).zip(&f) {
                row[j] = (a - b) / steps[j];
            }
        }
        let mut a = [[0.0; K]; K];
        let mut g = [0.0; K];
        for (row, &fi) in jac.iter().zip(&f) {
            for p in 0..K {
                let ja = row[p];
                if ja == 0.0 {
                    continue;
                }
                g[p] += ja * fi;
                for q in p..K {
                    a[p][q] += ja * row[q];
                }
            }
        }
        let mut dmax = 0.0f64;
        for p in 0..K {
            for q in 0..p {
                a[p][q] = a[q][p];
            }
            dmax = dmax.max(a[p][p]);
        }
        if !(dmax > 0.0) {
            break;
        }
        let mut accepted = 0; // 0 no, 1 yes, 2 converged
        while lam < 1e10 {
            let mut mm = [[0.0; MAX_PARAMS + 1]; MAX_PARAMS];
            for p in 0..K {
                mm[p][..K].copy_from_slice(&a[p]);
                mm[p][p] += lam * a[p][p].max(1e-12 * dmax);
                mm[p][K] = -g[p];
            }
            if let Some(dx) = solve_small(mm, K) {
                let mut xn = x;
                for p in 0..K {
                    xn[p] += dx[p];
                }
                resid(&xn, &mut fnew);
                let cn = sum_sq(&fnew);
                if cn < cost {
                    let gain = cost - cn;
                    x = xn;
                    std::mem::swap(&mut f, &mut fnew);
                    cost = cn;
                    lam = (lam * 0.3).max(1e-12);
                    accepted = if gain > 1e-14 * cost { 1 } else { 2 };
                    break;
                }
            }
            lam *= 10.0;
        }
        if accepted != 1 {
            break;
        }
    }
    Some((x.to_vec(), cost))
}

/// Most parameters a surface has (a torus: 7).
const MAX_PARAMS: usize = 7;

/// geom::solve_n on the stack: `m` is the k x k system with the right-hand side in column k.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
fn solve_small(mut m: [[f64; MAX_PARAMS + 1]; MAX_PARAMS], k: usize) -> Option<[f64; MAX_PARAMS]> {
    for c in 0..k {
        let p = (c..k).fold(c, |p, r| if m[r][c].abs() > m[p][c].abs() { r } else { p });
        if !(m[p][c].abs() > 1e-300) {
            return None;
        }
        m.swap(c, p);
        for r in (c + 1)..k {
            let f = m[r][c] / m[c][c];
            if f == 0.0 {
                continue;
            }
            for j in c..=k {
                m[r][j] -= f * m[c][j];
            }
        }
    }
    let mut x = [0.0; MAX_PARAMS];
    for i in (0..k).rev() {
        let mut s = m[i][k];
        for j in (i + 1)..k {
            s -= m[i][j] * x[j];
        }
        x[i] = s / m[i][i];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

fn tangent_frame(axis: V3) -> (V3, V3) {
    let t1 = perp(axis);
    (t1, normalize(cross(axis, t1)))
}

fn extent_of(pos: &Pos) -> (V3, f64) {
    let c = wmean(pos.p, pos.w, pos.wsum);
    let mut ext = 0.0f64;
    for q in pos.p {
        ext = ext.max(norm(sub(*q, c)));
    }
    (c, if ext > 0.0 { ext } else { 1.0 })
}

/// A residual this small (x the extent) is the surface itself: refinement stops looking.
const EXACT_REL: f64 = 1e-6;

struct Robust {
    x: Vec<f64>,
    rms: f64,
    d: Vec<f64>,
    d0: Vec<f64>,
}

/// Iteratively re-weighted (Cauchy) LM: points far off the fit in units of the robust scale count less.
fn robust_fit(pos: &Pos, x0: Vec<f64>, steps: &[f64], dist: &dyn Fn(&[f64], &mut [f64]), ext: f64) -> Option<Robust> {
    let n = pos.n();
    let wn: Vec<f64> = pos.w.iter().map(|w| w / pos.wsum).collect();
    let mut d = vec![0.0; n];
    let floor = 1e-12 * ext;
    let scale_of = |d: &[f64]| mad_of(d).max(floor);
    dist(&x0, &mut d);
    if !d.iter().all(|v| v.is_finite()) {
        return None;
    }
    let d0 = d.clone();
    let mut x = x0;
    let mut sigma = scale_of(&d);
    for _ in 0..8 {
        let sw: Vec<f64> = (0..n).map(|i| (wn[i] / (1.0 + (d[i] / sigma).det_powi(2))).sqrt()).collect();
        let resid = |xx: &[f64], o: &mut [f64]| {
            dist(xx, o);
            for i in 0..n {
                o[i] *= sw[i];
            }
        };
        let Some((xn, _)) = levenberg_marquardt(&x, n, &resid, steps, 100) else {
            break;
        };
        x = xn;
        dist(&x, &mut d);
        let next = scale_of(&d);
        let settled = (next - sigma).abs() <= 0.01 * sigma;
        sigma = next;
        if settled {
            break;
        }
    }
    let mut e = 0.0;
    for i in 0..n {
        e += wn[i] * d[i] * d[i];
    }
    Some(Robust { x, rms: e.sqrt(), d, d0 })
}

/// Points as three coordinate arrays, for loops over them the compiler can vectorize.
struct Soa {
    x: Vec<f64>,
    y: Vec<f64>,
    z: Vec<f64>,
}

impl Soa {
    fn of(p: &[V3]) -> Soa {
        Soa { x: p.iter().map(|q| q[0]).collect(), y: p.iter().map(|q| q[1]).collect(), z: p.iter().map(|q| q[2]).collect() }
    }
}

/// `out[i] = f(point i)`, over the points in order.
#[inline(always)]
fn each(soa: &Soa, out: &mut [f64], f: impl Fn(V3) -> f64) {
    for (((o, &x), &y), &z) in out.iter_mut().zip(&soa.x).zip(&soa.y).zip(&soa.z) {
        *o = f([x, y, z]);
    }
}

/// Refine `start` of its kind; the robust result and the fit it gives (None when that is not a valid surface).
fn refine(pos: &Pos, start: &Surface) -> Option<(Robust, Option<Fit>)> {
    let (c, ext) = extent_of(pos);
    let soa = Soa::of(pos.p);
    match *start {
        Surface::Plane { origin: o0, normal } => {
            let n0 = normalize(normal);
            let (t1, t2) = tangent_frame(n0);
            let unpack = |x: &[f64]| (normalize(add(n0, add(scale(t1, x[0]), scale(t2, x[1])))), add(o0, scale(n0, x[2] * ext)));
            let dist = |x: &[f64], out: &mut [f64]| {
                let (n, o) = unpack(x);
                each(&soa, out, |q| dot(sub(q, o), n));
            };
            let t = robust_fit(pos, vec![0.0; 3], &[1e-7; 3], &dist, ext)?;
            let (n, o) = unpack(&t.x);
            let fit = (finite3(n) && t.rms.is_finite()).then(|| {
                let h = dot(sub(c, o), n);
                Fit::new(Surface::Plane { origin: sub(c, scale(n, h)), normal: n }, t.rms)
            });
            Some((t, fit))
        }
        Surface::Cylinder { axis, point, radius } => {
            let ax0 = normalize(axis);
            let (t1, t2) = tangent_frame(ax0);
            let zc = dot(sub(c, point), ax0);
            let c0 = add(point, scale(ax0, zc));
            let unpack = |x: &[f64]| {
                (add(c0, scale(add(scale(t1, x[0]), scale(t2, x[1])), ext)), normalize(add(ax0, add(scale(t1, x[2]), scale(t2, x[3])))), x[4] * ext)
            };
            let dist = |x: &[f64], out: &mut [f64]| {
                let (p, a, r) = unpack(x);
                each(&soa, out, |q| {
                    let d = sub(q, p);
                    let z = dot(d, a);
                    (dot(d, d) - z * z).max(0.0).sqrt() - r
                });
            };
            let t = robust_fit(pos, vec![0.0, 0.0, 0.0, 0.0, radius / ext], &[1e-7; 5], &dist, ext)?;
            let (p, a, r) = unpack(&t.x);
            let fit = (r > 0.0 && finite3(p) && t.rms.is_finite()).then(|| Fit::new(Surface::Cylinder { axis: a, point: p, radius: r }, t.rms));
            Some((t, fit))
        }
        Surface::Cone { axis, apex, half_angle } => {
            let ax0 = normalize(axis);
            let (t1, t2) = tangent_frame(ax0);
            let zc = dot(sub(c, apex), ax0);
            let c0 = add(apex, scale(ax0, zc));
            let unpack = |x: &[f64]| {
                (
                    add(c0, scale(add(scale(t1, x[0]), scale(t2, x[1])), ext)),
                    normalize(add(ax0, add(scale(t1, x[2]), scale(t2, x[3])))),
                    x[4] * ext,
                    x[5],
                )
            };
            let dist = |x: &[f64], out: &mut [f64]| {
                let (rf, a, r0, ang) = unpack(x);
                let (ca, ta) = (ang.det_cos(), ang.det_tan());
                each(&soa, out, |q| {
                    let d = sub(q, rf);
                    let z = dot(d, a);
                    let rho = (dot(d, d) - z * z).max(0.0).sqrt();
                    (rho - r0 - z * ta) * ca
                });
            };
            let x0 = vec![0.0, 0.0, 0.0, 0.0, zc * half_angle.det_tan() / ext, half_angle];
            let t = robust_fit(pos, x0, &[1e-7; 6], &dist, ext)?;
            let (rf, mut a, r0, mut ang) = unpack(&t.x);
            if ang < 0.0 {
                ang = -ang;
                a = neg(a);
            }
            if !(ang > 1e-4) || !(ang < MAX_HALF) || !t.rms.is_finite() {
                return Some((t, None));
            }
            let back = r0 / ang.det_tan();
            let apex = sub(rf, scale(a, back));
            let fit = finite3(apex).then(|| Fit::new(Surface::Cone { axis: a, apex, half_angle: ang }, t.rms));
            Some((t, fit))
        }
        Surface::Sphere { center: c0, radius } => {
            let unpack = |x: &[f64]| (add(c0, scale([x[0], x[1], x[2]], ext)), x[3] * ext);
            let dist = |x: &[f64], out: &mut [f64]| {
                let (cc, r) = unpack(x);
                each(&soa, out, |q| norm(sub(q, cc)) - r);
            };
            let t = robust_fit(pos, vec![0.0, 0.0, 0.0, radius / ext], &[1e-7; 4], &dist, ext)?;
            let (cc, r) = unpack(&t.x);
            let fit = (r > 0.0 && finite3(cc) && t.rms.is_finite()).then(|| Fit::new(Surface::Sphere { center: cc, radius: r }, t.rms));
            Some((t, fit))
        }
        Surface::Torus { axis, center: c0, major, minor } => {
            let ax0 = normalize(axis);
            let (t1, t2) = tangent_frame(ax0);
            let unpack = |x: &[f64]| {
                (
                    add(c0, scale(add(add(scale(t1, x[0]), scale(t2, x[1])), scale(ax0, x[2])), ext)),
                    normalize(add(ax0, add(scale(t1, x[3]), scale(t2, x[4])))),
                    x[5] * ext,
                    x[6] * ext,
                )
            };
            let dist = |x: &[f64], out: &mut [f64]| {
                let (cc, a, big_r, r) = unpack(x);
                each(&soa, out, |q| {
                    let d = sub(q, cc);
                    let z = dot(d, a);
                    let rho = (dot(d, d) - z * z).max(0.0).sqrt();
                    ((rho - big_r).det_powi(2) + z * z).sqrt() - r
                });
            };
            let x0 = vec![0.0, 0.0, 0.0, 0.0, 0.0, major / ext, minor / ext];
            let t = robust_fit(pos, x0, &[1e-7; 7], &dist, ext)?;
            let (cc, a, big_r, r) = unpack(&t.x);
            let fit = (big_r > 0.0 && r > 0.0 && finite3(cc) && t.rms.is_finite())
                .then(|| Fit::new(Surface::Torus { axis: a, center: cc, major: big_r, minor: r }, t.rms));
            Some((t, fit))
        }
    }
}

/// Starts for a plane: the normals of a few spread facets, besides the least-squares plane.
fn plane_starts(g: &Gather, k: usize) -> Vec<Fit> {
    let mean_n = wmean(&g.nn, &g.w, g.wsum);
    let mut out = Vec::new();
    let stride = 1usize.max(g.n / k);
    let mut i = 0;
    while i < g.n && out.len() < k {
        let mut normal = g.nn[i];
        if norm(normal) > 0.5 {
            if dot(normal, mean_n) < 0.0 {
                normal = neg(normal);
            }
            out.push(Fit::start(Surface::Plane { origin: g.p[i], normal }));
        }
        i += stride;
    }
    out
}

/// sin of the angle between each facet's normal and the surface's normal at its centroid.
fn normal_misfit(s: &Surface, g: &Gather) -> Vec<f64> {
    (0..g.n)
        .map(|i| {
            let q = g.p[i];
            let v: V3 = match *s {
                Surface::Plane { normal, .. } => normal,
                Surface::Sphere { center, .. } => sub(q, center),
                Surface::Cylinder { axis, point, .. } => radial_unit(q, point, normalize(axis)),
                Surface::Cone { axis, apex, half_angle } => {
                    let a = normalize(axis);
                    let r = radial_unit(q, apex, a);
                    sub(scale(r, half_angle.det_cos()), scale(a, half_angle.det_sin()))
                }
                Surface::Torus { axis, center, major, .. } => {
                    let a = normalize(axis);
                    let r = radial_unit(q, center, a);
                    sub(sub(q, center), scale(r, major))
                }
            };
            let sl = norm(v);
            let c = if sl > 0.0 { dot(g.nn[i], v).abs() / sl } else { 0.0 };
            (1.0 - (c * c).min(1.0)).max(0.0).sqrt()
        })
        .collect()
}

fn radial_unit(q: V3, o: V3, a: V3) -> V3 {
    let d = sub(q, o);
    let r = sub(d, scale(a, dot(d, a)));
    let rn = norm(r);
    if rn > 0.0 { scale(r, 1.0 / rn) } else { r }
}

/// The largest coordinate, in absolute value.
fn max_abs(p: &[V3]) -> f64 {
    p.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()))
}

fn mad_of(a: &[f64]) -> f64 {
    if a.is_empty() {
        return f64::INFINITY;
    }
    let mut s: Vec<f64> = a.iter().map(|v| v.abs()).collect();
    s.sort_by_erased(|p, q| cmp_f64(*p, *q));
    1.4826 * s[s.len() / 2]
}

/// Refine each start (best-looking first, one per axis when `dedupe`) and keep the candidate that explains the
/// vertices' positions and the facets' normals best, each in units of its own robust scale.
#[allow(clippy::needless_range_loop)] // weights and values of parallel arrays, summed in order
fn refine_best(g: &Gather, pos: &Pos, starts: Vec<Fit>, dedupe: bool) -> Option<Fit> {
    let (_, ext) = extent_of(pos);
    let mut ordered: Vec<(f64, usize, Fit)> = starts.into_iter().enumerate().map(|(i, s)| (mad_of(&normal_misfit(&s.surface, g)), i, s)).collect();
    ordered.sort_by_erased(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
    let mut cands: Vec<(Fit, Vec<f64>)> = Vec::new();
    let mut axes: Vec<V3> = Vec::new();
    for (_, _, s) in ordered {
        if dedupe && let Some(dir) = s.surface.direction() {
            let a = normalize(dir);
            if axes.iter().any(|b| dot(a, *b).abs() > 0.9998) {
                continue;
            }
            axes.push(a);
        }
        let Some((r, fit)) = refine(pos, &s.surface) else {
            continue;
        };
        if !s.start_only {
            cands.push((s, r.d0.clone()));
        }
        if let Some(f) = fit {
            let exact = f.residual <= EXACT_REL * ext;
            cands.push((f, r.d));
            if exact {
                break;
            }
        }
    }
    if cands.len() <= 1 {
        return cands.into_iter().next().map(|c| c.0);
    }
    let big = max_abs(pos.p);
    let quantum = 6e-8 * big;
    let edge = (2.0 * g.wsum / g.n as f64).sqrt();
    let (mut sp, mut sn) = (f64::INFINITY, f64::INFINITY);
    let es: Vec<Vec<f64>> = cands.iter().map(|c| normal_misfit(&c.0.surface, g)).collect();
    for (c, e) in cands.iter().zip(&es) {
        sp = sp.min(mad_of(&c.1));
        sn = sn.min(mad_of(e));
    }
    sp = sp.max(quantum).max(1e-12 * ext);
    sn = sn.max(if edge > 0.0 { quantum / edge } else { 0.0 }).max(1e-12);
    let mut best: Option<Fit> = None;
    let mut best_cost = f64::INFINITY;
    for (c, e) in cands.iter().zip(&es) {
        let mut cost = 0.0;
        for i in 0..pos.n() {
            cost += pos.w[i] * (c.1[i] / sp).det_powi(2).det_ln_1p();
        }
        for i in 0..g.n {
            cost += g.w[i] * (e[i] / sn).det_powi(2).det_ln_1p();
        }
        if cost < best_cost {
            best_cost = cost;
            best = Some(c.0);
        }
    }
    best
}

// ── axis search for cylinders and cones ─────────────────────────────────────

fn axis_seeds(g: &Gather) -> Vec<V3> {
    let mean_n = wmean(&g.nn, &g.w, g.wsum);
    let (_, gv) = eigen3(wcov(&g.nn, &g.w, g.wsum, mean_n));
    let p_mean = wmean(&g.p, &g.w, g.wsum);
    let (_, pv) = eigen3(wcov(&g.p, &g.w, g.wsum, p_mean));
    [gv[0], gv[1], gv[2], pv[2], pv[1], perp(normalize(mean_n))].iter().map(|v| normalize(*v)).collect()
}

fn axis_cost(f: Option<&Fit>) -> f64 {
    match f {
        None => f64::INFINITY,
        Some(f) if f.axis_cost.is_finite() => f.axis_cost,
        Some(f) if f.score.is_finite() => f.score,
        Some(f) => f.residual,
    }
}

/// Pattern search over the axis direction of a cylinder or a cone: steps on the tangent plane, halved when nothing
/// improves. A cone's axis cost is its axis_spread, which depends on the axis alone: a candidate is fitted only when
/// that beats the best, as the fit would not be taken otherwise.
fn refine_axis(g: &Gather, axis0: V3, kind: Kind) -> Option<Fit> {
    let fit = |axis: V3, spread: Option<f64>| match kind {
        Kind::Cone => fit_cone(g, axis, spread),
        _ => fit_cylinder(g, axis),
    };
    let mut axis = normalize(axis0);
    let mut best = fit(axis, None);
    let mut step = 0.2;
    let mut it = 0;
    while it < 80 && step > 1e-7 {
        it += 1;
        let (t1, t2) = tangent_frame(axis);
        let mut improved = false;
        for (du, dv) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            let cand = normalize(add(axis, scale(add(scale(t1, du), scale(t2, dv)), step)));
            let spread = (kind == Kind::Cone).then(|| axis_spread(g, cand));
            if spread.is_some_and(|c| c.is_finite() && !(c < axis_cost(best.as_ref()))) {
                continue;
            }
            if let Some(f) = fit(cand, spread.filter(|c| c.is_finite()))
                && f.residual.is_finite()
                && axis_cost(Some(&f)) < axis_cost(best.as_ref())
            {
                best = Some(f);
                axis = cand;
                improved = true;
            }
        }
        if !improved {
            step *= 0.5;
        }
    }
    best
}

fn extent(g: &Gather) -> f64 {
    let m = wmean(&g.p, &g.w, g.wsum);
    let e = g.p.iter().map(|q| norm(sub(*q, m))).fold(0.0, f64::max);
    if e > 0.0 { e } else { 1.0 }
}

/// Fit `tris` as `kind`; None when the region cannot be fitted as one.
pub fn fit_region_as(kind: Kind, tris: &[usize], mesh: &Mesh) -> Option<Fit> {
    memo(&mesh.fits.fits, (kind, tris.to_vec()), || fit_uncached(kind, tris, mesh))
}

fn fit_uncached(kind: Kind, tris: &[usize], mesh: &Mesh) -> Option<Fit> {
    let g = gather(tris, mesh);
    if g.n < (if kind == Kind::Plane { 1 } else { 3 }) || g.wsum <= 0.0 {
        return None;
    }
    let ext = extent(&g);
    let pos = positional(&g);
    let fit = match kind {
        Kind::Plane => {
            let base = fit_plane(&g);
            let mut starts = vec![base];
            starts.extend(plane_starts(&g, 8));
            Some(refine_best(&g, &pos, starts, true).unwrap_or(base))
        }
        Kind::Sphere => fit_sphere(&g).map(|base| refine_best(&g, &pos, vec![base], false).unwrap_or(base)),
        Kind::Torus => fit_torus(&g),
        Kind::Cylinder | Kind::Cone => {
            let mut best: Option<Fit> = None;
            let mut found: Vec<Fit> = Vec::new();
            // the axis searches are independent: in parallel, taken in seed order
            let seeds = axis_seeds(&g);
            let searched = par_map(seeds.len(), |i| refine_axis(&g, seeds[i], kind));
            for r in searched {
                let Some(r) = r else {
                    continue;
                };
                if !r.residual.is_finite() {
                    continue;
                }
                found.push(r);
                if axis_cost(Some(&r)) < axis_cost(best.as_ref()) {
                    best = Some(r);
                }
            }
            best.map(|b| {
                found.sort_by_erased(|a, c| cmp_f64(axis_cost(Some(a)), axis_cost(Some(c))));
                let mut starts = vec![b];
                starts.extend(found);
                refine_best(&g, &pos, starts, true).unwrap_or(b)
            })
        }
    }?;
    Some(Fit { rel_residual: fit.residual / ext, ..fit })
}

/// The simplest primitive explaining a region: plane, cylinder, cone, sphere, torus in that order, the first within
/// `TOL` of the region's extent and within 4x the best fit's residual; None (freeform) past `MAX_TOL`.
const TOL: f64 = 0.01;
const MAX_TOL: f64 = 0.05;

pub fn classify(tris: &[usize], mesh: &Mesh) -> Option<Fit> {
    memo(&mesh.fits.classes, tris.to_vec(), || classify_uncached(tris, mesh))
}

fn classify_uncached(tris: &[usize], mesh: &Mesh) -> Option<Fit> {
    let g = gather(tris, mesh);
    if g.n < 3 || g.wsum <= 0.0 {
        return None;
    }
    let ext = extent(&g);
    let mean_n = wmean(&g.nn, &g.w, g.wsum);
    let (values, vectors) = eigen3(wcov(&g.nn, &g.w, g.wsum, mean_n));
    let pos = positional(&g);
    let mut candidates: Vec<Fit> = Vec::new();
    let mut push = |f: Option<Fit>| {
        if let Some(f) = f
            && f.residual.is_finite()
        {
            candidates.push(f);
        }
    };
    let mut axes = vec![vectors[0]];
    if values[1] > 0.0 && values[0] / values[1] > 0.1 {
        axes.push(vectors[1]);
    }
    // the four simpler primitives are fitted independently: in parallel, kept in this order
    // the plane, sphere and torus are fitted as fit_region_as fits them: shared through the cache
    let mut fitted = par_map(4, |which| match which {
        0 => fit_region_as(Kind::Plane, tris, mesh),
        1 => {
            let cyls = axes.iter().filter_map(|&ax| fit_cylinder(&g, ax)).collect();
            refine_best(&g, &pos, cyls, true)
        }
        2 => {
            let cones = axes.iter().filter_map(|&ax| fit_cone(&g, ax, None)).collect();
            refine_best(&g, &pos, cones, true)
        }
        _ => fit_region_as(Kind::Sphere, tris, mesh),
    });
    // the torus (the slowest fit) only when it can matter: when a simpler primitive is within TOL and at the floor
    // of best_residual (the coordinates' quantum, below), the torus cannot lower best_residual, so which simpler
    // primitives are acceptable does not depend on it, one of them is, and the torus ranks last
    let big = max_abs(pos.p);
    let settled = fitted.iter().flatten().any(|f| f.residual.is_finite() && f.residual <= 6e-8 * big && f.residual / ext <= TOL);
    if !settled {
        fitted.push(fit_region_as(Kind::Torus, tris, mesh));
    }
    for f in fitted {
        push(f);
    }
    if candidates.is_empty() {
        return None;
    }
    for c in candidates.iter_mut() {
        c.rel_residual = c.residual / ext;
    }
    let best_residual = candidates.iter().map(|c| c.residual).fold(f64::INFINITY, f64::min).max(6e-8 * big);
    let mut acceptable: Vec<Fit> = candidates.iter().copied().filter(|c| c.rel_residual <= TOL && c.residual <= 4.0 * best_residual).collect();
    acceptable.sort_by_erased(|a, b| a.kind().rank().cmp(&b.kind().rank()).then(cmp_f64(a.rel_residual, b.rel_residual)));
    let best = acceptable.first().copied().or_else(|| candidates.iter().min_by(|a, b| cmp_f64(a.rel_residual, b.rel_residual)).copied())?;
    (best.rel_residual <= MAX_TOL).then_some(best)
}

/// The fits already made on a mesh, by type and facets (in order): painting fits the same facets again and again (a
/// fill's region when it is trimmed, a group when it is typed and refined), and a fit depends on nothing else.
#[derive(Default)]
pub struct Cache {
    fits: Mutex<HashMap<(Kind, Vec<usize>), Option<Fit>>>,
    classes: Mutex<HashMap<Vec<usize>, Option<Fit>>>,
}

/// The fit `map` holds for `key`, made and kept when it has none.
fn memo<K: std::hash::Hash + Eq>(map: &Mutex<HashMap<K, Option<Fit>>>, key: K, make: impl FnOnce() -> Option<Fit>) -> Option<Fit> {
    if let Some(f) = map.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&key) {
        return *f;
    }
    let f = make();
    map.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key, f);
    f
}
