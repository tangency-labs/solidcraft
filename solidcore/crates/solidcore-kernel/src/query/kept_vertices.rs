//! The vertices of an operand that a boolean's result still has.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#38504).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`kept_vertices`] | none |

use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::self_intersection::face_boxes;
use crate::topology::Brep;

/// A vertex: its point, and the tolerance it holds to.
pub type VertexAt = ([f64; 3], f64);

/// Those of `points`, the vertices of an operand of a boolean, that its result, with the vertices
/// `result`, still has: a vertex of the result lies within the operand's vertex's tolerance of
/// it in each coordinate. With `near`, only those in the box of that body, all of them where
/// a face of it has no box.
///
/// Each comes with the sum of the two vertices' tolerances. The result's vertex lies on or in the
/// other operand to its own tolerance, so one farther from it than that sum is a vertex the
/// boolean should not have kept. A cut whose edge passes a corner by 1.3e-4 mm may be drawn
/// through that corner, with a vertex whose tolerance says so.
///
/// # Errors
///
/// [`crate::SolidError::Cancelled`] or [`crate::SolidError::OutOfFuel`] when stopped.
pub fn kept_vertices(
    k: &Kernel,
    points: &[VertexAt],
    result: &[VertexAt],
    near: Option<&Brep>,
) -> Result<Vec<VertexAt>> {
    let mut has: Vec<&VertexAt> = result.iter().collect();
    has.sort_by(|p, q| p.0[0].total_cmp(&q.0[0]));
    let mut kept: Vec<VertexAt> = points
        .iter()
        .filter_map(|&([x, y, z], tol)| {
            let from = has.partition_point(|q| q.0[0] < x - tol);
            has.iter()
                .skip(from)
                .take_while(|q| q.0[0] <= x + tol)
                .filter(|q| (q.0[1] - y).abs() <= tol && (q.0[2] - z).abs() <= tol)
                .map(|q| tol + q.1)
                .reduce(f64::max)
                .map(|both| ([x, y, z], both))
        })
        .collect();
    let Some(near) = near.filter(|_| !kept.is_empty()) else {
        return Ok(kept);
    };
    let boxes = face_boxes(k, near, None, usize::MAX)?;
    // the box of the whole body: a vertex deep inside it lies in the box of none of its faces
    let whole = boxes.iter().copied().reduce(|a, b| a.union(&b));
    if let Some(whole) = whole.filter(|_| boxes.len() == near.face_list().len()) {
        kept.retain(|&([x, y, z], tol)| whole.contains_point(Point3::new(x, y, z), tol));
    }
    Ok(kept)
}
