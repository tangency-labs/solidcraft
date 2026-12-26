//! Not upstream: where a straight line on a face, carried on past its end, crosses a gap of the
//! face: a hole, or the space between two legs of a U. A cut that is meant for the leg it starts on
//! can stop there.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`gaps_ahead`] | none |
//!
//! The line is seen along a direction, as the sheet a face is cut with is swept along one. The
//! face's edges cross the plane of the two at the ends of its parts and of the gaps between them;
//! the middle of each stretch between two crossings is asked for on the face, along that direction.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::intersect::api_intersectors::curve_plane_parameters;
use crate::kernel::Kernel;
use crate::query::api_queries::get_edges;
use crate::query::face_surface::face_line_hits;
use crate::topology::{edge, vertex, Brep, FaceId};
use crate::{Point3, Result, Vec3};

const OP: &str = "query::face_gaps";

/// How far from `from` along `along` the middle of each gap of `face` is, measured square to `dir`
/// and nearest first: the stretches off the face with the face (or `from`) on this side of them and
/// the face on the other. Not what lies past the last of the face. Empty where `along` runs along
/// `dir`. Missing UV trims may be created on `brep`, as a face classification does.
///
/// # Errors
/// A dangling id; an edge the kernel can't cross with a plane; those of the face's line
/// intersection; a cancellation.
pub fn gaps_ahead(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    from: Point3,
    along: Vec3,
    dir: Vec3,
) -> Result<Vec<f64>> {
    let dir = dir.unitize()?;
    let (Ok(normal), Ok(along)) = (along.cross(dir).unitize(), along.unitize()) else {
        return Ok(Vec::new());
    };
    // Square to `dir` in the plane of the two, on the side `along` goes.
    let across = (along - dir * along.dot(dir)).unitize()?;
    let mut crossings = vec![0.0];
    let mut tolerance: f64 = 0.0;
    for e in get_edges(brep)? {
        k.check_cancelled(OP)?;
        if !edge::faces(brep, e, None)?.contains(&face) {
            continue;
        }
        let Some(curve) = edge::curve(brep, e)? else {
            continue;
        };
        let interval = edge::interval(brep, e)?;
        let own = edge::tolerance(brep, e)?;
        tolerance = tolerance.max(own);
        for t in curve_plane_parameters(k, curve, &interval, from, normal)? {
            crossings.push((curve.evaluate_point(k, t)? - from).dot(across));
        }
        // A side that lies in the plane or ends at it is met at its ends.
        let (start, end) = edge::start_end_vertices(brep, e)?;
        for v in start.into_iter().chain(end) {
            let to = vertex::point(brep, v)? - from;
            if to.dot(normal).abs() <= own {
                crossings.push(to.dot(across));
            }
        }
    }
    crossings.retain(|s| *s >= 0.0);
    crossings.sort_by(f64::total_cmp);
    let mut gaps = Vec::new();
    for (near, far) in crossings.iter().zip(crossings.iter().skip(1)) {
        k.check_cancelled(OP)?;
        // Two edges that meet in the plane cross it at one place, not on both sides of a gap.
        if far - near <= 2.0 * tolerance {
            continue;
        }
        let middle = 0.5 * (near + far);
        if face_line_hits(k, brep, face, from + across * middle, dir)?.is_empty() {
            gaps.push(middle);
        }
    }
    Ok(gaps)
}
