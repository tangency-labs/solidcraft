//! The router's points and picks ([`solidcraft_kernel_api::Points`]), as
//! `solidcraft_kernel::points`: distances and centroids of points, a polyline's closest point,
//! stored picks checked against their face or edge, and flush contacts between bodies.

use solidcore_record::brep::Brep;
use solidcore_record::{Plane, Vec3};
use solidcraft_kernel_api::{OpKind, Points};

pub use solidcraft_kernel_api::points::{
    ClassifiedPoint, Distance, EdgeEnd, HoleSpacing, PitchCircle, PointNormalFace, PointSetSummary, PointsRefused, SpacingPattern, UnitNormal,
};

use super::{Which, which};
use crate::backend::Solidcore;
use crate::body::Body;

/// The spacing of round items, each its centre and its axis direction: holes along a row or round
/// a bolt circle, measured centre to centre in the plane square to the axis.
///
/// # Errors
/// The kernel's refusal, in its words: fewer than two items, axes that are not parallel, two
/// items on one centre.
pub fn hole_spacing(items: &[([f64; 3], [f64; 3])]) -> Result<HoleSpacing, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.hole_spacing(items),
    }
}

/// The distance from `a` to `b`, with its proved rounding bound.
pub fn point_distance(a: [f64; 3], b: [f64; 3]) -> Result<Distance, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.point_distance(a, b),
    }
}

/// The centre of the tight 3D box around the finite input points.
pub fn point_bounds_center(points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.point_bounds_center(points),
    }
}

/// The finite point where the line meets a plane.
pub fn line_plane_point(plane: &Plane, origin: Vec3, direction: Vec3) -> Option<Vec3> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.line_plane_point(plane, origin, direction),
    }
}

/// Approximate a polyline within the given tolerance and merge points closer than `min_step`.
pub fn simplify_polyline(points: &[Vec3], tolerance: f64, min_step: f64) -> Vec<Vec3> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.simplify_polyline(points, tolerance, min_step),
    }
}

/// Whether `a` and `b` meet: their rounded distance is not more than `tol`.
pub fn points_meet(a: [f64; 3], b: [f64; 3], tol: f64) -> Result<bool, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.points_meet(a, b, tol),
    }
}

/// The vector from `from` to `to`.
pub fn point_displacement(from: [f64; 2], to: [f64; 2]) -> Result<[f64; 2], PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.point_displacement(from, to),
    }
}

/// The centroid and mean radial distance of a non-empty planar point set.
pub fn centroid_and_mean_radius(points: &[[f64; 2]]) -> Result<PointSetSummary, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.centroid_and_mean_radius(points),
    }
}

/// The distance from `point` to the polyline through `points`, and its closest point; `None`
/// for a polyline of no points.
pub fn polyline_2d_closest_point(point: [f64; 2], points: &[[f64; 2]]) -> Result<Option<(f64, [f64; 2])>, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.polyline_2d_closest_point(point, points),
    }
}

/// A point of the trace within the axis's linearly varying radius.
pub fn segment_band_contact(trace: [[f64; 2]; 2], axis: [[f64; 2]; 2], radii: [f64; 2]) -> Option<[f64; 2]> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.segment_band_contact(trace, axis, radii),
    }
}

/// Whether `point` still lies on face `face` of `record`, on its surface and within its trims,
/// to a thousandth of the body's box diagonal.
pub fn stored_face(record: &Brep, face: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.stored_face(record, face, point),
    }
}

/// Whether `point` still lies on edge `edge` of `record`, its closest-point distance within a
/// thousandth of the body's box diagonal.
pub fn stored_edge(record: &Brep, edge: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.stored_edge(record, edge, point),
    }
}

/// What `point`, picked for the end of an extrusion along `direction`, stands for when it lies
/// within `tolerance` of an edge of `record`: the one face at the edge that can end the
/// extrusion, both of two flat faces at an angle (a ridge or a valley), or no edge pick.
///
/// # Errors
/// The kernel's refusal, in its words: a coordinate not finite, a direction of no length, a
/// tolerance not positive, a record it cannot read.
pub fn edge_end(record: &Brep, point: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<EdgeEnd, PointsRefused> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.edge_end(record, point, direction, tolerance),
    }
}

