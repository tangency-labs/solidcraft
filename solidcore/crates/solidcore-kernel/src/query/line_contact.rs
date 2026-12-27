//! Whether two bodies touch along a line on tangent analytic faces (parallel cylinders, or a
//! cylinder resting on a plane) without sharing a topological edge.
//!
//! Not upstream. Applications must not compute this themselves (solidcore/docs/layers.md
//! §4); they call [`bodies_touch_along_line`].

use crate::curve::curve::{p8::CurveIntersectOptions, Curve};
use crate::curve::line::Line;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::SolutionType;
use crate::geom::tol::within_contact_tol;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::query::api_queries::{brep_bounding_box, face_bounding_box, get_faces};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::p4::NoObject;
use crate::topology::edge;
use crate::topology::face;
use crate::topology::{Brep, FaceId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::line_contact::bodies_touch_along_line";

/// A face whose surface can meet another along a straight generator line.
enum FaceKind {
    Cylinder {
        origin: Point3,
        axis: Vec3,
        radius: f64,
    },
    Plane {
        origin: Point3,
        normal: Vec3,
    },
}

struct RuledFace {
    face: FaceId,
    kind: FaceKind,
    bbox: Extent3d,
    tol: f64,
}

fn finite_point(p: Point3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

fn collect_faces(k: &Kernel, body: &Brep) -> Result<Vec<RuledFace>> {
    let faces = match get_faces(body) {
        Ok(faces) => faces,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(Vec::new()),
    };
    let body_tol = body.tolerance();
    let mut out = Vec::new();
    for f in faces {
        k.check_cancelled(OP)?;
        let Some(surface) = face::surface(body, f)? else {
            continue;
        };
        let Some(support) = AnalyticSupport::of(surface) else {
            continue;
        };
        let kind = match support {
            AnalyticSupport::Cylinder { placement, radius } => {
                if !(radius.is_finite() && radius > 0.0 && finite_point(placement.origin())) {
                    continue;
                }
                let Ok(axis) = placement.z_axis().unitize() else {
                    continue;
                };
                FaceKind::Cylinder {
                    origin: placement.origin(),
                    axis,
                    radius,
                }
            }
            AnalyticSupport::Plane { placement, .. } => {
                if !finite_point(placement.origin()) {
                    continue;
                }
                let Ok(normal) = placement.z_axis().unitize() else {
                    continue;
                };
                FaceKind::Plane {
                    origin: placement.origin(),
                    normal,
                }
            }
            _ => continue,
        };
        let bbox = match face_bounding_box(k, body, f, true) {
            Ok(bbox) => bbox,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
        };
        if !bbox.is_defined() {
            continue;
        }
        let tol = face::tolerance(body, f)?.max(body_tol);
        out.push(RuledFace {
            face: f,
            kind,
            bbox,
            tol,
        });
    }
    Ok(out)
}

fn point_on_face(k: &Kernel, body: &mut Brep, f: FaceId, point: Point3, tol: f64) -> Result<bool> {
    let mut pc = PointClassification::new(tol);
    pc.set_src_zone_tol_3d(tol);
    point_3d_classify(
        k,
        body,
        f,
        point,
        tol,
        true,
        &mut pc,
        Point3dClassifyOptions::default(),
    )?;
    Ok(matches!(
        pc.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    ))
}

fn overlap_span(a: &Extent3d, b: &Extent3d, origin: Point3, axis: Vec3) -> [f64; 2] {
    let [a_lo, a_hi] = a.span_along(origin, axis);
    let [b_lo, b_hi] = b.span_along(origin, axis);
    [a_lo.max(b_lo), a_hi.min(b_hi)]
}

/// Exact parameter values `t ∈ [t_min, t_max]` where the straight generator segment
/// `start -> end` (parameterized linearly by `t ∈ [t_min, t_max]`) meets any boundary edge
/// (or boundary edge endpoint) of face `f` within tolerance.
#[allow(
    clippy::too_many_arguments,
    reason = "exact line-boundary crossing collector takes face, generator segment endpoints, and parameter span"
)]
fn collect_line_face_breaks(
    k: &Kernel,
    body: &Brep,
    f: FaceId,
    start: Point3,
    end: Point3,
    t_min: f64,
    t_max: f64,
    tol: f64,
    breaks: &mut Vec<f64>,
) -> Result<()> {
    let seg_vec = end - start;
    let seg_len = seg_vec.length();
    if !(seg_len.is_finite() && seg_len > 0.0) {
        return Ok(());
    }
    let Ok(seg_dir) = seg_vec.unitize() else {
        return Ok(());
    };
    let line = Line::create_line_segment(3, start, end, None)?;
    let seg_curve = Curve::from(line);
    let seg_ivl = seg_curve.natural_interval();
    let u0 = seg_ivl.min();
    let u_span = seg_ivl.max() - u0;
    if !(u_span.is_finite() && u_span > 0.0) {
        return Ok(());
    }
    let t_span = t_max - t_min;
    let seg_box = seg_curve.calculate_tight_bounding_box(k, &seg_ivl)?;
    let opts = CurveIntersectOptions::<NoObject>::default();
    let push_if_in_span = |t: f64, out: &mut Vec<f64>| {
        if t.is_finite() && t >= t_min && t <= t_max {
            out.push(t);
        }
    };

    for e in face::edges(body, f, None, false, None)? {
        k.check_cancelled(OP)?;
        let Some(edge_curve) = edge::curve(body, e)? else {
            continue;
        };
        let edge_ivl = edge::interval(body, e)?;
        let edge_tol = edge::tolerance(body, e)?.max(tol);
        let edge_box = edge_curve.calculate_tight_bounding_box(k, &edge_ivl)?;
        if !edge_box.is_defined() {
            continue;
        }
        let pair_size = seg_box
            .max_dimension()
            .max(edge_box.max_dimension())
            .max(1.0);
        if !within_contact_tol(seg_box.min_distance(&edge_box), edge_tol, pair_size) {
            continue;
        }

        // Also record edge endpoints that lie within tolerance of the generator segment, so a
        // vertex touching the generator tangentially or at a cusp is never missed.
        for ep_t in [edge_ivl.min(), edge_ivl.max()] {
            let p = edge_curve.evaluate_point(k, ep_t)?;
            if !finite_point(p) {
                continue;
            }
            let rel = p - start;
            let s = rel.dot(seg_dir);
            if s < -edge_tol || s > seg_len + edge_tol {
                continue;
            }
            let s_clamped = s.max(0.0).min(seg_len);
            let foot = start + seg_dir * s_clamped;
            let psize = p.max_dimension().max(pair_size);
            if within_contact_tol((p - foot).length(), edge_tol, psize) {
                let t = t_min + (s_clamped / seg_len) * t_span;
                push_if_in_span(t, breaks);
            }
        }

        let roots = seg_curve.global_curve_intersect::<NoObject>(
            k, &seg_ivl, edge_curve, &edge_ivl, edge_tol, &opts,
        )?;
        for sol in roots.as_slice() {
            if let Some(&u) = sol.start.parameters.first() {
                if u.is_finite() {
                    let t = t_min + ((u - u0) / u_span) * t_span;
                    push_if_in_span(t, breaks);
                }
            }
            if sol.solution_type == SolutionType::RangeOfValues {
                if let Some(&u) = sol.end.parameters.first() {
                    if u.is_finite() {
                        let t = t_min + ((u - u0) / u_span) * t_span;
                        push_if_in_span(t, breaks);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Sort and merge nearly-identical break parameters so consecutive entries bound non-degenerate
/// elementary intervals along the generator.
fn dedup_breaks(breaks: &mut Vec<f64>, span: f64) {
    cad_geom::sort::f64_total(breaks);
    let eps = 1e-9 * span.max(1.0);
    let mut unique: Vec<f64> = Vec::new();
    for &t in breaks.iter() {
        if unique.last().is_none_or(|&prev| t - prev > eps) {
            unique.push(t);
        }
    }
    *breaks = unique;
}

/// Clip `[a, b]` to the exact sub-interval where the linear function `|d0 + t * d1| <= limit`.
fn clip_linear_band(a: f64, b: f64, d0: f64, d1: f64, limit: f64) -> Option<(f64, f64)> {
    if d1 == 0.0 {
        return (d0.abs() <= limit).then_some((a, b));
    }
    let t1 = (-limit - d0) / d1;
    let t2 = (limit - d0) / d1;
    let (band_lo, band_hi) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
    let lo = a.max(band_lo);
    let hi = b.min(band_hi);
    (lo < hi).then_some((lo, hi))
}

/// Clip `[a, b]` to the exact sub-intervals (at most two) where
/// `|w0 + t * w1|` lies in `[r - limit, r + limit]`.
fn clip_cylinder_radial_band(
    a: f64,
    b: f64,
    w0: Vec3,
    w1: Vec3,
    r: f64,
    limit: f64,
) -> [Option<(f64, f64)>; 2] {
    let qa = w1.dot(w1);
    if qa == 0.0 {
        let gap = (w0.length() - r).abs();
        return if gap <= limit {
            [Some((a, b)), None]
        } else {
            [None, None]
        };
    }
    let qb = 2.0 * w0.dot(w1);
    let w0_sq = w0.dot(w0);

    // Outer bound: |w(t)|^2 <= (r + limit)^2 -> a single closed interval.
    let outer_r = r + limit;
    let c_outer = w0_sq - outer_r * outer_r;
    let disc_outer = qb * qb - 4.0 * qa * c_outer;
    if !(disc_outer.is_finite() && disc_outer >= 0.0) {
        return [None, None];
    }
    let sqrt_outer = det::sqrt(disc_outer);
    let lo = a.max((-qb - sqrt_outer) / (2.0 * qa));
    let hi = b.min((-qb + sqrt_outer) / (2.0 * qa));
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return [None, None];
    }

    // Inner exclusion: |w(t)|^2 < (r - limit)^2 (only when r > limit).
    let inner_r = r - limit;
    if inner_r <= 0.0 {
        return [Some((lo, hi)), None];
    }
    let c_inner = w0_sq - inner_r * inner_r;
    let disc_inner = qb * qb - 4.0 * qa * c_inner;
    if !(disc_inner.is_finite() && disc_inner > 0.0) {
        return [Some((lo, hi)), None];
    }
    let sqrt_inner = det::sqrt(disc_inner);
    let excl_lo = (-qb - sqrt_inner) / (2.0 * qa);
    let excl_hi = (-qb + sqrt_inner) / (2.0 * qa);
    let left = (lo < excl_lo.min(hi)).then_some((lo, excl_lo.min(hi)));
    let right = (excl_hi.max(lo) < hi).then_some((excl_hi.max(lo), hi));
    [left, right]
}

/// Update the running contiguous active segment `[run_lo, run_hi]` with a newly confirmed active
/// sub-interval `(sub_lo, sub_hi)`, returning `true` as soon as the contiguous run exceeds `tol`.
/// Contiguous pieces that meet at a shared break parameter merge; an inactive gap starts a new
/// run so two separate point contacts never combine into a line.
fn record_active_interval(
    run: &mut Option<(f64, f64)>,
    sub_lo: f64,
    sub_hi: f64,
    tol: f64,
    join_eps: f64,
) -> bool {
    if !(sub_lo.is_finite() && sub_hi.is_finite() && sub_hi > sub_lo) {
        return false;
    }
    match *run {
        Some((lo, hi)) if sub_lo - hi <= join_eps => {
            let new_hi = hi.max(sub_hi);
            *run = Some((lo, new_hi));
            new_hi - lo > tol
        }
        _ => {
            *run = Some((sub_lo, sub_hi));
            sub_hi - sub_lo > tol
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "shared exact generator break/clip/classify walker takes both bodies, face ids, generator segments, and clip closure"
)]
fn walk_generator_contact(
    k: &Kernel,
    body_a: &mut Brep,
    fa: FaceId,
    body_b: &mut Brep,
    fb: FaceId,
    a_seg: (Point3, Point3),
    b_seg: (Point3, Point3),
    t_min: f64,
    t_max: f64,
    tol: f64,
    mut clip_and_points: impl FnMut(f64, f64, f64) -> ([Option<(f64, f64)>; 2], Point3, Point3),
) -> Result<bool> {
    let mut breaks = Vec::new();
    collect_line_face_breaks(
        k,
        body_a,
        fa,
        a_seg.0,
        a_seg.1,
        t_min,
        t_max,
        tol,
        &mut breaks,
    )?;
    collect_line_face_breaks(
        k,
        body_b,
        fb,
        b_seg.0,
        b_seg.1,
        t_min,
        t_max,
        tol,
        &mut breaks,
    )?;
    dedup_breaks(&mut breaks, t_max - t_min);
    if breaks.len() < 2 {
        return Ok(false);
    }

    let join_eps = 1e-8 * (t_max - t_min).max(1.0);
    let mut run: Option<(f64, f64)> = None;

    for (&a, &b) in breaks.iter().zip(breaks.iter().skip(1)) {
        k.check_cancelled(OP)?;
        let mid_t = 0.5 * (a + b);
        let ([p0, p1], qa, qb) = clip_and_points(a, b, mid_t);
        if p0.is_none() && p1.is_none() {
            run = None;
            continue;
        }
        if point_on_face(k, body_a, fa, qa, tol)? && point_on_face(k, body_b, fb, qb, tol)? {
            for piece in [p0, p1].into_iter().flatten() {
                if record_active_interval(&mut run, piece.0, piece.1, tol, join_eps) {
                    return Ok(true);
                }
            }
        } else {
            run = None;
        }
    }
    Ok(false)
}

#[allow(
    clippy::too_many_arguments,
    reason = "exact cylinder-cylinder generator contact check passes both cylinders and their trimmed face ids"
)]
fn cylinders_touch_along_line(
    k: &Kernel,
    body_a: &mut Brep,
    fa: &RuledFace,
    pa: Point3,
    ua: Vec3,
    ra: f64,
    body_b: &mut Brep,
    fb: &RuledFace,
    pb: Point3,
    ub: Vec3,
    rb: f64,
    tol: f64,
    sin_ang_tol: f64,
) -> Result<bool> {
    if ua.cross(ub).length() > sin_ang_tol {
        return Ok(false);
    }
    let delta = pb - pa;
    let perp = delta - ua * delta.dot(ua);
    let d = perp.length();
    // Coaxial cylinders meet over a 2D surface rather than a 1D tangent line.
    if !(d.is_finite() && d > tol) {
        return Ok(false);
    }
    let dir = perp / d;
    let size = pa
        .max_dimension()
        .max(pb.max_dimension())
        .max(ra)
        .max(rb)
        .max(1.0);
    let (p_a0, p_b0) = if within_contact_tol((d - (ra + rb)).abs(), tol, size) {
        (pa + dir * ra, pb - dir * rb)
    } else if within_contact_tol((d - (ra - rb).abs()).abs(), tol, size) {
        if ra >= rb {
            (pa + dir * ra, pb + dir * rb)
        } else {
            (pa - dir * ra, pb - dir * rb)
        }
    } else {
        return Ok(false);
    };
    let p_b_base = p_b0 - ua * (p_b0 - p_a0).dot(ua);
    let [lo, hi] = overlap_span(&fa.bbox, &fb.bbox, p_a0, ua);
    if !(lo.is_finite() && hi.is_finite() && hi - lo > tol) {
        return Ok(false);
    }

    // Pad the conservative box span so crossings right on the box boundary stay strictly interior
    // to the search segment, then find every exact crossing with both faces' boundary edges.
    let pad = tol.max(1e-3);
    let t_min = lo - pad;
    let t_max = hi + pad;
    let ub_dir = if ua.dot(ub) >= 0.0 { ub } else { -ub };
    // Radial offset of generator point `p_a0 + t * ua` from cylinder B's axis is linear in `t`:
    // `w(t) = w0 + t * w1`.
    let w0 = (p_a0 - pb) - ub * (p_a0 - pb).dot(ub);
    let w1 = ua - ub * ua.dot(ub);

    walk_generator_contact(
        k,
        body_a,
        fa.face,
        body_b,
        fb.face,
        (p_a0 + ua * t_min, p_a0 + ua * t_max),
        (p_b_base + ub_dir * t_min, p_b_base + ub_dir * t_max),
        t_min,
        t_max,
        tol,
        |a, b, mid_t| {
            let qa = p_a0 + ua * mid_t;
            let qsize = qa.max_dimension().max(size);
            let limit = tol + gamma(32) * qsize.abs();
            let pieces = clip_cylinder_radial_band(a, b, w0, w1, rb, limit);
            let v = qa - pb;
            let axial = v.dot(ub);
            let v_perp = v - ub * axial;
            let qb = match v_perp.unitize() {
                Ok(u_perp) => pb + ub * axial + u_perp * rb,
                Err(_) => p_b_base + ub_dir * mid_t,
            };
            (pieces, qa, qb)
        },
    )
}

#[allow(
    clippy::too_many_arguments,
    reason = "exact cylinder-plane generator contact check passes both analytic faces and their trimmed face ids"
)]
fn cylinder_and_plane_touch_along_line(
    k: &Kernel,
    body_c: &mut Brep,
    fc: &RuledFace,
    pc: Point3,
    uc: Vec3,
    rc: f64,
    body_p: &mut Brep,
    fp: &RuledFace,
    pp: Point3,
    np: Vec3,
    tol: f64,
    sin_ang_tol: f64,
) -> Result<bool> {
    if uc.dot(np).abs() > sin_ang_tol {
        return Ok(false);
    }
    let signed = (pc - pp).dot(np);
    let size = pc.max_dimension().max(pp.max_dimension()).max(rc).max(1.0);
    if !within_contact_tol((signed.abs() - rc).abs(), tol, size) {
        return Ok(false);
    }
    let toward = if signed >= 0.0 { -np } else { np };
    let p_c0 = pc + toward * rc;
    let [lo, hi] = overlap_span(&fc.bbox, &fp.bbox, p_c0, uc);
    if !(lo.is_finite() && hi.is_finite() && hi - lo > tol) {
        return Ok(false);
    }

    let pad = tol.max(1e-3);
    let t_min = lo - pad;
    let t_max = hi + pad;
    let c_start = p_c0 + uc * t_min;
    let c_end = p_c0 + uc * t_max;
    let p_start = c_start - np * (c_start - pp).dot(np);
    let p_end = c_end - np * (c_end - pp).dot(np);
    let d0 = (p_c0 - pp).dot(np);
    let d1 = uc.dot(np);

    walk_generator_contact(
        k,
        body_c,
        fc.face,
        body_p,
        fp.face,
        (c_start, c_end),
        (p_start, p_end),
        t_min,
        t_max,
        tol,
        |a, b, mid_t| {
            let qc = p_c0 + uc * mid_t;
            let qsize = qc.max_dimension().max(size);
            let limit = tol + gamma(32) * qsize.abs();
            let piece = clip_linear_band(a, b, d0, d1, limit);
            let dist_to_plane = (qc - pp).dot(np);
            let qp = qc - np * dist_to_plane;
            ([piece, None], qc, qp)
        },
    )
}

/// Whether `a` and `b` have a pair of analytic faces (two parallel cylinders, or a cylinder and a
/// plane) that meet along a tangent generator segment longer than `tol` within `tol`.
///
/// # Errors
/// [`SolidError::InvalidInput`] when `tol` is not finite and positive; kernel topology or
/// cancellation errors.
pub fn bodies_touch_along_line(
    k: &mut Kernel,
    a: &mut Brep,
    b: &mut Brep,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "tolerance must be finite and positive",
        });
    }
    k.check_cancelled(OP)?;
    let box_a = match brep_bounding_box(k, a, true) {
        Ok(bbox) => bbox,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let box_b = match brep_bounding_box(k, b, true) {
        Ok(bbox) => bbox,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    if !box_a.is_defined() || !box_b.is_defined() {
        return Ok(false);
    }
    let body_size = box_a.max_dimension().max(box_b.max_dimension()).max(1.0);
    let body_tol = tol.max(a.tolerance()).max(b.tolerance());
    if !within_contact_tol(box_a.min_distance(&box_b), body_tol, body_size) {
        return Ok(false);
    }

    let faces_a = collect_faces(k, a)?;
    if faces_a.is_empty() {
        return Ok(false);
    }
    let faces_b = collect_faces(k, b)?;
    if faces_b.is_empty() {
        return Ok(false);
    }

    let sin_ang_tol = det::sin(k.tolerances.ang_tol_rad());
    for fa in &faces_a {
        for fb in &faces_b {
            k.check_cancelled(OP)?;
            if matches!(
                (&fa.kind, &fb.kind),
                (FaceKind::Plane { .. }, FaceKind::Plane { .. })
            ) {
                continue;
            }
            let pair_tol = tol.max(fa.tol).max(fb.tol);
            let pair_size = fa
                .bbox
                .max_dimension()
                .max(fb.bbox.max_dimension())
                .max(1.0);
            if !within_contact_tol(fa.bbox.min_distance(&fb.bbox), pair_tol, pair_size) {
                continue;
            }
            let touches = match (&fa.kind, &fb.kind) {
                (
                    FaceKind::Cylinder {
                        origin: pa,
                        axis: ua,
                        radius: ra,
                    },
                    FaceKind::Cylinder {
                        origin: pb,
                        axis: ub,
                        radius: rb,
                    },
                ) => cylinders_touch_along_line(
                    k,
                    a,
                    fa,
                    *pa,
                    *ua,
                    *ra,
                    b,
                    fb,
                    *pb,
                    *ub,
                    *rb,
                    pair_tol,
                    sin_ang_tol,
                )?,
                (
                    FaceKind::Cylinder {
                        origin: pc,
                        axis: uc,
                        radius: rc,
                    },
                    FaceKind::Plane {
                        origin: pp,
                        normal: np,
                    },
                ) => cylinder_and_plane_touch_along_line(
                    k,
                    a,
                    fa,
                    *pc,
                    *uc,
                    *rc,
                    b,
                    fb,
                    *pp,
                    *np,
                    pair_tol,
                    sin_ang_tol,
                )?,
                (
                    FaceKind::Plane {
                        origin: pp,
                        normal: np,
                    },
                    FaceKind::Cylinder {
                        origin: pc,
                        axis: uc,
                        radius: rc,
                    },
                ) => cylinder_and_plane_touch_along_line(
                    k,
                    b,
                    fb,
                    *pc,
                    *uc,
                    *rc,
                    a,
                    fa,
                    *pp,
                    *np,
                    pair_tol,
                    sin_ang_tol,
                )?,
                (FaceKind::Plane { .. }, FaceKind::Plane { .. }) => false,
            };
            if touches {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::kernel::CancelToken;
    use crate::primitive::api_primitives::create_cylinder;
    use crate::topology::brep::p3::brep_copy;

    #[test]
    fn cancelled_or_out_of_fuel_query_propagates_error_instead_of_false() {
        let mut setup = Kernel::default();
        let base_a = create_cylinder(&mut setup, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0).unwrap();
        let base_b = create_cylinder(&mut setup, Point3::new(10.0, 0.0, 0.0), 5.0, 20.0).unwrap();

        // Sanity check: uncancelled query succeeds with true.
        let mut a = brep_copy(&mut setup, &base_a).unwrap();
        let mut b = brep_copy(&mut setup, &base_b).unwrap();
        assert!(bodies_touch_along_line(&mut setup, &mut a, &mut b, 1e-5).unwrap());

        // Every poll budget before completion (covering entry, brep_bounding_box, collect_faces,
        // face_bounding_box, and the generator walker) must return Cancelled, never Ok(false).
        let mut saw_cancelled = false;
        for polls in 0..=40 {
            let mut k = Kernel::default();
            let mut a = brep_copy(&mut k, &base_a).unwrap();
            let mut b = brep_copy(&mut k, &base_b).unwrap();
            k.cancel = Some(CancelToken::after_polls(polls));
            match bodies_touch_along_line(&mut k, &mut a, &mut b, 1e-5) {
                Err(SolidError::Cancelled { .. }) => saw_cancelled = true,
                Ok(true) => break,
                other => panic!("polls={polls}: expected Cancelled or Ok(true), got {other:?}"),
            }
        }
        assert!(
            saw_cancelled,
            "must have exercised cancellation at least once"
        );

        // Same guarantee for OutOfFuel across every fuel budget before completion.
        let mut saw_out_of_fuel = false;
        for fuel in 0..=40 {
            let mut k = Kernel::default();
            let mut a = brep_copy(&mut k, &base_a).unwrap();
            let mut b = brep_copy(&mut k, &base_b).unwrap();
            k.cancel = Some(CancelToken::with_fuel(fuel));
            match bodies_touch_along_line(&mut k, &mut a, &mut b, 1e-5) {
                Err(SolidError::OutOfFuel { .. }) => saw_out_of_fuel = true,
                Ok(true) => break,
                other => panic!("fuel={fuel}: expected OutOfFuel or Ok(true), got {other:?}"),
            }
        }
        assert!(
            saw_out_of_fuel,
            "must have exercised out-of-fuel at least once"
        );
    }
}
