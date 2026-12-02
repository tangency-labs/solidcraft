//! Entry-face rise and run-on column re-entry queries ([`solidcore::geom::entry_rise`]):
//! ops adapts records, bodies, and orders without performing floating-point arithmetic.

use solidcore::geom::entry_rise as k;
use solidcore_record::brep::Surface;

use crate::body::Body;
use crate::error::{Error, Result};
use crate::order::{self, Order};
use crate::session::with_body;

pub use k::AnalyticSurface;

/// Column-major 4x4 transform matrix mapping world points into the hole's local frame.
#[must_use]
pub fn hole_frame(origin: [f64; 3], normal: [f64; 3], x_axis: [f64; 3]) -> [[f64; 4]; 4] {
    k::hole_frame(origin, normal, x_axis)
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
    k::box_all_corners_below(min, max, origin, normal, limit)
}

/// Whether the enclosing box `[min, max]` inflated by `tol` contains `point`.
#[must_use]
pub fn box_contains(min: [f64; 3], max: [f64; 3], point: [f64; 3], tol: f64) -> bool {
    k::box_contains(min, max, point, tol)
}

/// `p + dir * dist`.
#[must_use]
pub fn offset_point(p: [f64; 3], dir: [f64; 3], dist: f64) -> [f64; 3] {
    k::offset_point(p, dir, dist)
}

/// Unit direction of `v`, or `None` when shorter than `1e-9` or not finite.
#[must_use]
pub fn unit_direction(v: [f64; 3]) -> Option<[f64; 3]> {
    k::unit_direction(v)
}

/// Whether `a · b >= min_dot`.
#[must_use]
pub fn dot_at_least(a: [f64; 3], b: [f64; 3], min_dot: f64) -> bool {
    k::dot_at_least(a, b, min_dot)
}

/// Whether `a · b > min_dot`.
#[must_use]
pub fn dot_greater(a: [f64; 3], b: [f64; 3], min_dot: f64) -> bool {
    k::dot_greater(a, b, min_dot)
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
    k::prism_min_height(height, position, base, axis, low)
}

/// Planar entry rise for `face_normal` against `hole_normal` within `reach`.
#[must_use]
pub fn planar_entry_rise(face_normal: [f64; 3], hole_normal: [f64; 3], reach: f64) -> Option<f64> {
    k::planar_entry_rise(face_normal, hole_normal, reach)
}

/// Planar entry rise when `position` lies within `tol` of `(face_origin, face_normal)`.
#[must_use]
pub fn planar_if_on_plane(
    face_origin: [f64; 3],
    face_normal: [f64; 3],
    position: [f64; 3],
    hole_normal: [f64; 3],
    reach: f64,
    tol: f64,
) -> Option<f64> {
    k::planar_if_on_plane(face_origin, face_normal, position, hole_normal, reach, tol)
}

/// Height offset `d0` from `position` to `foot` along `normal` and widened reach `r_reach`.
#[must_use]
pub fn effective_reach(
    position: [f64; 3],
    foot: [f64; 3],
    normal: [f64; 3],
    reach: f64,
) -> (f64, f64) {
    k::effective_reach(position, foot, normal, reach)
}

/// Upper bound on height above `foot` along `normal` from an enclosing box `bb`.
#[must_use]
pub fn max_box_rise(
    bb: Option<([f64; 3], [f64; 3])>,
    foot: [f64; 3],
    normal: [f64; 3],
    slack: f64,
) -> f64 {
    k::max_box_rise(bb, foot, normal, slack)
}

/// Analytic surface outward normal direction (up to material sign) at `p`.
#[must_use]
pub fn analytic_surface_normal(surf: AnalyticSurface, p: [f64; 3]) -> Option<[f64; 3]> {
    k::analytic_surface_normal(surf, p)
}

/// Distance from `p` to the nearest point on `surf`, when closed-form nearest exists.
#[must_use]
pub fn analytic_nearest_dist(surf: AnalyticSurface, p: [f64; 3]) -> Option<f64> {
    k::analytic_nearest_dist(surf, p)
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
    k::analytic_entry_rise(surf, face_n, position, foot, normal, reach, bb, tol)
}

/// Whether the control-point hull of `surface` (inflated by `tol`) contains `p`.
#[must_use]
pub fn spline_hull_contains(surface: &Surface, p: [f64; 3], tol: f64) -> bool {
    let Ok(converted) = solidcore_convert::surface(surface) else {
        return true;
    };
    k::spline_hull_contains(&converted, p, tol)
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
    k::ray_sample_ring(foot, n, r_reach, ring, count)
}

/// Evaluates a spline face's entry rise inside `body` using adaptive Bézier subdivision and
/// trim verification.
///
/// # Errors
/// [`Error::Argument`] for an invalid face index or non-convertible surface; kernel query errors.
pub fn spline_face_entry_rise(
    body: &Body,
    order: &Order,
    surface: &Surface,
    domain: [[f64; 2]; 2],
    face: usize,
    foot: [f64; 3],
    face_n: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
    tol: f64,
) -> Result<Option<f64>> {
    let f = order::face(order, face)?;
    let converted = solidcore_convert::surface(surface).map_err(|_| Error::Argument)?;
    with_body("spline_face_entry_rise", body, |core_k, b| {
        Ok(k::spline_face_entry_rise(
            core_k, b, f, &converted, domain, foot, face_n, n, r_reach, tol,
        ))
    })
}

/// Ray-scanned entry rise on record face `face` of `body`.
///
/// # Errors
/// [`Error::Argument`] for an invalid face index; kernel query errors.
pub fn ray_face_entry_rise(
    body: &Body,
    order: &Order,
    face: usize,
    foot: [f64; 3],
    n: [f64; 3],
    r_reach: f64,
) -> Result<f64> {
    let f = order::face(order, face)?;
    with_body("ray_face_entry_rise", body, |core_k, b| {
        Ok(k::ray_curved_entry_rise_in_brep(
            core_k, b, f, foot, n, r_reach,
        ))
    })
}

/// Whether `body` (an entry-column lump touching `origin`) re-enters material along `+normal`
/// after an air gap within `reach` of the axis (`z` in `[0, top]`), returning the lowest
/// re-entry height found.
///
/// # Errors
/// Kernel query errors from ray intersection or point classification.
pub fn entry_lump_reentry(
    body: &Body,
    origin: [f64; 3],
    normal: [f64; 3],
    reach: f64,
    top: f64,
    slack: f64,
) -> Result<Option<f64>> {
    with_body("entry_lump_reentry", body, |core_k, b| {
        k::entry_lump_reentry(core_k, b, origin, normal, reach, top, slack)
    })
}
