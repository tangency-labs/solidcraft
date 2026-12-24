//! The vertices of an operand that a boolean's result still has.
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#38504).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`kept_vertices`] | none |

use crate::error::Result;
use crate::geom::extent3d::Extent3d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::query::self_intersection::face_boxes;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::Brep;

/// A vertex: its point, and the tolerance it holds to.
pub type VertexAt = ([f64; 3], f64);

/// Those of `points`, the vertices of an operand of a boolean, that its result, with the vertices
/// `result`, still has: a vertex of the result lies within the operand's vertex's tolerance of
/// it. With `near`, only those in the box of that body, all of them where
/// a face of it has no box.
///
/// Each comes with the sum of the two vertices' tolerances. The result's vertex lies on or in the
/// other operand to its own tolerance, so one farther from it than that sum is a vertex the
/// boolean should not have kept.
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
    let at = |[x, y, z]: [f64; 3]| Point3::new(x, y, z);
    let has = SpatialIndex::new(
        result
            .iter()
            .map(|&(p, _)| Some(Extent3d::from_point(at(p)))),
    );
    let mut kept: Vec<VertexAt> = Vec::new();
    for &(p, tol) in points {
        k.check_cancelled("query::kept_vertices::kept_vertices")?;
        let both = has
            .near_point(at(p), tol)
            .into_iter()
            .filter_map(|i| result.get(i))
            .filter(|&&(q, _)| at(q).distance(at(p)) <= tol)
            .map(|q| tol + q.1)
            .reduce(f64::max);
        kept.extend(both.map(|both| (p, both)));
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A result's vertex 0.7 of the tolerance off along all three axes is 1.21 tolerances away:
    /// another vertex. One off by 0.57 along each (0.99 tolerances) is the operand's own, with
    /// the sum of the two tolerances, the largest where several are.
    #[test]
    fn a_vertex_is_kept_within_its_tolerance_whichever_way_it_moved() {
        let k = &Kernel::default();
        let tol = 1e-5;
        let point = ([1.0, 2.0, 3.0], tol);
        let off = |s: f64, own: f64| ([1.0 + s * tol, 2.0 - s * tol, 3.0 + s * tol], own);
        let kept = |result: &[VertexAt]| kept_vertices(k, &[point], result, None).unwrap();
        assert_eq!(kept(&[off(0.7, 1e-6)]), []);
        assert_eq!(kept(&[]), []);
        assert_eq!(kept(&[off(0.57, 1e-6)]), [(point.0, tol + 1e-6)]);
        assert_eq!(
            kept(&[off(0.7, 1.0), off(0.0, 1e-6), off(0.57, 2e-6)]),
            [(point.0, tol + 2e-6)]
        );
    }
}
