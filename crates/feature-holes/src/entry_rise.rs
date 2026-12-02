//! How far a hole's entry face rises above the hole plane around the entry point, and whether
//! material inside the hole's run-on column re-enters along the tool axis.
//!
//! All coordinate math, analytic rise solvers, spline subdivision bounds, and B-rep ray checks
//! live here so application crates hold state and call the kernel without computing geometry.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use cad_values::Vec3;
use solidcore_record::brep::Surface;
use solidcraft_math::prelude::*;

/// An analytic face surface in plain data for entry-rise queries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AnalyticSurface {
    /// Outward unit normal and a point on the plane.
    Plane {
        /// Outward unit normal.
        normal: [f64; 3],
        /// Point on the plane.
        point: [f64; 3],
    },
    /// Circular cylinder.
    Cylinder {
        /// A point on the axis.
        origin: [f64; 3],
        /// Unit axis direction.
        axis: [f64; 3],
        /// Cylinder radius.
        radius: f64,
    },
    /// Circular cone.
    Cone {
        /// Cone apex.
        apex: [f64; 3],
        /// Unit axis pointing into the cone.
        axis: [f64; 3],
        /// Half-angle in radians.
        half_angle: f64,
    },
    /// Sphere.
    Sphere {
        /// Sphere centre.
        center: [f64; 3],
        /// Sphere radius.
        radius: f64,
    },
    /// Torus.
    Torus {
        /// Ring centre.
        center: [f64; 3],
        /// Unit ring axis.
        axis: [f64; 3],
        /// Major (ring) radius.
        major: f64,
        /// Minor (tube) radius.
        minor: f64,
    },
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::from(a)
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn any_perp(v: Vec3) -> Vec3 {
    let ax = v.x.abs();
    let ay = v.y.abs();
    let az = v.z.abs();
    let other = if ax <= ay && ax <= az {
        Vec3::X
    } else if ay <= az {
        Vec3::Y
    } else {
        Vec3::Z
    };
    v.cross(other).normalized().unwrap_or(Vec3::X)
}

/// Column-major 4x4 transform matrix mapping world points into the hole's local frame (`x`, `y`
/// across the axis; `z` along `normal` above `origin`).
#[must_use]
pub fn hole_frame(origin: [f64; 3], normal: [f64; 3], x_axis: [f64; 3]) -> [[f64; 4]; 4] {
    let (o, n, x) = (v3(origin), v3(normal), v3(x_axis));
    let y = n.cross(x);
    [[x.x, y.x, n.x, 0.0], [x.y, y.y, n.y, 0.0], [x.z, y.z, n.z, 0.0], [-x.dot(o), -y.dot(o), -n.dot(o), 1.0]]
}

/// Whether all eight corners of `[min, max]` satisfy `(corner - origin) · normal <= limit`.
#[must_use]
pub fn box_all_corners_below(min: [f64; 3], max: [f64; 3], origin: [f64; 3], normal: [f64; 3], limit: f64) -> bool {
    let (o, n) = (v3(origin), v3(normal));
    (0..8).all(|i| {
        let corner =
            Vec3::new(if i & 1 == 0 { min[0] } else { max[0] }, if i & 2 == 0 { min[1] } else { max[1] }, if i & 4 == 0 { min[2] } else { max[2] });
        (corner - o).dot(n) <= limit
    })
}

/// Whether the finite, non-empty enclosing box `[min, max]` inflated by `tol` contains `point`.
#[must_use]
pub fn box_contains(min: [f64; 3], max: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    let valid =
        min.iter().chain(&max).chain(&point).all(|v| v.is_finite()) && tol.is_finite() && min[0] <= max[0] && min[1] <= max[1] && min[2] <= max[2];
    if !valid {
        return true;
    }
    point[0] >= min[0] - tol
        && point[0] <= max[0] + tol
        && point[1] >= min[1] - tol
        && point[1] <= max[1] + tol
        && point[2] >= min[2] - tol
        && point[2] <= max[2] + tol
}

/// `p + dir * dist`.
#[must_use]
pub fn offset_point(p: [f64; 3], dir: [f64; 3], dist: f64) -> [f64; 3] {
    arr(v3(p) + v3(dir) * dist)
}

/// Unit direction of `v`, or `None` when shorter than `1e-9` or not finite.
#[must_use]
pub fn unit_direction(v: [f64; 3]) -> Option<[f64; 3]> {
    v3(v).normalized().map(arr)
}

