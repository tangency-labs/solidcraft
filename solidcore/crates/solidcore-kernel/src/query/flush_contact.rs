//! Centroids of one body's planar faces that lie back-to-back on a planar face of
//! another: the contact a flush join overlaps so the boolean can finish. And whether two faces of
//! one body turn back on each other at an edge between them ([`faces_turn_back`]).
//!
//! Not upstream. Applications must not compute this themselves (solidcore/docs/layers.md
//! §4); they call [`flush_contact_points`].

use crate::curve::curve::{p8::CurveIntersectOptions, Curve};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::SolutionType;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::face_centroid;
use crate::query::api_queries::{
    brep_bounding_box, face_bounding_box, face_normal_at_edge, get_edges, get_faces,
};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::surface::p4::NoObject;
use crate::topology::edge;
use crate::topology::face::{
    self,
    p2::{interior_line_samples, outer_faceuse},
};
use crate::topology::{Brep, FaceId};
use crate::{Point3, Result, Vec3};

/// Back-to-back contacts returned in one call. More than this is left to the caller.
pub const MAX_CONTACTS: usize = 8;

/// A planar face's topology id, outward unit normal, area centroid, and tight 3D bounding box.
struct PlanarFace {
    face: FaceId,
    normal: Vec3,
    centroid: Point3,
    bbox: Extent3d,
}

/// Whether `tool` lies back-to-back on `target`: opposite unit normals, and the tool
/// centroid is within `plane_tol` of the target's plane.
#[must_use]
pub fn faces_are_flush_contact(
    tool_normal: Vec3,
    tool_centroid: Point3,
    target_normal: Vec3,
    target_centroid: Point3,
    plane_tol: f64,
) -> bool {
    tool_normal.dot(target_normal) < -1.0 + 1e-4
        && target_normal
            .dot(Vec3::between(target_centroid, tool_centroid))
            .abs()
            < plane_tol
}

/// The span of `body` used to set the plane tolerance: the tight bounding box's
/// diagonal, when that is finite and positive.
fn body_span(k: &Kernel, body: &Brep) -> Option<f64> {
    let bounds = brep_bounding_box(k, body, true).ok()?;
    let size = (bounds.max() - bounds.min()).length();
    (size.is_finite() && size > 0.0).then_some(size)
}

/// Planar faces of `body` with a finite outward normal, a finite centroid, and area at
/// least 1e-4. A face the kernel cannot describe is skipped, not a failure of the body.
fn planar_faces(k: &mut Kernel, body: &mut Brep) -> Result<Vec<PlanarFace>> {
    let Ok(faces) = get_faces(body) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for f in faces {
        let Some(surface) = face::surface(body, f)? else {
            continue;
        };
        let Ok(planarity) = surface.is_planar(k, face::tolerance(body, f)?) else {
            continue;
        };
        if !planarity.is_planar {
            continue;
        }
        let Some(&e) = face::edges(body, f, None, false, None)?.first() else {
            continue;
        };
        let Some(fu) = outer_faceuse(body, f)? else {
            continue;
        };
        let Ok(frame) = face_normal_at_edge(k, body, e, f, fu) else {
            continue;
        };
        let normal = frame.normal.value;
        if !normal.x.is_finite() || !normal.y.is_finite() || !normal.z.is_finite() {
            continue;
        }
        let Ok((area, centroid)) = face_centroid(k, body, f, 1e-8) else {
            continue;
        };
        if area < 1e-4
            || !area.is_finite()
            || !centroid.x.is_finite()
            || !centroid.y.is_finite()
            || !centroid.z.is_finite()
        {
            continue;
        }
        let Ok(bbox) = face_bounding_box(k, body, f, true) else {
            continue;
        };
        if !bbox.is_defined() {
            continue;
        }
        out.push(PlanarFace {
            face: f,
            normal,
            centroid,
            bbox,
        });
    }
    Ok(out)
}