/// Centroids of `tool`'s planar faces that lie back to back on a planar face of `target`; `None`
/// where either record doesn't convert or the kernel fails.
pub fn flush_contact_points(target: &Body, tool: &Body) -> Option<Vec<[f64; 3]>> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.flush_contact_points(target.record(), tool.record()),
    }
}

/// `direction` made unit, however short it is: only a direction that is exactly zero or not finite
/// has none.
#[must_use]
pub fn unit_direction(direction: [f64; 3]) -> Option<[f64; 3]> {
    match which(OpKind::Points) {
        Which::Solidcore => Solidcore.unit_direction(direction),
    }
}

/// Whether two directions point the same way: their unit vectors have a dot product of at least
/// 1 - 1e-8 (about 0.008 degrees, the tolerance a drill axis is called parallel to a wall by).
/// A zero or non-finite direction has no way, so it is never the same as another.
#[must_use]
pub fn same_direction(a: [f64; 3], b: [f64; 3]) -> bool {
    match (unit_direction(a), unit_direction(b)) {
        (Some(a), Some(b)) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2] >= 1.0 - 1e-8,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_ops::measure;

    /// Two directions are the same when they point one way, whatever their length: [0, 0, 5] and
    /// [0, 0, 1] are, [0, 0, 1] and [0.3, 0, 1] (16.7 degrees apart) or [0, 0, -1] are not.
    #[test]
    fn same_direction_ignores_length_and_nothing_else() {
        assert!(same_direction([0.0, 0.0, 5.0], [0.0, 0.0, 1.0]));
        assert!(!same_direction([0.0, 0.0, 1.0], [0.3, 0.0, 1.0]));
        assert!(!same_direction([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]));
        assert!(!same_direction([0.0; 3], [0.0; 3]));
    }

    #[test]
    fn routed_points_are_solidcores() {
        let d = point_distance([0.0; 3], [3.0, 4.0, 0.0]).unwrap();
        let k = measure::point_distance([0.0; 3], [3.0, 4.0, 0.0]).unwrap();
        assert_eq!((d.value, d.bound), (k.value, k.bound));
        assert_eq!(
            points_meet([0.0; 3], [0.0, 0.0, 1e-12], 1e-9),
            measure::points_meet([0.0; 3], [0.0, 0.0, 1e-12], 1e-9).map_err(|e| PointsRefused(e.to_string()))
        );
        let pts = [[0.0, 0.0], [2.0, 0.0], [1.0, 3.0]];
        let s = centroid_and_mean_radius(&pts).unwrap();
        let k = measure::centroid_and_mean_radius(&pts).unwrap();
        assert_eq!((s.centroid, s.mean_distance), (k.centroid, k.mean_distance));
        assert_eq!(polyline_2d_closest_point([1.0, 1.0], &pts).unwrap(), measure::polyline_2d_closest_point([1.0, 1.0], &pts).unwrap());
        for v in [[3.0, 4.0, 0.0], [1e-300, 0.0, 0.0], [0.0; 3], [f64::NAN, 1.0, 0.0]] {
            assert_eq!(unit_direction(v), measure::unit_direction(v));
        }
        let z = [0.0, 0.0, 1.0];
        let row = [([0.0; 3], z), ([10.0, 0.0, 0.0], z), ([30.0, 0.0, 4.0], z)];
        let (s, k) = (hole_spacing(&row).unwrap(), solidcraft_features_holes::ops::hole_spacing::spacing(&crate::backend::Solidcore, &row).unwrap());
        assert_eq!((s.pattern, &s.order, &s.gaps, s.span, s.even, s.pitch), (SpacingPattern::Line, &k.order, &k.gaps, k.span, k.even, k.pitch));
        assert_eq!((s.gaps.as_slice(), s.span), ([10.0, 20.0].as_slice(), 30.0));
        let words = solidcraft_features_holes::ops::hole_spacing::spacing(&crate::backend::Solidcore, &row[..1]).unwrap_err().to_string();
        assert_eq!(hole_spacing(&row[..1]), Err(PointsRefused(words)));
        // a refusal carries solidcore's words whole
        let words = measure::point_distance([f64::NAN, 0.0, 0.0], [0.0; 3]).unwrap_err().to_string();
        assert_eq!(point_distance([f64::NAN, 0.0, 0.0], [0.0; 3]), Err(PointsRefused(words)));
    }
}