/// Whether `a · b >= min_dot`.
#[must_use]
pub fn dot_at_least(a: [f64; 3], b: [f64; 3], min_dot: f64) -> bool {
    v3(a).dot(v3(b)) >= min_dot
}

/// Whether `a · b > min_dot`.
#[must_use]
pub fn dot_greater(a: [f64; 3], b: [f64; 3], min_dot: f64) -> bool {
    v3(a).dot(v3(b)) > min_dot
}

/// Updated cylinder prism height clamped to `(position - base) · axis + low.max(0.0)`.
#[must_use]
pub fn prism_min_height(height: f64, position: [f64; 3], base: [f64; 3], axis: [f64; 3], low: f64) -> f64 {
    height.min((v3(position) - v3(base)).dot(v3(axis)) + low.max(0.0))
}

/// How far a planar face with normal `face_normal` rises above `hole_normal` within `reach`;
/// `None` when the face runs within ~6° of the axis (`face_normal · hole_normal <= 0.1`).
#[must_use]
pub fn planar_entry_rise(face_normal: [f64; 3], hole_normal: [f64; 3], reach: f64) -> Option<f64> {
    let c = v3(face_normal).dot(v3(hole_normal));
    if !(c > 0.1) {
        return None;
    }
    let rise = reach * (1.0 - c * c).max(0.0).sqrt() / c;
    rise.is_finite().then_some(rise)
}

/// Planar entry rise when `position` lies within `tol` of the face plane `(face_origin, face_normal)`.
#[must_use]
pub fn planar_if_on_plane(
    face_origin: [f64; 3],
    face_normal: [f64; 3],
    position: [f64; 3],
    hole_normal: [f64; 3],
    reach: f64,
    tol: f64,
) -> Option<f64> {
    let rise = planar_entry_rise(face_normal, hole_normal, reach)?;
    if (v3(position) - v3(face_origin)).dot(v3(face_normal)).abs() > tol {
        return None;
    }
    Some(rise)
}

/// Upper bound on height above `foot` along `normal` from an enclosing exact box `bb`, or
/// `f64::INFINITY` when no enclosing box is known.
#[must_use]
pub fn max_box_rise(bb: Option<([f64; 3], [f64; 3])>, foot: [f64; 3], normal: [f64; 3], slack: f64) -> f64 {
    let Some((min, max)) = bb else {
        return f64::INFINITY;
    };
    let valid = min.iter().chain(&max).all(|v| v.is_finite()) && min[0] <= max[0] && min[1] <= max[1] && min[2] <= max[2];
    if !valid {
        return f64::INFINITY;
    }
    let (ft, n) = (v3(foot), v3(normal));
    let mut max_h = 0.0_f64;
    for i in 0..8 {
        let corner =
            Vec3::new(if i & 1 == 0 { min[0] } else { max[0] }, if i & 2 == 0 { min[1] } else { max[1] }, if i & 4 == 0 { min[2] } else { max[2] });
        max_h = max_h.max((corner - ft).dot(n));
    }
    (max_h + slack).max(0.0)
}

/// Height offset `d0` from `position` to `foot` along `normal` and the widened radial reach
/// `r_reach` around `foot`.
#[must_use]
pub fn effective_reach(position: [f64; 3], foot: [f64; 3], normal: [f64; 3], reach: f64) -> (f64, f64) {
    let (pos, ft, n) = (v3(position), v3(foot), v3(normal));
    let d0 = (ft - pos).dot(n);
    let r_reach = if ft.dist(pos) <= 1e-9 {
        reach
    } else {
        let delta_perp = ((ft - pos) - n * d0).len();
        reach + delta_perp
    };
    (d0, r_reach)
}

/// Analytic surface outward normal direction (up to material sign) at `p`.
#[must_use]
pub fn analytic_surface_normal(surf: AnalyticSurface, p: [f64; 3]) -> Option<[f64; 3]> {
    let pt = v3(p);
    match surf {
        AnalyticSurface::Plane { normal, .. } => Some(normal),
        AnalyticSurface::Cylinder { origin, axis, .. } => {
            let (orig, ax) = (v3(origin), v3(axis));
            let v = pt - orig;
            (v - ax * v.dot(ax)).normalized().map(arr)
        }
        AnalyticSurface::Cone { apex, axis, half_angle } => {
            let (ap, ax) = (v3(apex), v3(axis));
            let v = pt - ap;
            let out = (v - ax * v.dot(ax)).normalized()?;
            (out * half_angle.cos() - ax * half_angle.sin()).normalized().map(arr)
        }
        AnalyticSurface::Sphere { center, .. } => (pt - v3(center)).normalized().map(arr),
        AnalyticSurface::Torus { center, axis, major, .. } => {
            let (ctr, ax) = (v3(center), v3(axis));
            let v = pt - ctr;
            let ring = ctr + (v - ax * v.dot(ax)).normalized()? * major;
            (pt - ring).normalized().map(arr)
        }
    }
}