/// Orthogonal projection of `p` onto the plane through `origin` with unit normal `normal`.
fn project_to_plane(p: Point3, origin: Point3, normal: Vec3) -> Point3 {
    p - normal * normal.dot(Vec3::between(origin, p))
}

/// Whether `p` (projected onto `dst`'s plane) lies strictly in the interior of face `dst`
/// (`PointClassType::Face`). Boundary edges and vertices return `false`, so edge-only or
/// corner-only touches do not count as positive-area overlap.
fn point_strictly_in_face(
    k: &Kernel,
    body: &mut Brep,
    dst: &PlanarFace,
    p: Point3,
) -> Result<bool> {
    let tol = face::tolerance(body, dst.face)?.max(body.tolerance());
    let projected = project_to_plane(p, dst.centroid, dst.normal);
    let mut pc = PointClassification::new(tol);
    pc.set_src_zone_tol_3d(tol);
    point_3d_classify(
        k,
        body,
        dst.face,
        projected,
        tol,
        true,
        &mut pc,
        Point3dClassifyOptions::default(),
    )?;
    Ok(pc.point_class() == PointClassType::Face)
}

/// One point known to lie strictly inside `pf`: its centroid when that falls in the face,
/// otherwise the first interior line sample that classifies strictly inside `pf` (handles
/// concave faces and faces with holes whose centroid sits outside the material).
fn face_interior_probe(k: &Kernel, body: &mut Brep, pf: &PlanarFace) -> Result<Option<Point3>> {
    if point_strictly_in_face(k, body, pf, pf.centroid)? {
        return Ok(Some(pf.centroid));
    }
    for sample in interior_line_samples(k, body, pf.face, 0.5)? {
        if point_strictly_in_face(k, body, pf, sample)? {
            return Ok(Some(sample));
        }
    }
    Ok(None)
}

/// Trimmed boundary curves, parameter intervals, and tight 3D boxes of face `f`.
fn face_edge_curves(
    k: &Kernel,
    body: &Brep,
    f: FaceId,
) -> Result<Vec<(Curve, Extent1d, Extent3d)>> {
    let mut out = Vec::new();
    for e in face::edges(body, f, None, false, None)? {
        let Some(curve) = edge::curve(body, e)? else {
            continue;
        };
        let ivl = edge::interval(body, e)?;
        let bbox = curve.calculate_tight_bounding_box(k, &ivl)?;
        if bbox.is_defined() {
            out.push((curve.clone(), ivl, bbox));
        }
    }
    Ok(out)
}

