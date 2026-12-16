//! Centroids of one body's planar faces that lie back-to-back on a planar face of
//! another, sharing area with it: the contact a flush join overlaps so the boolean can
//! finish.
//!
//! Not upstream. Applications must not compute this themselves (solidcore/docs/layers.md
//! §4); they call [`flush_contact_points`].

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::mass::integrator::properties::face_centroid;
use crate::query::api_queries::{brep_bounding_box, face_normal_at_edge, get_faces};
use crate::query::planar_disjoint::polygons_2d_interiors_overlap;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::{self, p2::outer_faceuse};
use crate::topology::{edge, loopuse, Brep, FaceuseId};
use crate::{Point3, Result, Vec3};

/// Back-to-back contacts returned in one call. More than this is left to the caller.
pub const MAX_CONTACTS: usize = 8;

/// Most chords one edge of a face's boundary is cut into.
const MAX_EDGE_CHORDS: usize = 1024;

/// A planar face's outward unit normal, the centroid of its area, and its boundary loops
/// as closed polylines whose chords stay within a sag of the edges.
struct PlanarFace {
    normal: Vec3,
    centroid: Point3,
    loops: Vec<Vec<Point3>>,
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

/// The points of `curve` from `t0` to `t1` (both included) at chords whose midpoints stay
/// within `sag` of the curve's midpoints, halving each chord that does not, and each chord
/// longer than a quarter of the interval (so a curve whose middle happens to lie on its
/// chord is still followed), at most [`MAX_EDGE_CHORDS`] chords.
fn edge_polyline(k: &Kernel, curve: &Curve, t0: f64, t1: f64, sag: f64) -> Result<Vec<Point3>> {
    let p0 = curve.evaluate_point(k, t0)?;
    let mut out = vec![p0];
    let mut stack = vec![(t1, curve.evaluate_point(k, t1)?)];
    let (mut ta, mut pa) = (t0, p0);
    let quarter = 0.25 * (t1 - t0).abs();
    let mut chords = 0;
    while let Some(&(tb, pb)) = stack.last() {
        let tm = 0.5 * (ta + tb);
        let pm = curve.evaluate_point(k, tm)?;
        let coarse = (tb - ta).abs() > quarter || pm.distance((pa + pb) * 0.5) > sag;
        if chords + stack.len() < MAX_EDGE_CHORDS && coarse {
            stack.push((tm, pm));
            continue;
        }
        stack.pop();
        out.push(pb);
        chords += 1;
        (ta, pa) = (tb, pb);
    }
    Ok(out)
}

/// The loops of faceuse `fu` as closed polylines (the last point not repeated), each edge
/// use's edge cut into chords within `sag` ([`edge_polyline`]) and run from the edge use's
/// start vertex. `None` when a loop has an edge without a curve or a vertex.
fn boundary_loops(
    k: &Kernel,
    body: &Brep,
    fu: FaceuseId,
    sag: f64,
) -> Result<Option<Vec<Vec<Point3>>>> {
    let mut loops = Vec::new();
    for lu in eu1::faceuse_loopuses(body, fu, false, None)? {
        let mut ring: Vec<Point3> = Vec::new();
        for eu in loopuse::edgeuses(body, lu, None, None)? {
            let rec = body.edgeuse(eu)?;
            let (Some(e), Some(vu)) = (rec.edge, rec.vertexuse) else {
                return Ok(None);
            };
            let Some(v) = body.vertexuse(vu)?.vertex else {
                return Ok(None);
            };
            let start = body.vertex(v)?.point;
            let Some(curve) = edge::curve(body, e)? else {
                return Ok(None);
            };
            let ivl = edge::interval(body, e)?;
            let (lo, hi) = (ivl.min(), ivl.max());
            let mut pts = edge_polyline(k, curve, lo, hi, sag)?;
            let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
                return Ok(None);
            };
            if last.distance(start) < first.distance(start) {
                pts.reverse();
            }
            pts.pop();
            ring.extend(pts);
        }
        if ring.len() >= 2 {
            loops.push(ring);
        }
    }
    Ok(Some(loops))
}

/// Planar faces of `body` with a finite outward normal, a finite centroid, area at least
/// 1e-4 and boundary loops cut into chords within `sag`. A face the kernel cannot describe
/// is skipped, not a failure of the body.
fn planar_faces(k: &mut Kernel, body: &mut Brep, sag: f64) -> Result<Vec<PlanarFace>> {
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
        let Some(loops) = boundary_loops(k, body, fu, sag)? else {
            continue;
        };
        out.push(PlanarFace {
            normal,
            centroid,
            loops,
        });
    }
    Ok(out)
}

/// Whether the regions of `a` and `b`, two faces in one plane of unit normal `normal`,
/// overlap by more than `tol` across: their loops seen in that plane share interior
/// ([`polygons_2d_interiors_overlap`]). Faces that only meet along a side, or lie apart in
/// the plane, do not. An overlap the sweep's work budget cannot settle counts as one.
///
/// # Errors
///
/// Cancellation.
fn regions_overlap(
    k: &Kernel,
    normal: Vec3,
    a: &PlanarFace,
    b: &PlanarFace,
    tol: f64,
) -> Result<bool> {
    let Ok([_, u, v]) = normal.make_unit_ortho_vectors(None) else {
        return Ok(true);
    };
    let flat = |f: &PlanarFace| -> Vec<Vec<[f64; 2]>> {
        f.loops
            .iter()
            .map(|l| l.iter().map(|&p| [p.dot(u), p.dot(v)]).collect())
            .collect()
    };
    let (a, b) = (flat(a), flat(b));
    // boxes that do not overlap by more than `tol` on both axes: the regions cannot
    let bounds = |loops: &[Vec<[f64; 2]>]| {
        loops.iter().flatten().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[x0, y0, x1, y1], &[x, y]| [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        )
    };
    let ([ax0, ay0, ax1, ay1], [bx0, by0, bx1, by1]) = (bounds(&a), bounds(&b));
    if ax1.min(bx1) - ax0.max(bx0) <= tol || ay1.min(by1) - ay0.max(by0) <= tol {
        return Ok(false);
    }
    Ok(polygons_2d_interiors_overlap(k, &a, &b, tol)?.unwrap_or(true))
}

/// Centroids of `tool`'s planar faces that lie back-to-back on a planar face of
/// `target` and share area with it (the two faces' regions overlap in their plane by
/// more than the plane tolerance), at most [`MAX_CONTACTS`]. Empty when either body has
/// no usable size or no such contact.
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
    // chords within a quarter of the plane tolerance: a boundary seen through its chords is
    // never off by enough to make or break an overlap wider than that tolerance
    let sag = 0.25 * plane_tol;
    let tool_faces = planar_faces(k, tool, sag)?;
    let target_faces = planar_faces(k, target, sag)?;
    let mut points = Vec::new();
    for tool_face in &tool_faces {
        if points.len() >= MAX_CONTACTS {
            break;
        }
        let mut meets = false;
        for other in &target_faces {
            // back to back in one plane, and the two regions share area there (faces side
            // by side in one plane are not in contact; SCX catalogue 96)
            if faces_are_flush_contact(
                tool_face.normal,
                tool_face.centroid,
                other.normal,
                other.centroid,
                plane_tol,
            ) && regions_overlap(k, other.normal, tool_face, other, plane_tol)?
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

#[cfg(test)]
mod tests {
    use super::*;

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