/// Distance from `p` to the nearest point on `surf`, when closed-form nearest exists.
#[must_use]
pub fn analytic_nearest_dist(surf: AnalyticSurface, p: [f64; 3]) -> Option<f64> {
    let pt = v3(p);
    match surf {
        AnalyticSurface::Plane { normal, point } => Some((pt - v3(point)).dot(v3(normal)).abs()),
        AnalyticSurface::Cylinder { origin, axis, radius } => {
            let (orig, ax) = (v3(origin), v3(axis));
            let v = pt - orig;
            let radial = (v - ax * v.dot(ax)).len();
            Some((radial - radius).abs())
        }
        AnalyticSurface::Sphere { center, radius } => Some(((pt - v3(center)).len() - radius).abs()),
        AnalyticSurface::Cone { apex, axis, half_angle } => {
            let (ap, ax) = (v3(apex), v3(axis));
            let v = pt - ap;
            let z = v.dot(ax);
            let r = (v - ax * z).len();
            let (sa, ca) = half_angle.sin_cos();
            let along = z * ca + r * sa;
            if along <= 0.0 { Some(v.len()) } else { Some((r * ca - z * sa).abs()) }
        }
        AnalyticSurface::Torus { center, axis, major, minor } => {
            let (ctr, ax) = (v3(center), v3(axis));
            let v = pt - ctr;
            let z = v.dot(ax);
            let r = (v - ax * z).len();
            let dr = r - major;
            Some((dr.hypot(z) - minor).abs())
        }
    }
}

/// Exact (or bounding-box-capped) entry-face rise for an analytic surface.
#[must_use]
pub fn analytic_entry_rise(
    surf: AnalyticSurface,
    face_n: [f64; 3],
    position: [f64; 3],
    foot: [f64; 3],
    normal: [f64; 3],
    reach: f64,
    bb: Option<([f64; 3], [f64; 3])>,
    tol: f64,
) -> f64 {
    let (fn_v, n) = (v3(face_n), v3(normal));
    if !(fn_v.dot(n) > 0.1) {
        return 0.0;
    }
    let (d0, r_reach) = effective_reach(position, foot, normal, reach);
    let ft = v3(foot);
    let rise_from_foot = match surf {
        AnalyticSurface::Plane { normal: p_n, .. } => planar_entry_rise(p_n, normal, r_reach).unwrap_or(0.0),
        AnalyticSurface::Cylinder { origin, axis, radius } => cylinder_entry_rise(v3(origin), v3(axis), radius, ft, fn_v, n, r_reach),
        AnalyticSurface::Sphere { center, radius } => sphere_entry_rise(v3(center), radius, ft, fn_v, n, r_reach),
        AnalyticSurface::Cone { apex, axis, half_angle } => cone_entry_rise(v3(apex), v3(axis), half_angle, ft, fn_v, n, r_reach, bb),
        AnalyticSurface::Torus { center, axis, major, minor } => torus_entry_rise(v3(center), v3(axis), major, minor, ft, fn_v, n, r_reach),
    };
    let capped = rise_from_foot.min(max_box_rise(bb, foot, normal, tol));
    let total = d0 + capped;
    if total.is_finite() { total.max(0.0) } else { 0.0 }
}

fn golden_section_max(mut a: f64, mut b: f64, iters: usize, mut f: impl FnMut(f64) -> f64) -> f64 {
    const PHI_INV: f64 = 0.618_033_988_749_894_9;
    if a > b {
        core::mem::swap(&mut a, &mut b);
    }
    if (b - a).abs() <= 1e-14 {
        return f(0.5 * (a + b));
    }
    let mut c = b - PHI_INV * (b - a);
    let mut d = a + PHI_INV * (b - a);
    let (mut fc, mut fd) = (f(c), f(d));
    for _ in 0..iters {
        if fc < fd {
            a = c;
            c = d;
            fc = fd;
            d = a + PHI_INV * (b - a);
            fd = f(d);
        } else {
            b = d;
            d = c;
            fd = fc;
            c = b - PHI_INV * (b - a);
            fc = f(c);
        }
    }
    f(0.5 * (a + b))
}

