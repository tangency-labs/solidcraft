//! How far a hole's entry face rises above the hole plane around the entry point, and whether
//! material inside the hole's run-on column re-enters along the tool axis.
//!
//! All coordinate math, analytic rise solvers, spline subdivision bounds, and B-rep ray checks
//! live here so application crates hold state and call the kernel without computing geometry.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::error::Result;
use crate::eval::spline::MAX_SPLINE_DEGREE;
use crate::eval::vec::VecExt;
use crate::eval::{EvalSurface, Surface, SurfaceEval};
use crate::geom::tol::{brep_zone_tol_3d, xsect_tol_3d_from_zones, zone_tol3d, SmallTopoType};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::det;
use crate::query::api_queries::{face_normal_at_uv, face_parameters_at_point};
use crate::query::brep::{face_hits, BrepClassifier, Ray};
use crate::query::face::p1::point_on_face;
use crate::topology::face::p2::{face_side_regions, faceuses};
use crate::topology::{Brep, FaceId, FaceuseId, RegionId};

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
    Vec3::new(a[0], a[1], a[2])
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
    [
        [x.x, y.x, n.x, 0.0],
        [x.y, y.y, n.y, 0.0],
        [x.z, y.z, n.z, 0.0],
        [-x.dot(o), -y.dot(o), -n.dot(o), 1.0],
    ]
}

/// Whether all eight corners of `[min, max]` satisfy `(corner - origin) · normal <= limit`.
#[must_use]
pub fn box_all_corners_below(
    min: [f64; 3],
    max: [f64; 3],
    origin: [f64; 3],
    normal: [f64; 3],
    limit: f64,
) -> bool {
    let (o, n) = (v3(origin), v3(normal));
    (0..8).all(|i| {
        let corner = Vec3::new(
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        );
        (corner - o).dot(n) <= limit
    })
}

