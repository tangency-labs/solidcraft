//! Entry-face rise and run-on column re-entry queries on a body.

use crate::entry_rise as k;
use cad_geom::stepped_lines::same_direction;
use cad_values::Vec3;
use solidcraft_geom::PlaneGeom;

use solidcraft_kernel::{Body, FaceLabel, FaceSurface, PointClass, probe};

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn analytic(s: &FaceSurface) -> k::AnalyticSurface {
    match *s {
        FaceSurface::Plane { normal, point } => k::AnalyticSurface::Plane { normal: arr(normal.vec()), point: arr(point) },
        FaceSurface::Cylinder { origin, axis, radius } => k::AnalyticSurface::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => k::AnalyticSurface::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => k::AnalyticSurface::Sphere { center: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => k::AnalyticSurface::Torus { center: arr(center), axis: arr(axis.vec()), major, minor },
    }
}

/// Column-major 4x4 transform matrix mapping world points into the hole's local frame (`x`, `y`
/// across the axis; `z` along `normal` above `origin`).
#[must_use]
pub fn hole_frame(origin: Vec3, normal: Vec3, x_axis: Vec3) -> [[f64; 4]; 4] {
    k::hole_frame(arr(origin), arr(normal), arr(x_axis))
}

/// Whether all eight corners of `[min, max]` satisfy `(corner - origin) · normal <= limit`.
#[must_use]
pub fn box_all_corners_below(min: Vec3, max: Vec3, origin: Vec3, normal: Vec3, limit: f64) -> bool {
    k::box_all_corners_below(arr(min), arr(max), arr(origin), arr(normal), limit)
}

/// `p + dir * dist`.
#[must_use]
pub fn offset_point(p: Vec3, dir: Vec3, dist: f64) -> Vec3 {
    v3(k::offset_point(arr(p), arr(dir), dist))
}

/// Updated cylinder prism height clamped to `(position - base) · axis + low.max(0.0)`.
#[must_use]
pub fn prism_min_height(height: f64, position: Vec3, base: Vec3, axis: Vec3, low: f64) -> f64 {
    k::prism_min_height(height, arr(position), arr(base), arr(axis), low)
}

/// Whether `body` (an entry-column lump touching `origin`) re-enters material along `+normal`
/// after an air gap within `reach` of the axis (`z` in `[0, top]`), returning the lowest
/// re-entry height found.
#[must_use]
pub fn entry_lump_reentry(body: &Body, origin: Vec3, normal: Vec3, reach: f64, top: f64, slack: f64) -> Option<f64> {
    probe::probe(body, "entry_lump_reentry", |p| k::entry_lump_reentry(p, arr(origin), arr(normal), reach, top, slack)).ok().flatten()
}

fn entry_face_outward_normal(body: &Body, face: usize, foot: Vec3, fallback: Option<[f64; 3]>) -> Option<[f64; 3]> {
    if let Ok(Some(n)) = body.face_normal_at(face, foot)
        && let Some(u) = k::unit_direction(arr(n))
    {
        return Some(u);
    }
    let sn = fallback?;
    if let Ok(sides) = body.material_sides_at(foot, v3(sn)) {
        if sides.negative && !sides.positive {
            return Some(sn);
        }
        if sides.positive && !sides.negative {
            return Some([-sn[0], -sn[1], -sn[2]]);
        }
    }
    let probe = (body.size() * 1e-5).max(1e-5);
    let pos_in = matches!(body.classify_point(v3(k::offset_point(arr(foot), sn, probe))), Ok(PointClass::Inside));
    let neg_in = matches!(body.classify_point(v3(k::offset_point(arr(foot), sn, -probe))), Ok(PointClass::Inside));
    match (neg_in, pos_in) {
        (true, false) => Some(sn),
        (false, true) => Some([-sn[0], -sn[1], -sn[2]]),
        _ => None,
    }
}

fn analytic_entry_rise(
    body: &Body,
    face: usize,
    surf: k::AnalyticSurface,
    position: Vec3,
    foot: Vec3,
    normal: Vec3,
    reach: f64,
    bb: Option<([f64; 3], [f64; 3])>,
    tol: f64,
) -> f64 {
    let fallback = k::analytic_surface_normal(surf, arr(foot));
    let Some(face_n) = entry_face_outward_normal(body, face, foot, fallback) else {
        return 0.0;
    };
    k::analytic_entry_rise(surf, face_n, arr(position), arr(foot), arr(normal), reach, bb, tol)
}

fn held_ray_curved_entry_rise(body: &Body, face: usize, foot: Vec3, normal: Vec3, r_reach: f64) -> f64 {
    let along = arr(normal);
    let mut best = 0.0_f64;
    let fire = |origin: [f64; 3]| -> f64 {
        let Ok(hits) = body.face_hits_by_ray(origin, along) else {
            return 0.0;
        };
        let mut h_best = 0.0_f64;
        for hit in hits {
            if hit.face != face || !(hit.distance > 0.0 && hit.distance.is_finite()) {
                continue;
            }
            let pt = v3(hit.point);
            if body.face_normal_at(face, pt).is_ok_and(|opt| opt.is_none_or(|fn_pt| k::dot_at_least(arr(fn_pt), along, -1e-6))) {
                h_best = h_best.max(hit.distance);
            }
        }
        h_best
    };
    best = best.max(fire(arr(foot)));
    for ring in [0.5, 1.0] {
        for origin in k::ray_sample_ring(arr(foot), along, r_reach, ring, 16) {
            best = best.max(fire(origin));
        }
    }
    best
}

fn curved_entry_rise(
    body: &Body,
    face: usize,
    position: Vec3,
    foot: Vec3,
    normal: Vec3,
    reach: f64,
    bb: Option<([f64; 3], [f64; 3])>,
    tol: f64,
) -> f64 {
    // A lemon (a turned barrel's side, #34092) had no analytic surface before it was read as a
    // torus: its rise is found on its exact surface, as it was then.
    if let Some(surf) = solidcraft_kernel::face_surface(body, face).filter(|s| !s.is_lemon()) {
        return analytic_entry_rise(body, face, analytic(&surf), position, foot, normal, reach, bb, tol);
    }
    let Some(face_n) = entry_face_outward_normal(body, face, foot, None) else {
        return 0.0;
    };
    if !k::dot_greater(face_n, arr(normal), 0.1) {
        return 0.0;
    }
    let (d0, r_reach) = k::effective_reach(arr(position), arr(foot), arr(normal), reach);
    let max_h = k::max_box_rise(bb, arr(foot), arr(normal), tol);
    let rise_from_foot = if body.takes_exact_queries() {
        let spline_rise = body.try_record().ok().and_then(|r| r.faces.get(face)).and_then(|rec| {
            let eval = probe::surface_eval(&rec.surface)?;
            probe::probe(body, "spline_face_entry_rise", |p| {
                k::spline_face_entry_rise(&eval, p, face, rec.domain, arr(foot), face_n, arr(normal), r_reach, tol)
            })
            .ok()
            .flatten()
        });
        match spline_rise {
            Some(r) => r,
            None => probe::probe(body, "ray_face_entry_rise", |p| k::ray_curved_entry_rise_in_brep(p, face, arr(foot), arr(normal), r_reach))
                .unwrap_or(0.0),
        }
    } else {
        held_ray_curved_entry_rise(body, face, foot, normal, r_reach)
    };
    let total = d0 + rise_from_foot.min(max_h);
    if total.is_finite() { total.max(0.0) } else { 0.0 }
}

/// Whether `body` has a flat face square to the hole axis (facing `normal`) that holds `position`
/// within `tol`, on its edge included. Square is as exact as directions are kept: a face leaning
/// only 1e-5 rad has a rise of its own across the hole (#17873), and that is no wall.
#[must_use]
pub fn enters_square(body: &Body, position: Vec3, normal: Vec3, tol: f64) -> bool {
    let near = body.faces_near(position, tol);
    (0..body.face_count()).filter(|&face| near.as_ref().and_then(|n| n.get(face)).is_none_or(|near| *near)).any(|face| {
        body.planar_face(face).is_some_and(|plane| {
            let (facing, along) = (arr(plane.normal()), arr(normal));
            // `same_direction` takes either way round, so the side the face looks to is asked too.
            k::dot_greater(facing, along, 0.0) && same_direction(facing, along)
        }) && matches!(body.point_lies_on_face(face, position, tol), Ok(Some(_)))
    })
}

#[cfg(test)]
thread_local! {
    /// The faces [`body_entry_rise`] looked at past the box cull, on this thread.
    pub(crate) static FACES_LOOKED_AT: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// How far a planar or curved face of `body` containing `position` rises above the hole plane
/// `(position, normal)` within `reach` of the axis.
///
/// Only a face holding `position` within `tol` counts (each kind of face below checks it with
/// `point_lies_on_face`), and the kernel names the faces whose boxes lie within `tol` of it
/// ([`Body::faces_near`]): the others are skipped before any exact test. Over the 8 calls of #11615's script (modelled threads, then holes) it
/// looks at 8 faces in all, one a call, instead of the 1,169 faces of the bodies it is given.
#[must_use]
pub fn body_entry_rise(body: &Body, position: Vec3, normal: Vec3, reach: f64, tol: f64) -> f64 {
    if body.is_mesh() || !(reach > 0.0 && reach.is_finite()) {
        return 0.0;
    }
    let bb = body.exact_bounds().ok().map(|b| (arr(b.min), arr(b.max)));
    if let Some((min, max)) = bb
        && !k::box_contains(min, max, arr(position), tol)
    {
        return 0.0;
    }
    let mut best = 0.0_f64;
    // None (a body the kernel cannot box): every face is looked at, as before.
    let near = body.faces_near(position, tol);
    for face in 0..body.face_count() {
        if near.as_ref().and_then(|n| n.get(face)).is_some_and(|near| !near) {
            continue;
        }
        #[cfg(test)]
        FACES_LOOKED_AT.with(|c| c.set(c.get() + 1));
        match solidcraft_kernel::face_label(body, face) {
            FaceLabel::Plane => {
                let Some(fp) = body.planar_face(face) else { continue };
                let Some(rise) = k::planar_if_on_plane(arr(fp.origin), arr(fp.normal()), arr(position), arr(normal), reach, tol) else {
                    continue;
                };
                if rise <= best {
                    continue;
                }
                if matches!(body.point_lies_on_face(face, position, tol), Ok(Some(_))) {
                    best = rise;
                }
            }
            FaceLabel::Spline => {
                if !body
                    .try_record()
                    .ok()
                    .and_then(|r| r.faces.get(face))
                    .is_some_and(|rec| k::spline_hull_contains(&rec.surface, arr(position), tol))
                {
                    continue;
                }
                let Ok(Some(foot)) = body.point_lies_on_face(face, position, tol) else { continue };
                if let Some(fp) = body.planar_face(face) {
                    if let Some(rise) = k::planar_entry_rise(arr(fp.normal()), arr(normal), reach) {
                        best = best.max(rise);
                    }
                } else {
                    best = best.max(curved_entry_rise(body, face, position, foot, normal, reach, bb, tol));
                }
            }
            FaceLabel::Other => {
                // A lemon is labelled Other only by a kernel holding its body (loopback); it is
                // read on its exact surface, as above.
                if let Some(surf) = solidcraft_kernel::face_surface(body, face).filter(|s| !s.is_lemon()) {
                    if let FaceSurface::Plane { normal: fn_n, point } = surf {
                        let Some(rise) = k::planar_if_on_plane(arr(point), arr(fn_n.vec()), arr(position), arr(normal), reach, tol) else {
                            continue;
                        };
                        if rise <= best {
                            continue;
                        }
                        if matches!(body.point_lies_on_face(face, position, tol), Ok(Some(_))) {
                            best = rise;
                        }
                        continue;
                    }
                    let surf = analytic(&surf);
                    if let Some(dist) = k::analytic_nearest_dist(surf, arr(position))
                        && dist > tol
                    {
                        continue;
                    }
                    let Ok(Some(foot)) = body.point_lies_on_face(face, position, tol) else { continue };
                    best = best.max(analytic_entry_rise(body, face, surf, position, foot, normal, reach, bb, tol));
                } else {
                    let Ok(Some(foot)) = body.point_lies_on_face(face, position, tol) else { continue };
                    best = best.max(curved_entry_rise(body, face, position, foot, normal, reach, bb, tol));
                }
            }
        }
    }
    best
}