fn cylinder_entry_rise(origin: Vec3, axis: Vec3, radius: f64, foot: Vec3, face_n: Vec3, n: Vec3, r_reach: f64) -> f64 {
    const SAMPLES: usize = 64;
    if !(radius > 0.0 && radius.is_finite() && r_reach > 0.0 && r_reach.is_finite()) {
        return 0.0;
    }
    let rel = foot - origin;
    let Some(u0) = (rel - axis * rel.dot(axis)).normalized() else {
        return 0.0;
    };
    let v0 = axis.cross(u0);
    let sign = if face_n.dot(u0) >= 0.0 { 1.0 } else { -1.0 };
    let n_u = n.dot(u0);
    let n_v = n.dot(v0);
    let n_a = n.dot(axis).abs();
    let r_uv = n_u.hypot(n_v);
    if !(r_uv > 1e-9) {
        return 0.0;
    }
    let cos_phi = n_u / r_uv;
    let sin_phi = n_v / r_uv;
    let ratio = r_reach / radius;
    let lo_s = (-1.0_f64).max(-sin_phi - ratio);
    let hi_s = (1.0_f64).min(-sin_phi + ratio);
    if !(lo_s <= hi_s) {
        return 0.0;
    }
    let eval = |u: f64| -> f64 {
        let u = u.clamp(-1.0, 1.0);
        let root_c = (1.0 - u * u).max(0.0).sqrt();
        let rad_term = (radius / r_uv) * (sign * root_c - cos_phi);
        let du = u + sin_phi;
        let perp_rem = (r_reach * r_reach - radius * radius * du * du).max(0.0).sqrt();
        let ax_term = (n_a / r_uv) * perp_rem;
        let h = rad_term + ax_term;
        if h.is_finite() { h.max(0.0) } else { 0.0 }
    };
    let mut best_i = 0usize;
    let mut best_val = -1.0_f64;
    for i in 0..=SAMPLES {
        let u = lo_s + (hi_s - lo_s) * (i as f64) / (SAMPLES as f64);
        let v = eval(u);
        if v > best_val {
            best_val = v;
            best_i = i;
        }
    }
    let a = if best_i == 0 { lo_s } else { lo_s + (hi_s - lo_s) * ((best_i - 1) as f64) / (SAMPLES as f64) };
    let b = if best_i == SAMPLES { hi_s } else { lo_s + (hi_s - lo_s) * ((best_i + 1) as f64) / (SAMPLES as f64) };
    let refined = golden_section_max(a, b, 40, &eval);
    best_val.max(refined).max(eval((-sin_phi).max(lo_s).min(hi_s))).max(0.0)
}

fn sphere_entry_rise(center: Vec3, radius: f64, foot: Vec3, face_n: Vec3, n: Vec3, r_reach: f64) -> f64 {
    if !(radius > 0.0 && radius.is_finite() && r_reach > 0.0 && r_reach.is_finite()) {
        return 0.0;
    }
    let Some(u0) = (foot - center).normalized() else {
        return 0.0;
    };
    let sign = if face_n.dot(u0) >= 0.0 { 1.0 } else { -1.0 };
    let c = face_n.dot(n).clamp(0.0, 1.0);
    let sin_a0 = (1.0 - c * c).max(0.0).sqrt();
    let ratio = r_reach / radius;
    let rise = if sign > 0.0 {
        let sin_a = (sin_a0 - ratio).max(0.0);
        let cos_a = (1.0 - sin_a * sin_a).max(0.0).sqrt();
        radius * (cos_a - c)
    } else {
        let sin_b = (sin_a0 + ratio).min(1.0);
        let cos_b = (1.0 - sin_b * sin_b).max(0.0).sqrt();
        radius * (c - cos_b)
    };
    if rise.is_finite() { rise.max(0.0) } else { 0.0 }
}