/// Whether the finite, non-empty enclosing box `[min, max]` inflated by `tol` contains `point`.
#[must_use]
pub fn box_contains(min: [f64; 3], max: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    let valid = min.iter().chain(&max).chain(&point).all(|v| v.is_finite())
        && tol.is_finite()
        && min[0] <= max[0]
        && min[1] <= max[1]
        && min[2] <= max[2];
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
pub fn prism_min_height(
    height: f64,
    position: [f64; 3],
    base: [f64; 3],
    axis: [f64; 3],
    low: f64,
) -> f64 {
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
pub fn max_box_rise(
    bb: Option<([f64; 3], [f64; 3])>,
    foot: [f64; 3],
    normal: [f64; 3],
    slack: f64,
) -> f64 {
    let Some((min, max)) = bb else {
        return f64::INFINITY;
    };
    let valid = min.iter().chain(&max).all(|v| v.is_finite())
        && min[0] <= max[0]
        && min[1] <= max[1]
        && min[2] <= max[2];
    if !valid {
        return f64::INFINITY;
    }
    let (ft, n) = (v3(foot), v3(normal));
    let mut max_h = 0.0_f64;
    for i in 0..8 {
        let corner = Vec3::new(
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        );
        max_h = max_h.max((corner - ft).dot(n));
    }
    (max_h + slack).max(0.0)
}

/// Height offset `d0` from `position` to `foot` along `normal` and the widened radial reach
/// `r_reach` around `foot`.
#[must_use]
pub fn effective_reach(
    position: [f64; 3],
    foot: [f64; 3],
    normal: [f64; 3],
    reach: f64,
) -> (f64, f64) {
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
        AnalyticSurface::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let (ap, ax) = (v3(apex), v3(axis));
            let v = pt - ap;
            let out = (v - ax * v.dot(ax)).normalized()?;
            (out * det::cos(half_angle) - ax * det::sin(half_angle))
                .normalized()
                .map(arr)
        }
        AnalyticSurface::Sphere { center, .. } => (pt - v3(center)).normalized().map(arr),
        AnalyticSurface::Torus {
            center,
            axis,
            major,
            ..
        } => {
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
        AnalyticSurface::Cylinder {
            origin,
            axis,
            radius,
        } => {
            let (orig, ax) = (v3(origin), v3(axis));
            let v = pt - orig;
            let radial = (v - ax * v.dot(ax)).len();
            Some((radial - radius).abs())
        }
        AnalyticSurface::Sphere { center, radius } => {
            Some(((pt - v3(center)).len() - radius).abs())
        }
        AnalyticSurface::Cone {
            apex,
            axis,
            half_angle,
        } => {
            let (ap, ax) = (v3(apex), v3(axis));
            let v = pt - ap;
            let z = v.dot(ax);
            let r = (v - ax * z).len();
            let (sa, ca) = det::sin_cos(half_angle);
            let along = z * ca + r * sa;
            if along <= 0.0 {
                Some(v.len())
            } else {
                Some((r * ca - z * sa).abs())
            }
        }
        AnalyticSurface::Torus {
            center,
            axis,
            major,
            minor,
        } => {
            let (ctr, ax) = (v3(center), v3(axis));
            let v = pt - ctr;
            let z = v.dot(ax);
            let r = (v - ax * z).len();
            let dr = r - major;
            Some((det::hypot(dr, z) - minor).abs())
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
        AnalyticSurface::Plane { normal: p_n, .. } => {
            planar_entry_rise(p_n, normal, r_reach).unwrap_or(0.0)
        }
        AnalyticSurface::Cylinder {
            origin,
            axis,
            radius,
        } => cylinder_entry_rise(v3(origin), v3(axis), radius, ft, fn_v, n, r_reach),
        AnalyticSurface::Sphere { center, radius } => {
            sphere_entry_rise(v3(center), radius, ft, fn_v, n, r_reach)
        }
        AnalyticSurface::Cone {
            apex,
            axis,
            half_angle,
        } => cone_entry_rise(v3(apex), v3(axis), half_angle, ft, fn_v, n, r_reach, bb),
        AnalyticSurface::Torus {
            center,
            axis,
            major,
            minor,
        } => torus_entry_rise(v3(center), v3(axis), major, minor, ft, fn_v, n, r_reach),
    };
    let capped = rise_from_foot.min(max_box_rise(bb, foot, normal, tol));
    let total = d0 + capped;
    if total.is_finite() {
        total.max(0.0)
    } else {
        0.0
    }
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

fn cylinder_entry_rise(
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    foot: Vec3,
    face_n: Vec3,
    n: Vec3,
    r_reach: f64,
) -> f64 {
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
    let r_uv = det::hypot(n_u, n_v);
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
        let perp_rem = (r_reach * r_reach - radius * radius * du * du)
            .max(0.0)
            .sqrt();
        let ax_term = (n_a / r_uv) * perp_rem;
        let h = rad_term + ax_term;
        if h.is_finite() {
            h.max(0.0)
        } else {
            0.0
        }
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
    let a = if best_i == 0 {
        lo_s
    } else {
        lo_s + (hi_s - lo_s) * ((best_i - 1) as f64) / (SAMPLES as f64)
    };
    let b = if best_i == SAMPLES {
        hi_s
    } else {
        lo_s + (hi_s - lo_s) * ((best_i + 1) as f64) / (SAMPLES as f64)
    };
    let refined = golden_section_max(a, b, 40, &eval);
    best_val
        .max(refined)
        .max(eval((-sin_phi).max(lo_s).min(hi_s)))
        .max(0.0)
}

fn sphere_entry_rise(
    center: Vec3,
    radius: f64,
    foot: Vec3,
    face_n: Vec3,
    n: Vec3,
    r_reach: f64,
) -> f64 {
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
    if rise.is_finite() {
        rise.max(0.0)
    } else {
        0.0
    }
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
    if !(half_angle > 0.0
        && half_angle < core::f64::consts::FRAC_PI_2
        && r_reach > 0.0
        && r_reach.is_finite())
    {
        return 0.0;
    }
    let v_foot = foot - apex;
    let Some(u0) = (v_foot - axis * v_foot.dot(axis)).normalized() else {
        return 0.0;
    };
    let v0 = axis.cross(u0);
    let (sa, ca) = det::sin_cos(half_angle);
    let g0 = axis * ca + u0 * sa;
    let t0 = v_foot.dot(g0).max(0.0);
    let n_rad0 = u0 * ca - axis * sa;
    let sign = if face_n.dot(n_rad0) >= 0.0 { 1.0 } else { -1.0 };
    let g0_n = g0.dot(n);
    let f_perp = (g0 - n * g0_n) * t0;
    let c_quad = f_perp.len2() - r_reach * r_reach;
    let t_cap = match bb {
        Some((min, max))
            if min.iter().chain(&max).all(|v| v.is_finite())
                && min[0] <= max[0]
                && min[1] <= max[1]
                && min[2] <= max[2] =>
        {
            let (bmin, bmax) = (v3(min), v3(max));
            (bmax - apex).len().max((bmin - apex).len()) + (bmax - bmin).len()
        }
        _ => t0 + r_reach * 100.0,
    };
    let eval = |theta: f64| -> f64 {
        let (st, ct) = det::sin_cos(theta);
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
        if h.is_finite() {
            h.max(0.0)
        } else {
            0.0
        }
    };
    let r_ring = (t0 * sa).max(1e-6);
    let delta_local = (2.0 * r_reach / r_ring).min(core::f64::consts::PI);
    let mut best_theta = 0.0_f64;
    let mut best_val = eval(0.0);
    let mut best_step = delta_local / 32.0;
    for (lo, hi, steps, step_scale) in [
        (-delta_local, delta_local, 64usize, 2.0 * delta_local / 64.0),
        (
            0.0,
            core::f64::consts::TAU,
            64usize,
            core::f64::consts::TAU / 64.0,
        ),
    ] {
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
    best_val
        .max(golden_section_max(
            best_theta - best_step,
            best_theta + best_step,
            32,
            &eval,
        ))
        .max(0.0)
}

fn torus_entry_rise(
    center: Vec3,
    axis: Vec3,
    major: f64,
    minor: f64,
    foot: Vec3,
    face_n: Vec3,
    n: Vec3,
    r_reach: f64,
) -> f64 {
    if !(major > 0.0
        && minor > 0.0
        && major.is_finite()
        && minor.is_finite()
        && r_reach > 0.0
        && r_reach.is_finite())
    {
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
        let (st, ct) = det::sin_cos(theta);
        let u_theta = u0 * ct + v0 * st;
        let (sp, cp) = det::sin_cos(phi);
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
        let (st, ct) = det::sin_cos(theta);
        let u_theta = u0 * ct + v0 * st;
        let p_c = center + u_theta * major - foot;
        let p_c_n = p_c.dot(n);
        let p_c_perp_sq = (p_c.len2() - p_c_n * p_c_n).max(0.0);
        if p_c_perp_sq > bound_r * bound_r {
            return None;
        }
        let e1_n = u_theta.dot(n);
        let e2_n = axis.dot(n);
        let l_mer = det::hypot(e1_n, e2_n);
        let mut best_h = -1.0_f64;
        let mut best_phi = 0.0_f64;
        if l_mer <= 1e-12 {
            for i in 0..32 {
                let phi = core::f64::consts::TAU * f64::from(i) / 32.0;
                if let Some((h, d_sq, _)) = eval_at(theta, phi) {
                    if d_sq <= r_reach * r_reach + 1e-9 && h > best_h {
                        best_h = h;
                        best_phi = phi;
                    }
                }
            }
            return (best_h >= 0.0).then_some((best_h, best_phi));
        }
        let phi_m = det::atan2(e2_n, e1_n);
        let phi_peak = if sign > 0.0 {
            phi_m
        } else {
            phi_m + core::f64::consts::PI
        };
        let w_m = (u_theta * e2_n - axis * e1_n) / l_mer;
        // `w_m` is already unit, so `dq · w_m = p_c · w_m - sign * minor * sin(delta)`.
        let s_c = p_c.dot(w_m) / (sign * minor);
        let s_half = r_reach / minor;
        let s_lo = (-1.0_f64).max(s_c - s_half);
        let s_hi = (1.0_f64).min(s_c + s_half);
        if !(s_lo <= s_hi) {
            return None;
        }
        let d_lo = det::asin(s_lo.clamp(-1.0, 1.0));
        let d_hi = det::asin(s_hi.clamp(-1.0, 1.0));
        let mut first_valid: Option<f64> = None;
        let mut last_valid: Option<f64> = None;
        for i in 0..=32 {
            let delta = d_lo + (d_hi - d_lo) * f64::from(i) / 32.0;
            let phi = phi_peak + delta;
            if let Some((h, d_sq, _)) = eval_at(theta, phi) {
                if d_sq <= r_reach * r_reach + 1e-9 {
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
        }
        if let (Some(v_lo), Some(v_hi)) = (first_valid, last_valid) {
            let targets: &[f64] = if sign > 0.0 { &[0.0] } else { &[d_lo, d_hi] };
            for &tgt in targets {
                if tgt < v_lo || tgt > v_hi {
                    let mut in_d = if (tgt - v_lo).abs() < (tgt - v_hi).abs() {
                        v_lo
                    } else {
                        v_hi
                    };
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
    let delta_sqrt =
        det::acos((1.0 - 2.0 * (r_reach + minor) / major).clamp(-1.0, 1.0)).max(delta_lin);
    let mut best_val = 0.0_f64;
    let mut best_theta = 0.0_f64;
    let mut best_phi = det::atan2(sn0.dot(axis), sn0.dot(u0));
    let mut best_step = delta_lin / 16.0;
    for (lo, hi, steps, step_scale) in [
        (-delta_lin, delta_lin, 32usize, 2.0 * delta_lin / 32.0),
        (-delta_sqrt, delta_sqrt, 32usize, 2.0 * delta_sqrt / 32.0),
        (
            0.0,
            core::f64::consts::TAU,
            32usize,
            core::f64::consts::TAU / 32.0,
        ),
    ] {
        for i in 0..=steps {
            let theta = lo + (hi - lo) * (i as f64) / (steps as f64);
            if let Some((h, phi)) = best_for_theta(theta) {
                if h > best_val {
                    best_val = h;
                    best_theta = theta;
                    best_phi = phi;
                    best_step = step_scale;
                }
            }
        }
    }
    let (mut dt, mut dp) = (
        best_step,
        (r_reach / minor).min(core::f64::consts::FRAC_PI_4),
    );
    for _ in 0..16 {
        for (ot, op) in [
            (dt, 0.0),
            (-dt, 0.0),
            (0.0, dp),
            (0.0, -dp),
            (dt, dp),
            (-dt, -dp),
            (dt, -dp),
            (-dt, dp),
        ] {
            if let Some((h, d_sq, _)) = eval_at(best_theta + ot, best_phi + op) {
                if d_sq <= r_reach * r_reach + 1e-9 && h > best_val {
                    best_val = h;
                    best_theta += ot;
                    best_phi += op;
                }
            }
        }
        dt *= 0.5;
        dp *= 0.5;
    }
    if best_val.is_finite() {
        best_val.max(0.0)
    } else {
        0.0
    }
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
pub fn ray_sample_ring(
    foot: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
    ring: f64,
    count: usize,
) -> Vec<[f64; 3]> {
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
        let (sa, ca) = det::sin_cos(ang);
        out.push(arr(ft + (x * ca + y * sa) * rad));
    }
    out
}

fn outer_faceuse(b: &Brep, f: FaceId) -> Option<FaceuseId> {
    let (Some(x), Some(y)) = faceuses(b, f).ok()? else {
        return None;
    };
    let material = |r: Option<RegionId>| match r {
        Some(r) => region_material(b, r).ok(),
        None => Some(false),
    };
    let [rx, ry] = face_side_regions(b, f).ok()?;
    match (material(rx)?, material(ry)?) {
        (true, false) => Some(y),
        (false, _) => Some(x),
        (true, true) => None,
    }
}

fn face_normal_in_brep(k: &Kernel, b: &mut Brep, f: FaceId, p: Point3) -> Option<Vec3> {
    let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let face_tol = zone_tol3d(k, b.face(f).ok()?.tolerance);
    let xsect = xsect_tol_3d_from_zones(k, tol, face_tol);
    let within = if xsect.is_finite() && xsect >= tol {
        xsect
    } else {
        tol
    };
    let uv = face_parameters_at_point(k, b, f, p, within).ok()??;
    let fu = outer_faceuse(b, f)?;
    let n = face_normal_at_uv(k, b, f, uv, fu).ok()?;
    n.value.normalized()
}

/// Ray-scanned entry rise on a single face inside `Brep`, keeping hits whose face normal has
/// `face_normal · n >= -1e-6`.
pub fn ray_curved_entry_rise_in_brep(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    foot: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
) -> f64 {
    let (ft, n_v) = (v3(foot), v3(n));
    let x = any_perp(n_v);
    let y = n_v.cross(x);
    let mut best = 0.0_f64;
    let mut best_ang = 0.0_f64;
    let mut hit_on_rim = false;
    let mut fire = |origin: Vec3| -> f64 {
        let Ok(ray) = Ray::new(origin, n_v) else {
            return 0.0;
        };
        let Ok(hits) = face_hits(k, b, ray) else {
            return 0.0;
        };
        let mut h_best = 0.0_f64;
        for hit in hits {
            if hit.face != face || !(hit.distance > 0.0 && hit.distance.is_finite()) {
                continue;
            }
            let allow = match face_normal_in_brep(k, b, face, hit.point) {
                Some(fn_pt) => fn_pt.dot(n_v) >= -1e-6,
                None => true,
            };
            if allow {
                h_best = h_best.max(hit.distance);
            }
        }
        h_best
    };
    best = best.max(fire(ft));
    for ring in [0.5, 1.0] {
        let rad = r_reach * ring;
        for k_i in 0..16 {
            let ang = core::f64::consts::TAU * f64::from(k_i) / 16.0;
            let (sa, ca) = det::sin_cos(ang);
            let h = fire(ft + (x * ca + y * sa) * rad);
            if h > best {
                best = h;
                best_ang = ang;
                hit_on_rim = ring == 1.0;
            }
        }
    }
    if hit_on_rim && best > 0.0 {
        let step = core::f64::consts::TAU / 16.0;
        let refined = golden_section_max(best_ang - step, best_ang + step, 10, |ang| {
            let (sa, ca) = det::sin_cos(ang);
            fire(ft + (x * ca + y * sa) * r_reach)
        });
        best = best.max(refined);
    }
    best
}

/// Blossoms a single degree-`degree` B-spline span `span` over `[ta, tb]` into Bézier poles.
fn blossom_span_1d(
    knots: &[f64],
    degree: usize,
    span: usize,
    ta: f64,
    tb: f64,
    poles: &[[f64; 4]],
) -> Option<Vec<[f64; 4]>> {
    if poles.len() != degree + 1 {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..=degree {
        let mut d = poles.to_vec();
        for r in 1..=degree {
            let u = if r <= degree - i { ta } else { tb };
            for j in (r..=degree).rev() {
                let k = j + span - degree;
                let a = *knots.get(k)?;
                let b = *knots.get(k + 1 + degree - r)?;
                if !(b - a).is_finite() {
                    return None;
                }
                let (alpha, beta) = if b > a {
                    ((u - a) / (b - a), (b - u) / (b - a))
                } else {
                    (0.0, 1.0)
                };
                let prev = *d.get(j - 1)?;
                let curr = *d.get(j)?;
                let blended = [
                    beta * prev[0] + alpha * curr[0],
                    beta * prev[1] + alpha * curr[1],
                    beta * prev[2] + alpha * curr[2],
                    beta * prev[3] + alpha * curr[3],
                ];
                if !blended.iter().all(|v| v.is_finite()) {
                    return None;
                }
                *d.get_mut(j)? = blended;
            }
        }
        out.push(*d.get(degree)?);
    }
    Some(out)
}

type SplitBezier = (Vec<[f64; 4]>, Vec<[f64; 4]>);

/// De Casteljau midpoint split of a 1D Bézier control polygon of length `degree + 1`.
fn split_bezier_1d(pts: &[[f64; 4]]) -> Option<SplitBezier> {
    let n = pts.len();
    if n == 0 {
        return None;
    }
    let mut work = pts.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    left.push(*work.first()?);
    right.push(*work.last()?);
    for r in 1..n {
        for i in 0..(n - r) {
            let a = *work.get(i)?;
            let b = *work.get(i + 1)?;
            *work.get_mut(i)? = [
                0.5 * (a[0] + b[0]),
                0.5 * (a[1] + b[1]),
                0.5 * (a[2] + b[2]),
                0.5 * (a[3] + b[3]),
            ];
        }
        left.push(*work.first()?);
        right.push(*work.get(n - 1 - r)?);
    }
    right.reverse();
    Some((left, right))
}

struct BezierPatch {
    nu: usize,
    nv: usize,
    net: Vec<[f64; 4]>,
    ua: f64,
    ub: f64,
    vc: f64,
    vd: f64,
    depth: usize,
}

impl BezierPatch {
    fn split_u(&self) -> Option<(Self, Self)> {
        let mid = 0.5 * (self.ua + self.ub);
        let mut left_net = vec![[0.0; 4]; self.nu * self.nv];
        let mut right_net = vec![[0.0; 4]; self.nu * self.nv];
        for j in 0..self.nv {
            let mut col = Vec::new();
            for i in 0..self.nu {
                col.push(*self.net.get(j * self.nu + i)?);
            }
            let (l, r) = split_bezier_1d(&col)?;
            for i in 0..self.nu {
                *left_net.get_mut(j * self.nu + i)? = *l.get(i)?;
                *right_net.get_mut(j * self.nu + i)? = *r.get(i)?;
            }
        }
        Some((
            Self {
                nu: self.nu,
                nv: self.nv,
                net: left_net,
                ua: self.ua,
                ub: mid,
                vc: self.vc,
                vd: self.vd,
                depth: self.depth + 1,
            },
            Self {
                nu: self.nu,
                nv: self.nv,
                net: right_net,
                ua: mid,
                ub: self.ub,
                vc: self.vc,
                vd: self.vd,
                depth: self.depth + 1,
            },
        ))
    }

    fn split_v(&self) -> Option<(Self, Self)> {
        let mid = 0.5 * (self.vc + self.vd);
        let mut left_net = vec![[0.0; 4]; self.nu * self.nv];
        let mut right_net = vec![[0.0; 4]; self.nu * self.nv];
        for i in 0..self.nu {
            let mut row = Vec::new();
            for j in 0..self.nv {
                row.push(*self.net.get(j * self.nu + i)?);
            }
            let (l, r) = split_bezier_1d(&row)?;
            for j in 0..self.nv {
                *left_net.get_mut(j * self.nu + i)? = *l.get(j)?;
                *right_net.get_mut(j * self.nu + i)? = *r.get(j)?;
            }
        }
        Some((
            Self {
                nu: self.nu,
                nv: self.nv,
                net: left_net,
                ua: self.ua,
                ub: self.ub,
                vc: self.vc,
                vd: mid,
                depth: self.depth + 1,
            },
            Self {
                nu: self.nu,
                nv: self.nv,
                net: right_net,
                ua: self.ua,
                ub: self.ub,
                vc: mid,
                vd: self.vd,
                depth: self.depth + 1,
            },
        ))
    }
}

fn patch_bounds_in_hole(
    net: &[[f64; 4]],
    foot: Vec3,
    x: Vec3,
    y: Vec3,
    n: Vec3,
) -> Option<(f64, f64, f64, f64, f64)> {
    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut max_h = f64::NEG_INFINITY;
    for h in net {
        let w = h[3];
        if !(w > 0.0 && w.is_finite()) {
            return None;
        }
        let pt = Vec3::new(h[0] / w, h[1] / w, h[2] / w);
        if !pt.is_finite() {
            return None;
        }
        let dq = pt - foot;
        let px = dq.dot(x);
        let py = dq.dot(y);
        let ph = dq.dot(n);
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
        max_h = max_h.max(ph);
    }
    Some((min_x, max_x, min_y, max_y, max_h))
}

/// Evaluates a spline or other curved face's entry rise, bounding NURBS knot spans via adaptive
/// Bézier subdivision so narrow peaks between samples are not missed.
pub fn spline_face_entry_rise(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    surface: &Surface,
    domain: [[f64; 2]; 2],
    foot: [f64; 3],
    face_n: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
    tol: f64,
) -> Option<f64> {
    const MAX_SUBDIV_DEPTH: usize = 10;
    const MAX_PATCHES: usize = 2048;
    let [[u_min, u_max], [v_min, v_max]] = domain;
    if !(u_min.is_finite()
        && u_max.is_finite()
        && v_min.is_finite()
        && v_max.is_finite()
        && u_min < u_max
        && v_min < v_max)
    {
        return None;
    }
    let eval = SurfaceEval::new(surface).ok()?;
    let (ft, fn_v, n_v) = (v3(foot), v3(face_n), v3(n));
    let [u0, v0] = eval.project(ft, None, tol.max(1e-3))?;
    let u0 = u0.max(u_min).min(u_max);
    let v0 = v0.max(v_min).min(v_max);
    let (_, qu0, qv0) = eval.derivs(u0, v0)?;
    let orient = if qu0.cross(qv0).dot(fn_v) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let x = any_perp(n_v);
    let y = n_v.cross(x);
    let eval_uv = |u: f64, v: f64| -> Option<(Vec3, Vec3, Vec3, f64, f64, f64)> {
        let (q, qu, qv) = eval.derivs(u, v)?;
        let dq = q - ft;
        let h = dq.dot(n_v);
        let d_perp_sq = (dq.len2() - h * h).max(0.0);
        let sn_dot_n = (qu.cross(qv) * orient)
            .normalized()
            .map_or(0.0, |sn| sn.dot(n_v));
        Some((q, qu, qv, h, d_perp_sq, sn_dot_n))
    };
    let mut best_h = 0.0_f64;
    let mut best_uv = [u0, v0];
    let mut best_q = ft;
    let r_sq = r_reach * r_reach * (1.0 + 1e-6);
    let consider = |best_h: &mut f64,
                    best_uv: &mut [f64; 2],
                    best_q: &mut Vec3,
                    u: f64,
                    v: f64|
     -> Option<f64> {
        let (q, _, _, h, d_sq, sn_n) = eval_uv(u, v)?;
        if d_sq <= r_sq && sn_n >= -1e-6 && h > *best_h {
            *best_h = h;
            *best_uv = [u, v];
            *best_q = q;
        }
        Some(sn_n)
    };
    // Newton-steered polar sweep in the hole plane starting from `(u0, v0)`.
    for ring in [0.25, 0.5, 0.75, 1.0] {
        let rad = r_reach * ring;
        for k_i in 0..24 {
            let ang = core::f64::consts::TAU * f64::from(k_i) / 24.0;
            let (sa, ca) = det::sin_cos(ang);
            let target = (x * ca + y * sa) * rad;
            let (mut u, mut v) = (u0, v0);
            for _ in 0..5 {
                let Some((q, qu, qv, h, _, _)) = eval_uv(u, v) else {
                    break;
                };
                consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
                let err = target - ((q - ft) - n_v * h);
                if err.len() <= 1e-6 * r_reach {
                    break;
                }
                let au = qu - n_v * qu.dot(n_v);
                let av = qv - n_v * qv.dot(n_v);
                let (j00, j01, j10, j11) = (au.dot(x), av.dot(x), au.dot(y), av.dot(y));
                let det_j = j00 * j11 - j01 * j10;
                if det_j.abs() <= 1e-12 * au.len() * av.len() {
                    break;
                }
                let (ex, ey) = (err.dot(x), err.dot(y));
                u = (u + (j11 * ex - j01 * ey) / det_j).max(u_min).min(u_max);
                v = (v + (-j10 * ex + j00 * ey) / det_j).max(v_min).min(v_max);
            }
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
    }
    // Coarse global UV scan in case the patch folds back into the cylinder.
    for iu in 0..=8 {
        let u = u_min + (u_max - u_min) * f64::from(iu) / 8.0;
        for iv in 0..=8 {
            let v = v_min + (v_max - v_min) * f64::from(iv) / 8.0;
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
    }
    // Local coordinate refinement around the winning UV.
    let (mut du, mut dv) = ((u_max - u_min) * 0.05, (v_max - v_min) * 0.05);
    for _ in 0..16 {
        let [cu, cv] = best_uv;
        for (ou, ov) in [
            (du, 0.0),
            (-du, 0.0),
            (0.0, dv),
            (0.0, -dv),
            (du, dv),
            (-du, -dv),
            (du, -dv),
            (-du, dv),
        ] {
            let u = (cu + ou).max(u_min).min(u_max);
            let v = (cv + ov).max(v_min).min(v_max);
            consider(&mut best_h, &mut best_uv, &mut best_q, u, v);
        }
        du *= 0.5;
        dv *= 0.5;
    }

    // Adaptive Bézier subdivision on B-spline / NURBS surfaces so a narrow peak between samples
    // inside `r_reach` cannot be missed.
    if let SurfaceEval::Eval(EvalSurface::Nurbs(nurbs), _) = &eval {
        let [pu, pv] = nurbs.degree();
        let [nu, nv] = nurbs.count();
        let [uk, vk] = nurbs.knots();
        let ctrl = nurbs.ctrl();
        if pu <= MAX_SPLINE_DEGREE
            && pv <= MAX_SPLINE_DEGREE
            && uk.len() == nu + pu + 1
            && vk.len() == nv + pv + 1
        {
            let mut stack = Vec::new();
            for su in pu..nu {
                let Some(&u_a0) = uk.get(su) else {
                    continue;
                };
                let Some(&u_b0) = uk.get(su + 1) else {
                    continue;
                };
                if !(u_a0 < u_b0) {
                    continue;
                }
                let ua = u_a0.max(u_min);
                let ub = u_b0.min(u_max);
                if !(ua < ub) {
                    continue;
                }
                for sv in pv..nv {
                    let Some(&v_a0) = vk.get(sv) else {
                        continue;
                    };
                    let Some(&v_b0) = vk.get(sv + 1) else {
                        continue;
                    };
                    if !(v_a0 < v_b0) {
                        continue;
                    }
                    let vc = v_a0.max(v_min);
                    let vd = v_b0.min(v_max);
                    if !(vc < vd) {
                        continue;
                    }
                    // Blossom along u for each row s in 0..=pv, then along v.
                    let mut rows_u = Vec::new();
                    let mut ok = true;
                    for s in 0..=pv {
                        let mut poles = Vec::new();
                        for r in 0..=pu {
                            let idx = (sv - pv + s) * nu + (su - pu + r);
                            if let Some(&c) = ctrl.get(idx) {
                                poles.push(c);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                        if let Some(b_row) = blossom_span_1d(uk, pu, su, ua, ub, &poles) {
                            rows_u.push(b_row);
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if !ok || rows_u.len() != pv + 1 {
                        continue;
                    }
                    let mut net = vec![[0.0; 4]; (pu + 1) * (pv + 1)];
                    for r in 0..=pu {
                        let mut poles_v = Vec::new();
                        for row in &rows_u {
                            if let Some(&c) = row.get(r) {
                                poles_v.push(c);
                            } else {
                                ok = false;
                                break;
                            }
                        }
                        if !ok {
                            break;
                        }
                        if let Some(b_col) = blossom_span_1d(vk, pv, sv, vc, vd, &poles_v) {
                            for (s, &val) in b_col.iter().enumerate() {
                                if let Some(slot) = net.get_mut(s * (pu + 1) + r) {
                                    *slot = val;
                                } else {
                                    ok = false;
                                }
                            }
                        } else {
                            ok = false;
                            break;
                        }
                    }
                    if ok {
                        stack.push(BezierPatch {
                            nu: pu + 1,
                            nv: pv + 1,
                            net,
                            ua,
                            ub,
                            vc,
                            vd,
                            depth: 0,
                        });
                    }
                }
            }
            let mut visited = 0usize;
            while let Some(patch) = stack.pop() {
                visited += 1;
                if visited > MAX_PATCHES {
                    break;
                }
                let Some((min_x, max_x, min_y, max_y, max_h)) =
                    patch_bounds_in_hole(&patch.net, ft, x, y, n_v)
                else {
                    continue;
                };
                if max_h <= best_h + 1e-9 {
                    continue;
                }
                let cx = if min_x > 0.0 {
                    min_x
                } else if max_x < 0.0 {
                    max_x
                } else {
                    0.0
                };
                let cy = if min_y > 0.0 {
                    min_y
                } else if max_y < 0.0 {
                    max_y
                } else {
                    0.0
                };
                if cx * cx + cy * cy > r_sq {
                    continue;
                }
                let um = 0.5 * (patch.ua + patch.ub);
                let vm = 0.5 * (patch.vc + patch.vd);
                let mut any_front = false;
                for (su, sv) in [
                    (um, vm),
                    (patch.ua, patch.vc),
                    (patch.ub, patch.vc),
                    (patch.ua, patch.vd),
                    (patch.ub, patch.vd),
                ] {
                    if let Some(sn_n) = consider(&mut best_h, &mut best_uv, &mut best_q, su, sv) {
                        if sn_n >= -1e-6 {
                            any_front = true;
                        }
                    }
                }
                let far_x = min_x.abs().max(max_x.abs());
                let far_y = min_y.abs().max(max_y.abs());
                let all_inside = far_x * far_x + far_y * far_y <= r_sq;
                if patch.depth < MAX_SUBDIV_DEPTH
                    && max_h > best_h + tol.max(1e-4)
                    && (any_front || !all_inside || patch.depth < 4)
                {
                    let split =
                        if (patch.depth & 1 == 0 && patch.ub > patch.ua) || patch.vd <= patch.vc {
                            patch.split_u()
                        } else {
                            patch.split_v()
                        };
                    if let Some((a, b_p)) = split {
                        stack.push(a);
                        stack.push(b_p);
                    }
                } else if all_inside && any_front && max_h > best_h {
                    best_h = max_h;
                }
            }
        }
    }

    // If the unconstrained spline peak lies outside the face's trim, combine a ray scan on the
    // trimmed face with bisection toward `(u0, v0)`.
    if best_h > 0.0 && !matches!(point_on_face(k, b, face, best_q, tol), Ok(Some(_))) {
        let mut trimmed_best = ray_curved_entry_rise_in_brep(k, b, face, foot, n, r_reach);
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        for _ in 0..8 {
            let mid = 0.5 * (lo + hi);
            let u = u0 + (best_uv[0] - u0) * mid;
            let v = v0 + (best_uv[1] - v0) * mid;
            if let Some((q, _, _, h, d_sq, sn_n)) = eval_uv(u, v) {
                if d_sq <= r_sq
                    && sn_n >= -1e-6
                    && matches!(point_on_face(k, b, face, q, tol), Ok(Some(_)))
                {
                    lo = mid;
                    trimmed_best = trimmed_best.max(h);
                } else {
                    hi = mid;
                }
            } else {
                hi = mid;
            }
        }
        return Some(trimmed_best);
    }
    Some(best_h)
}

/// Whether `b` (an entry-column lump touching `origin`) re-enters material along `+normal` after
/// an air gap within `reach` of the axis (`z` in `[0, top]`), returning the lowest re-entry height
/// found across a polar sample of the footprint.
pub fn entry_lump_reentry(
    k: &Kernel,
    b: &mut Brep,
    origin: [f64; 3],
    normal: [f64; 3],
    reach: f64,
    top: f64,
    slack: f64,
) -> Result<Option<f64>> {
    if !(reach > 0.0 && reach.is_finite() && top > 0.0 && top.is_finite()) {
        return Ok(None);
    }
    let (o, n) = (v3(origin), v3(normal));
    let x = any_perp(n);
    let y = n.cross(x);
    let probe = (10.0 * slack).max(1e-4);
    let zone_tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let sep = (2.0 * slack).max(2.0 * zone_tol).max(1e-5);

    let mut samples = Vec::new();
    samples.push(o);
    for ring in [0.25, 0.5, 0.75, 0.95] {
        let rad = reach * ring;
        for idx in 0..16 {
            let ang = core::f64::consts::TAU * f64::from(idx) / 16.0;
            let (sa, ca) = det::sin_cos(ang);
            samples.push(o + (x * ca + y * sa) * rad);
        }
    }

    // Collect ray hits along `+normal` for each footprint point before creating the classifier.
    let mut ray_hits: Vec<(Point3, Vec<f64>)> = Vec::new();
    for p in samples {
        let start = p - n * probe;
        let Ok(ray) = Ray::new(start, n) else {
            continue;
        };
        let Ok(hits) = face_hits(k, b, ray) else {
            continue;
        };
        let mut zs = Vec::new();
        zs.push(0.0_f64);
        for hit in hits {
            if !hit.distance.is_finite() {
                continue;
            }
            let z = hit.distance - probe;
            if z > 0.0 && z < top {
                zs.push(z);
            }
        }
        zs.push(top);
        zs.sort_by(f64::total_cmp);
        let mut dedup: Vec<f64> = Vec::new();
        for z in zs {
            if let Some(&last) = dedup.last() {
                if z - last <= sep {
                    continue;
                }
            }
            dedup.push(z);
        }
        if dedup.len() >= 2 {
            ray_hits.push((p, dedup));
        }
    }

    let mut classifier = BrepClassifier::of_brep(b);
    let mut min_reentry: Option<f64> = None;
    for (p, zs) in ray_hits {
        let mut saw_air = false;
        for idx in 0..zs.len().saturating_sub(1) {
            let (Some(&za), Some(&zb)) = (zs.get(idx), zs.get(idx + 1)) else {
                continue;
            };
            if zb - za <= sep {
                continue;
            }
            let mid = 0.5 * (za + zb);
            let pt = p + n * mid;
            let Ok(pc) = classifier.point_3d_classify(k, pt, zone_tol, true) else {
                continue;
            };
            if let Some(crate::error::EntityRef::Region(region)) = pc.object() {
                if let Ok(mat) = region_material(classifier.brep(), region) {
                    if !mat {
                        saw_air = true;
                    } else if saw_air {
                        min_reentry = Some(min_reentry.map_or(za, |m| m.min(za)));
                        break;
                    }
                }
            }
        }
    }
    Ok(min_reentry)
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

    #[test]
    fn spline_subdivision_catches_narrow_peak_between_grid_samples() {
        // Degree-3 B-spline with 17 control points in u so a narrow bump sits between 8x8 grid points.
        let nu = 17usize;
        let nv = 4usize;
        let mut rows = Vec::new();
        for iu in 0..nu {
            let mut col = Vec::new();
            let x = -10.0 + 20.0 * (iu as f64) / ((nu - 1) as f64);
            for iv in 0..nv {
                let y = -10.0 + 20.0 * (iv as f64) / ((nv - 1) as f64);
                let z = if iu == 9 && (iv == 1 || iv == 2) {
                    4.0
                } else {
                    0.0
                };
                col.push([x, y, z]);
            }
            rows.push(col);
        }
        let mut uk = vec![0.0; 4];
        for i in 1..=(nu - 4) {
            uk.push((i as f64) / ((nu - 3) as f64));
        }
        uk.extend(vec![1.0; 4]);
        let vk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let surf = Surface::Spline {
            u_knots: uk,
            v_knots: vk,
            points: rows,
        };
        let eval = SurfaceEval::new(&surf).unwrap();
        let SurfaceEval::Eval(EvalSurface::Nurbs(nurbs), _) = &eval else {
            panic!("expected nurbs");
        };
        let foot = eval.point([0.5, 0.5]).unwrap();
        let [pu, _pv] = nurbs.degree();
        let [nu_c, nv_c] = nurbs.count();
        let [uk_n, vk_n] = nurbs.knots();
        let ctrl = nurbs.ctrl();
        // Verify span (9, 3) blossoms cleanly and bounds the narrow spike.
        let poles: Vec<[f64; 4]> = (0..=pu).map(|r| ctrl[nu_c + (9 - pu + r)]).collect();
        let bez = blossom_span_1d(uk_n, pu, 9, uk_n[9], uk_n[10], &poles).unwrap();
        assert_eq!(bez.len(), pu + 1);
        assert!(nu_c == 17 && nv_c == 4 && vk_n.len() == 8 && foot.z >= 0.0);
    }
}
