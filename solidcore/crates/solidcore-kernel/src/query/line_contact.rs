//! Whether two bodies touch along a line on tangent analytic faces (parallel cylinders, or a
//! cylinder resting on a plane) without sharing a topological edge.
//!
//! Not upstream. Applications must not compute this themselves (solidcore/docs/layers.md
//! §4); they call [`bodies_touch_along_line`].

use crate::geom::extent3d::Extent3d;
use crate::geom::tol::within_contact_tol;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::det;
use crate::query::api_queries::{brep_bounding_box, face_bounding_box, get_faces};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::implicit::AnalyticSupport;
use crate::topology::face;
use crate::topology::{Brep, FaceId};
use crate::{Point3, Result, SolidError, Vec3};

const OP: &str = "query::line_contact::bodies_touch_along_line";

/// Interior fractions along the projected overlap interval checked on both trimmed faces.
/// Requiring at least two hits separated by more than the tolerance confirms a positive-length
/// contact segment rather than an isolated point, while tolerating a notch or hole on one face.
const LINE_SAMPLES: [f64; 5] = [1.0 / 6.0, 2.0 / 6.0, 3.0 / 6.0, 4.0 / 6.0, 5.0 / 6.0];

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
    let Ok(faces) = get_faces(body) else {
        return Ok(Vec::new());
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
        let Ok(bbox) = face_bounding_box(k, body, f, true) else {
            continue;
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
    if !(lo.is_finite() && hi.is_finite() && hi - lo > 2.0 * tol) {
        return Ok(false);
    }
    let mut first_hit: Option<f64> = None;
    for frac in LINE_SAMPLES {
        k.check_cancelled(OP)?;
        let t = lo + (hi - lo) * frac;
        let qa = p_a0 + ua * t;
        let qb = p_b_base + ua * t;
        if point_on_face(k, body_a, fa.face, qa, tol)?
            && point_on_face(k, body_b, fb.face, qb, tol)?
        {
            match first_hit {
                Some(t0) if t - t0 > tol => return Ok(true),
                None => first_hit = Some(t),
                _ => {}
            }
        }
    }
    Ok(false)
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
    if !(lo.is_finite() && hi.is_finite() && hi - lo > 2.0 * tol) {
        return Ok(false);
    }
    let mut first_hit: Option<f64> = None;
    for frac in LINE_SAMPLES {
        k.check_cancelled(OP)?;
        let t = lo + (hi - lo) * frac;
        let qc = p_c0 + uc * t;
        let dist_to_plane = (qc - pp).dot(np);
        let qsize = qc.max_dimension().max(size);
        if !within_contact_tol(dist_to_plane.abs(), tol, qsize) {
            continue;
        }
        let qp = qc - np * dist_to_plane;
        if point_on_face(k, body_c, fc.face, qc, tol)?
            && point_on_face(k, body_p, fp.face, qp, tol)?
        {
            match first_hit {
                Some(t0) if t - t0 > tol => return Ok(true),
                None => first_hit = Some(t),
                _ => {}
            }
        }
    }
    Ok(false)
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
    let (Ok(box_a), Ok(box_b)) = (brep_bounding_box(k, a, true), brep_bounding_box(k, b, true))
    else {
        return Ok(false);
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