fn cone_entry_rise(
    apex: Vec3,
    axis: Vec3,
    half_angle: f64,
    foot: Vec3,
    face_n: Vec3,
    n: Vec3,
    r_reach: f64,
    bb: Option<([f64; 3], [f64; 3])>,
) -> f64 {
    if !(half_angle > 0.0 && half_angle < core::f64::consts::FRAC_PI_2 && r_reach > 0.0 && r_reach.is_finite()) {
        return 0.0;
    }
    let v_foot = foot - apex;
    let Some(u0) = (v_foot - axis * v_foot.dot(axis)).normalized() else {
        return 0.0;
    };
    let v0 = axis.cross(u0);
    let (sa, ca) = half_angle.sin_cos();
    let g0 = axis * ca + u0 * sa;
    let t0 = v_foot.dot(g0).max(0.0);
    let n_rad0 = u0 * ca - axis * sa;
    let sign = if face_n.dot(n_rad0) >= 0.0 { 1.0 } else { -1.0 };
    let g0_n = g0.dot(n);
    let f_perp = (g0 - n * g0_n) * t0;
    let c_quad = f_perp.len2() - r_reach * r_reach;
    let t_cap = match bb {
        Some((min, max)) if min.iter().chain(&max).all(|v| v.is_finite()) && min[0] <= max[0] && min[1] <= max[1] && min[2] <= max[2] => {
            let (bmin, bmax) = (v3(min), v3(max));
            (bmax - apex).len().max((bmin - apex).len()) + (bmax - bmin).len()
        }
        _ => t0 + r_reach * 100.0,
    };
    let eval = |theta: f64| -> f64 {
        let (st, ct) = theta.sin_cos();
        let u = u0 * ct + v0 * st;
        let fn_theta = (u * ca - axis * sa) * sign;
        if fn_theta.dot(n) < -1e-9 {
            return 0.0;
        }
        let g = axis * ca + u * sa;
        let g_n = g.dot(n);
        let a_quad = (1.0 - g_n * g_n).max(0.0);
        let b_quad = (g - n * g_n).dot(f_perp);
        let h = if a_quad > 1e-12 {
            let disc = b_quad * b_quad - a_quad * c_quad;
            if disc < 0.0 {
                return 0.0;
            }
            let root = disc.sqrt();
            let t_lo = ((b_quad - root) / a_quad).max(0.0);
            let t_hi = ((b_quad + root) / a_quad).min(t_cap);
            if t_hi < t_lo {
                return 0.0;
            }
            (t_lo * g_n).max(t_hi * g_n) - t0 * g0_n
        } else if c_quad <= 0.0 {
            (if g_n > 0.0 { t_cap * g_n } else { 0.0 }) - t0 * g0_n
        } else {
            return 0.0;
        };
        if h.is_finite() { h.max(0.0) } else { 0.0 }
    };
    let r_ring = (t0 * sa).max(1e-6);
    let delta_local = (2.0 * r_reach / r_ring).min(core::f64::consts::PI);
    let mut best_theta = 0.0_f64;
    let mut best_val = eval(0.0);
    let mut best_step = delta_local / 32.0;
    for (lo, hi, steps, step_scale) in
        [(-delta_local, delta_local, 64usize, 2.0 * delta_local / 64.0), (0.0, core::f64::consts::TAU, 64usize, core::f64::consts::TAU / 64.0)]
    {
        for i in 0..=steps {
            let theta = lo + (hi - lo) * (i as f64) / (steps as f64);
            let v = eval(theta);
            if v > best_val {
                best_val = v;
                best_theta = theta;
                best_step = step_scale;
            }
        }
    }
    best_val.max(golden_section_max(best_theta - best_step, best_theta + best_step, 32, &eval)).max(0.0)
}

