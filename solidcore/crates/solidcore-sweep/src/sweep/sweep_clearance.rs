//! Whether a swept solid runs into itself: an edge of the solid that passes through a face it
//! does not bound, away from its own ends. A sweep whose path comes back past its start can
//! carry its start section into the returning tube, and its walls cross there though each face
//! is sound and the solid's check passes.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`an_edge_pierces_a_face`] | (none) |
//!
//! Deviations: none (new code). Only edge and face pairs whose boxes overlap are solved
//! (`intersect::api_intersectors::intersect_curve_face`).

use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::query::api_queries::{edge_bounding_box, face_bounding_box};
use crate::topology::{Brep, EdgeId, FaceId};
use crate::Result;

/// Whether some edge of `b` meets a face it does not bound at a point farther than `near` from
/// both its ends (not upstream): `near` twice the solve's own tolerance (it meets within 0.001),
/// or ten times the body's, whichever is larger. In a solid whose faces do not cross, an edge meets only the
/// faces it bounds, and a face it shares no edge with at most at its own ends (a vertex they
/// share); a meeting anywhere else is a face passing through the edge, so the faces cross (a disc
/// swept leaning along a path that comes back behind its start, its start cap's rim through the
/// returning tube, found by SCX's truth catalogue). Edge and face pairs whose boxes, widened by
/// `near`, do not overlap are not solved; a pair whose solve fails decides nothing.
///
/// # Errors
///
/// Those of the topology queries, the boxes and the edges' curves; a cancellation of a solve.
pub fn an_edge_pierces_a_face(k: &Kernel, b: &mut Brep) -> Result<bool> {
    let near = (10.0 * b.tolerance()).max(2e-3);
    let faces = crate::topology::brep::p1::faces(b, None)?;
    let mut boxes: Vec<(FaceId, Extent3d)> = Vec::new();
    for &f in &faces {
        boxes.push((f, face_bounding_box(k, b, f, false)?));
    }
    for e in crate::topology::brep::p1::edges(b, None)? {
        if edge_pierces(k, b, e, &boxes, near)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`an_edge_pierces_a_face`] for edge `e`, against the faces and their boxes.
fn edge_pierces(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    boxes: &[(FaceId, Extent3d)],
    near: f64,
) -> Result<bool> {
    let own = crate::topology::edge::faces(b, e, None)?;
    let edge_box = edge_bounding_box(k, b, e, false)?;
    let mut curve = None;
    for &(f, face_box) in boxes {
        if own.contains(&f) || edge_box.are_disjoint(&face_box, near) {
            continue;
        }
        // the edge's curve over its own interval, made once, at the first face it may meet
        if curve.is_none() {
            let Some(c) = crate::topology::edge::create_trimmed_nurbs_curve(k, b, e)? else {
                return Ok(false);
            };
            curve = Some(c);
        }
        let Some(c) = curve.as_ref() else {
            return Ok(false);
        };
        let interval = c.natural_interval();
        let ends = [
            c.evaluate_point(k, interval.min())?,
            c.evaluate_point(k, interval.max())?,
        ];
        let hits =
            match solidcore_kernel::intersect::api_intersectors::intersect_curve_face(k, c, b, f) {
                Ok(h) => h,
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => continue,
            };
        let away = |p: crate::math::Point3| ends.iter().all(|q| (p - *q).length() > near);
        if hits.points.iter().any(|&p| away(p))
            || hits.curves.iter().any(|o| {
                let i = o.natural_interval();
                [i.min(), i.max()]
                    .iter()
                    .filter_map(|&t| o.evaluate_point(k, t).ok())
                    .any(away)
            })
        {
            return Ok(true);
        }
    }
    Ok(false)
}
