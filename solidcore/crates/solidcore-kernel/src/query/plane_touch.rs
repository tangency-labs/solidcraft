//! Where a plane crosses a place at which a body touches itself ([`touch_on_plane`]): what Split
//! Body names when a cut through such a place is refused.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::query::api_queries::{edge_plane_crossings, PlaneCrossing};
use crate::query::face::p1::{calculate_bounding_box, point_on_face};
use crate::topology::brep::p1 as brep_p1;
use crate::topology::edge::faces as edge_faces;
use crate::topology::vertex::faces as vertex_faces;
use crate::topology::Brep;

const OP: &str = "query::plane_touch";

/// Where the plane through `origin` with normal `normal` crosses a place at which `b` touches
/// itself: a point of an edge, on the plane, that lies on a face the edge does not bound (nor,
/// at a vertex, a face round that vertex). The body has no thickness there, or no gap, and a cut
/// through it pinches its own face. The first such point, or `None`. Each edge's crossing is the
/// curve/plane solve ([`edge_plane_crossings`]) and each contact the point-on-face test, both
/// within the edge's and the body's tolerance. An edge that cannot be solved against the plane
/// is passed over.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an origin or normal that isn't finite, or a normal of no
/// direction; a cancel; the errors of the face boxes and the point-on-face tests.
pub fn touch_on_plane(
    k: &Kernel,
    b: &mut Brep,
    origin: Point3,
    normal: Vec3,
) -> Result<Option<Point3>> {
    // asked once here: each edge's solve would refuse such a plane, and be passed over
    if origin.is_undef() || normal.is_undef() {
        return Err(SolidError::invalid_input(
            OP,
            "the plane's point and normal must be finite",
        ));
    }
    if normal.make_unit_ortho_vectors(None).is_err() {
        return Err(SolidError::invalid_input(
            OP,
            "the plane's normal has no direction",
        ));
    }
    let body_tolerance = b.tolerance();
    // each face's box, made at the first crossing: a face whose box misses a point is not on it
    let mut boxes = Vec::new();
    for e in brep_p1::edges(b, None)? {
        let crossings = match edge_plane_crossings(k, b, e, origin, normal) {
            Ok(c) => c,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        if crossings.is_empty() {
            continue;
        }
        if boxes.is_empty() {
            for f in brep_p1::faces(b, None)? {
                let bx = calculate_bounding_box(k, &mut *b, f, false)?;
                boxes.push((f, bx));
            }
        }
        let tolerance = b.edge(e)?.tolerance.max(body_tolerance);
        let bounded = edge_faces(b, e, None)?;
        let ends = crossings.iter().flat_map(|c| match *c {
            PlaneCrossing::Point(at) => [Some(at), None],
            PlaneCrossing::Along { start, end } => [Some(start), Some(end)],
        });
        for at in ends.flatten() {
            let round = match at.vertex {
                Some(v) => vertex_faces(b, v)?,
                None => Vec::new(),
            };
            for (f, bx) in &boxes {
                if bounded.contains(f)
                    || round.contains(f)
                    || !bx.contains_point(at.point, tolerance)
                {
                    continue;
                }
                if point_on_face(k, b, *f, at.point, tolerance)?.is_some() {
                    return Ok(Some(at.point));
                }
            }
        }
    }
    Ok(None)
}