fn torus_entry_rise(center: Vec3, axis: Vec3, major: f64, minor: f64, foot: Vec3, face_n: Vec3, n: Vec3, r_reach: f64) -> f64 {
    if !(major > 0.0 && minor > 0.0 && major.is_finite() && minor.is_finite() && r_reach > 0.0 && r_reach.is_finite()) {
        return 0.0;
    }
    let rel = foot - center;
    let Some(u0) = (rel - axis * rel.dot(axis)).normalized() else {
        return 0.0;
    };
    let v0 = axis.cross(u0);
    let ring_foot = center + u0 * major;
    let Some(sn0) = (foot - ring_foot).normalized() else {
        return 0.0;
    };
    let sign = if face_n.dot(sn0) >= 0.0 { 1.0 } else { -1.0 };

    let eval_at = |theta: f64, phi: f64| -> Option<(f64, f64, f64)> {
        let (st, ct) = theta.sin_cos();
        let u_theta = u0 * ct + v0 * st;
        let (sp, cp) = phi.sin_cos();
        let fn_pt = (u_theta * cp + axis * sp) * sign;
        let fn_n = fn_pt.dot(n);
        if fn_n < -1e-9 {
            return None;
        }
        let q = center + u_theta * (major + minor * cp) + axis * (minor * sp);
        let dq = q - foot;
        let h = dq.dot(n);
        let d_perp_sq = (dq.len2() - h * h).max(0.0);
        Some((h, d_perp_sq, fn_n))
    };

    let bound_r = r_reach + minor + 1e-9;
    let best_for_theta = |theta: f64| -> Option<(f64, f64)> {
        let (st, ct) = theta.sin_cos();
        let u_theta = u0 * ct + v0 * st;
        let p_c = center + u_theta * major - foot;
        let p_c_n = p_c.dot(n);
        let p_c_perp_sq = (p_c.len2() - p_c_n * p_c_n).max(0.0);
        if p_c_perp_sq > bound_r * bound_r {
            return None;
        }
        let e1_n = u_theta.dot(n);
        let e2_n = axis.dot(n);
        let l_mer = e1_n.hypot(e2_n);
        let mut best_h = -1.0_f64;
        let mut best_phi = 0.0_f64;
        if l_mer <= 1e-12 {
            for i in 0..32 {
                let phi = core::f64::consts::TAU * f64::from(i) / 32.0;
                if let Some((h, d_sq, _)) = eval_at(theta, phi)
                    && d_sq <= r_reach * r_reach + 1e-9
                    && h > best_h
                {
                    best_h = h;
                    best_phi = phi;
                }
            }
            return (best_h >= 0.0).then_some((best_h, best_phi));
        }
        let phi_m = e2_n.atan2(e1_n);
        let phi_peak = if sign > 0.0 { phi_m } else { phi_m + core::f64::consts::PI };
        let w_m = (u_theta * e2_n - axis * e1_n) / l_mer;
        // `w_m` is already unit, so `dq · w_m = p_c · w_m - sign * minor * sin(delta)`.
        let s_c = p_c.dot(w_m) / (sign * minor);
        let s_half = r_reach / minor;
        let s_lo = (-1.0_f64).max(s_c - s_half);
        let s_hi = (1.0_f64).min(s_c + s_half);
        if !(s_lo <= s_hi) {
            return None;
        }
        let d_lo = s_lo.clamp(-1.0, 1.0).asin();
        let d_hi = s_hi.clamp(-1.0, 1.0).asin();
        let mut first_valid: Option<f64> = None;
        let mut last_valid: Option<f64> = None;
        for i in 0..=32 {
            let delta = d_lo + (d_hi - d_lo) * f64::from(i) / 32.0;
            let phi = phi_peak + delta;
            if let Some((h, d_sq, _)) = eval_at(theta, phi)
                && d_sq <= r_reach * r_reach + 1e-9
            {
                if first_valid.is_none() {
                    first_valid = Some(delta);
                }
                last_valid = Some(delta);
                if h > best_h {
                    best_h = h;
                    best_phi = phi;
                }
            }
        }
        if let (Some(v_lo), Some(v_hi)) = (first_valid, last_valid) {
            let targets: &[f64] = if sign > 0.0 { &[0.0] } else { &[d_lo, d_hi] };
            for &tgt in targets {
                if tgt < v_lo || tgt > v_hi {
                    let mut in_d = if (tgt - v_lo).abs() < (tgt - v_hi).abs() { v_lo } else { v_hi };
                    let mut out_d = tgt;
                    for _ in 0..16 {
                        let mid = 0.5 * (in_d + out_d);
                        let phi = phi_peak + mid;
                        if let Some((h, d_sq, _)) = eval_at(theta, phi) {
                            if d_sq <= r_reach * r_reach + 1e-9 {
                                in_d = mid;
                                if h > best_h {
                                    best_h = h;
                                    best_phi = phi;
                                }
                            } else {
                                out_d = mid;
                            }
                        } else {
                            out_d = mid;
                        }
                    }
                }
            }
        }
        (best_h >= 0.0).then_some((best_h, best_phi))
    };

    let delta_lin = (2.0 * (r_reach + minor) / major).min(core::f64::consts::PI);
    let delta_sqrt = ((1.0 - 2.0 * (r_reach + minor) / major).clamp(-1.0, 1.0)).acos().max(delta_lin);
    let mut best_val = 0.0_f64;
    let mut best_theta = 0.0_f64;
    let mut best_phi = sn0.dot(axis).atan2(sn0.dot(u0));
    let mut best_step = delta_lin / 16.0;
    for (lo, hi, steps, step_scale) in [
        (-delta_lin, delta_lin, 32usize, 2.0 * delta_lin / 32.0),
        (-delta_sqrt, delta_sqrt, 32usize, 2.0 * delta_sqrt / 32.0),
        (0.0, core::f64::consts::TAU, 32usize, core::f64::consts::TAU / 32.0),
    ] {
        for i in 0..=steps {
            let theta = lo + (hi - lo) * (i as f64) / (steps as f64);
            if let Some((h, phi)) = best_for_theta(theta)
                && h > best_val
            {
                best_val = h;
                best_theta = theta;
                best_phi = phi;
                best_step = step_scale;
            }
        }
    }
    let (mut dt, mut dp) = (best_step, (r_reach / minor).min(core::f64::consts::FRAC_PI_4));
    for _ in 0..16 {
        for (ot, op) in [(dt, 0.0), (-dt, 0.0), (0.0, dp), (0.0, -dp), (dt, dp), (-dt, -dp), (dt, -dp), (-dt, dp)] {
            if let Some((h, d_sq, _)) = eval_at(best_theta + ot, best_phi + op)
                && d_sq <= r_reach * r_reach + 1e-9
                && h > best_val
            {
                best_val = h;
                best_theta += ot;
                best_phi += op;
            }
        }
        dt *= 0.5;
        dp *= 0.5;
    }
    if best_val.is_finite() { best_val.max(0.0) } else { 0.0 }
}