/// Whether any boundary edge of `src_edges` enters the strict interior of `dst_face`: either
/// an edge endpoint lies strictly inside `dst_face`, or a sub-interval between consecutive
/// crossings with `dst_edges` has its midpoint strictly inside `dst_face`.
fn edges_enter_face(
    k: &Kernel,
    src_edges: &[(Curve, Extent1d, Extent3d)],
    dst_edges: &[(Curve, Extent1d, Extent3d)],
    dst_body: &mut Brep,
    dst_face: &PlanarFace,
    plane_tol: f64,
) -> Result<bool> {
    let opts = CurveIntersectOptions::<NoObject>::default();
    for (curve, ivl, ebox) in src_edges {
        if ebox.min_distance(&dst_face.bbox) > plane_tol {
            continue;
        }
        let t_min = ivl.min();
        let t_max = ivl.max();
        let p_start = curve.evaluate_point(k, t_min)?;
        if point_strictly_in_face(k, dst_body, dst_face, p_start)? {
            return Ok(true);
        }
        let p_end = curve.evaluate_point(k, t_max)?;
        if point_strictly_in_face(k, dst_body, dst_face, p_end)? {
            return Ok(true);
        }
        let mut params = vec![t_min, t_max];
        for (other_curve, other_ivl, other_box) in dst_edges {
            if ebox.min_distance(other_box) > plane_tol {
                continue;
            }
            let roots = curve.global_curve_intersect::<NoObject>(
                k,
                ivl,
                other_curve,
                other_ivl,
                plane_tol,
                &opts,
            )?;
            for sol in roots.as_slice() {
                if let Some(&t) = sol.start.parameters.first() {
                    if t.is_finite() && t > t_min && t < t_max {
                        params.push(t);
                    }
                }
                if sol.solution_type == SolutionType::RangeOfValues {
                    if let Some(&t) = sol.end.parameters.first() {
                        if t.is_finite() && t > t_min && t < t_max {
                            params.push(t);
                        }
                    }
                }
            }
        }
        params.sort_by(f64::total_cmp);
        let span = (t_max - t_min).abs();
        let eps = 1e-9 * span;
        for (&a, &b) in params.iter().zip(params.iter().skip(1)) {
            if b - a <= eps {
                continue;
            }
            let mid = curve.evaluate_point(k, 0.5 * (a + b))?;
            if point_strictly_in_face(k, dst_body, dst_face, mid)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether two coplanar planar faces have positive-area overlap (`int(A) ∩ int(B) ≠ ∅`).
///
/// For connected planar faces, `int(A) ∩ int(B) ≠ ∅` holds if and only if either an interior
/// point of one face lies strictly inside the other (covering containment and identical faces),
/// or a boundary edge of one face enters the strict interior of the other (covering partial
/// and crossing overlaps where neither interior probe lands inside the other face).
fn coplanar_faces_overlap(
    k: &Kernel,
    tool: &mut Brep,
    tool_face: &PlanarFace,
    target: &mut Brep,
    target_face: &PlanarFace,
    plane_tol: f64,
) -> Result<bool> {
    if tool_face.bbox.min_distance(&target_face.bbox) > plane_tol {
        return Ok(false);
    }
    if let Some(p) = face_interior_probe(k, tool, tool_face)? {
        if point_strictly_in_face(k, target, target_face, p)? {
            return Ok(true);
        }
    }
    if let Some(p) = face_interior_probe(k, target, target_face)? {
        if point_strictly_in_face(k, tool, tool_face, p)? {
            return Ok(true);
        }
    }
    let tool_edges = face_edge_curves(k, tool, tool_face.face)?;
    let target_edges = face_edge_curves(k, target, target_face.face)?;
    if edges_enter_face(
        k,
        &tool_edges,
        &target_edges,
        target,
        target_face,
        plane_tol,
    )? {
        return Ok(true);
    }
    edges_enter_face(k, &target_edges, &tool_edges, tool, tool_face, plane_tol)
}

/// Centroids of `tool`'s planar faces that lie back-to-back on and overlap a planar face of
/// `target`, at most [`MAX_CONTACTS`]. Empty when either body has no usable size or
/// no such contact.
///
/// # Errors
///
/// Those of listing the faces or of a face query that is not skipped.
pub fn flush_contact_points(
    k: &mut Kernel,
    target: &mut Brep,
    tool: &mut Brep,
) -> Result<Vec<Point3>> {
    let Some(size) = body_span(k, target)
        .zip(body_span(k, tool))
        .map(|(a, b)| a.max(b))
    else {
        return Ok(Vec::new());
    };
    if !(size.is_finite() && size > 0.0 && size < 1e7) {
        return Ok(Vec::new());
    }
    let plane_tol = (size * 1e-4).max(1e-3);
    let tool_faces = planar_faces(k, tool)?;
    let target_faces = planar_faces(k, target)?;
    let mut points = Vec::new();
    for tool_face in &tool_faces {
        if points.len() >= MAX_CONTACTS {
            break;
        }
        let mut meets = false;
        for other in &target_faces {
            if faces_are_flush_contact(
                tool_face.normal,
                tool_face.centroid,
                other.normal,
                other.centroid,
                plane_tol,
            ) && coplanar_faces_overlap(k, tool, tool_face, target, other, plane_tol)?
            {
                meets = true;
                break;
            }
        }
        if meets {
            points.push(tool_face.centroid);
        }
    }
    Ok(points)
}

/// The cosine two faces' outward normals at an edge between them are below when the faces turn back
/// on each other there: opposite to within a hundredth of a radian.
const TURNED_BACK: f64 = -0.999_95;

/// Whether two faces of `body` turn back on each other at an edge between them, their outward
/// normals at its middle opposite to within a hundredth of a radian: the walls of a slot, or the
/// sides of a fin, with no width left between them. A face whose normal is not known there is not
/// counted, nor is an edge that does not join exactly two different faces.
///
/// # Errors
/// A cancel or an empty work budget, and those of the topology lists ([`edge::faces`],
/// [`outer_faceuse`]).
pub fn faces_turn_back(k: &Kernel, body: &mut Brep) -> Result<bool> {
    let Ok(edges) = get_edges(body) else {
        return Ok(false);
    };
    for e in edges {
        k.check_cancelled("query::flush_contact::faces_turn_back")?;
        let [f, g] = edge::faces(body, e, None)?[..] else {
            continue;
        };
        let mut normal = |f: FaceId| -> Result<Option<Vec3>> {
            let Some(fu) = outer_faceuse(body, f)? else {
                return Ok(None);
            };
            match face_normal_at_edge(k, body, e, f, fu) {
                Ok(frame) => Ok(Some(frame.normal.value)),
                Err(stop) if stop.is_cancelled() => Err(stop),
                Err(_) => Ok(None),
            }
        };
        if let (Some(a), Some(b)) = (normal(f)?, normal(g)?) {
            if a.dot(b) < TURNED_BACK {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::CancelToken;
    use crate::primitive::api_primitives::{create_box, create_tetrahedron};

    /// A tetrahedron whose two long faces meet along an edge at the angle whose tangent is
    /// `opening` / 10: their outward normals there are opposite to within that angle, so it turns
    /// back at 0.05 (0.005 rad) and not at 0.2 (0.02 rad), either side of a hundredth.
    #[test]
    fn faces_a_hundredth_of_a_radian_from_flat_on_each_other_turn_back() {
        for (opening, turns) in [(0.05, true), (0.2, false)] {
            let mut k = Kernel::default();
            let corners = [
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 8.0],
                [10.0, 0.0, 4.0],
                [10.0, opening, 4.0],
            ];
            let corners = corners.map(|[x, y, z]| Point3::new(x, y, z));
            let mut b = create_tetrahedron(&mut k, corners).unwrap();
            assert_eq!(faces_turn_back(&k, &mut b).unwrap(), turns, "{opening}");
        }
        let mut k = Kernel::default();
        let mut square = create_box(&mut k, Point3::ZERO, 6.0, 7.0, 8.0).unwrap();
        assert!(!faces_turn_back(&k, &mut square).unwrap());
    }

    /// A stop is an error, never "no face turns back".
    #[test]
    fn a_stop_is_not_an_answer() {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 6.0, 7.0, 8.0).unwrap();
        k.set_cancel_token(CancelToken::after_polls(1));
        assert!(faces_turn_back(&k, &mut b).unwrap_err().is_cancelled());
    }

    #[test]
    fn opposite_coplanar_faces_are_a_flush_contact() {
        let n_tool = Vec3::new(0.0, -1.0, 0.0);
        let n_target = Vec3::new(0.0, 1.0, 0.0);
        let tool_c = Point3::new(5.0, 10.0, 5.0);
        let target_c = Point3::new(5.0, 10.0, 5.0);
        assert!(faces_are_flush_contact(
            n_tool, tool_c, n_target, target_c, 1e-3
        ));
        // Same-direction faces are not back-to-back.
        assert!(!faces_are_flush_contact(
            n_target, tool_c, n_target, target_c, 1e-3
        ));
        // A centroid a centimetre off the plane is not a flush contact at 1e-3 mm.
        let off = Point3::new(5.0, 10.1, 5.0);
        assert!(!faces_are_flush_contact(
            n_tool, off, n_target, target_c, 1e-3
        ));
    }
}