/// Whether the control-point hull of a B-spline / NURBS surface (inflated by `tol`) contains `p`.
#[must_use]
pub fn spline_hull_contains(surface: &Surface, p: [f64; 3], tol: f64) -> bool {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    let mut any = false;
    let mut add = |x: f64, y: f64, z: f64| {
        any = true;
        min[0] = min[0].min(x);
        min[1] = min[1].min(y);
        min[2] = min[2].min(z);
        max[0] = max[0].max(x);
        max[1] = max[1].max(y);
        max[2] = max[2].max(z);
    };
    match surface {
        Surface::Spline { points, .. } => {
            for row in points {
                for q in row {
                    add(q[0], q[1], q[2]);
                }
            }
        }
        Surface::RationalSpline { homogeneous, .. } => {
            for row in homogeneous {
                for h in row {
                    if !(h[3] > 0.0 && h[3].is_finite()) {
                        return true;
                    }
                    add(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
                }
            }
        }
        _ => return true,
    }
    if !any {
        return true;
    }
    box_contains(min, max, p, tol)
}

/// Sample points on a circle of radius `r_reach * ring` in the hole plane around `foot`.
#[must_use]
pub fn ray_sample_ring(foot: [f64; 3], n: [f64; 3], r_reach: f64, ring: f64, count: usize) -> Vec<[f64; 3]> {
    if count == 0 || !(r_reach > 0.0 && r_reach.is_finite()) {
        return Vec::new();
    }
    let (ft, n_v) = (v3(foot), v3(n));
    let x = any_perp(n_v);
    let y = n_v.cross(x);
    let rad = r_reach * ring;
    let mut out = Vec::new();
    let denom = count as f64;
    for k in 0..count {
        let ang = core::f64::consts::TAU * (k as f64) / denom;
        let (sa, ca) = ang.sin_cos();
        out.push(arr(ft + (x * ca + y * sa) * rad));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torus_entry_rise_respects_minor_radius_without_l_mer_bias() {
        // Torus tube minor = 2, major = 10, hole tilted so l_mer < 1.
        let axis = Vec3::Z;
        let center = Vec3::ZERO;
        let major = 10.0;
        let minor = 2.0;
        let foot = Vec3::new(major + minor, 0.0, 0.0);
        let face_n = Vec3::X;
        let n = Vec3::new(0.5, 0.0, (0.75_f64).sqrt()).normalized().unwrap();
        let r_reach = 1.0;
        let rise = torus_entry_rise(center, axis, major, minor, foot, face_n, n, r_reach);
        // Must stay finite and strictly positive when tilted (`n != face_n`).
        assert!(rise > 0.0 && rise < 2.0, "torus rise {rise}");
    }
}
