//! solidcore's points and picks ([`Points`]): each the solidcore-ops call this crate's callers
//! made before the interface existed, its refusal's words kept whole.

use solidcore_ops::{measure, pick};
use solidcore_record::brep::Brep;
use solidcore_record::{Plane, Vec3};
use solidcraft_kernel_api::points::{Distance, EdgeEnd, PointSetSummary, Points, PointsRefused};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> PointsRefused {
    PointsRefused(e.to_string())
}

impl Points for Solidcore {
    fn point_distance(&self, a: [f64; 3], b: [f64; 3]) -> Result<Distance, PointsRefused> {
        measure::point_distance(a, b).map(|d| Distance { value: d.value, bound: d.bound }).map_err(refused)
    }

    fn best_fit_plane(&self, points: &[[f64; 3]], tolerance: f64) -> Result<Option<([f64; 3], [f64; 3])>, PointsRefused> {
        measure::best_fit_plane(points, tolerance).map_err(refused)
    }

    fn point_bounds_center(&self, points: impl IntoIterator<Item = [f64; 3]>) -> Option<[f64; 3]> {
        measure::point_bounds_center(points)
    }

    fn line_plane_point(&self, plane: &Plane, origin: Vec3, direction: Vec3) -> Option<Vec3> {
        measure::line_plane_point(plane, origin, direction)
    }

    fn simplify_polyline(&self, points: &[Vec3], tolerance: f64, min_step: f64) -> Vec<Vec3> {
        measure::simplify_polyline(points, tolerance, min_step)
    }

    fn points_meet(&self, a: [f64; 3], b: [f64; 3], tol: f64) -> Result<bool, PointsRefused> {
        measure::points_meet(a, b, tol).map_err(refused)
    }

    fn point_displacement(&self, from: [f64; 2], to: [f64; 2]) -> Result<[f64; 2], PointsRefused> {
        measure::point_displacement(from, to).map_err(refused)
    }

    fn centroid_and_mean_radius(&self, points: &[[f64; 2]]) -> Result<PointSetSummary, PointsRefused> {
        measure::centroid_and_mean_radius(points).map(|s| PointSetSummary { centroid: s.centroid, mean_distance: s.mean_distance }).map_err(refused)
    }

    fn polyline_2d_closest_point(&self, point: [f64; 2], points: &[[f64; 2]]) -> Result<Option<(f64, [f64; 2])>, PointsRefused> {
        measure::polyline_2d_closest_point(point, points).map_err(refused)
    }

    fn segment_band_contact(&self, trace: [[f64; 2]; 2], axis: [[f64; 2]; 2], radii: [f64; 2]) -> Option<[f64; 2]> {
        measure::segment_band_contact(trace, axis, radii)
    }

    fn polyline_2d_bounds(&self, points: &[[f64; 2]]) -> Result<Option<([f64; 2], [f64; 2])>, PointsRefused> {
        measure::polyline_2d_bounds(points).map_err(refused)
    }

    fn segment_2d_intersection(&self, a1: [f64; 2], a2: [f64; 2], b1: [f64; 2], b2: [f64; 2], tol: f64) -> Result<Option<[f64; 2]>, PointsRefused> {
        measure::segment_2d_intersection(a1, a2, b1, b2, tol).map_err(refused)
    }

    fn polyline_2d_crossings(&self, a: &[[f64; 2]], b: &[[f64; 2]], tol: f64) -> Result<Vec<[f64; 2]>, PointsRefused> {
        measure::polyline_2d_crossings(a, b, tol).map_err(refused)
    }

    fn tangent_contact_line_circle_2d(
        &self,
        a: [f64; 2],
        b: [f64; 2],
        center: [f64; 2],
        radius: f64,
        tol: f64,
    ) -> Result<Option<[f64; 2]>, PointsRefused> {
        measure::tangent_contact_line_circle_2d(a, b, center, radius, tol).map_err(refused)
    }

    fn tangent_contact_circle_circle_2d(&self, c1: [f64; 2], r1: f64, c2: [f64; 2], r2: f64, tol: f64) -> Result<Option<[f64; 2]>, PointsRefused> {
        measure::tangent_contact_circle_circle_2d(c1, r1, c2, r2, tol).map_err(refused)
    }

    fn stored_face(&self, record: &Brep, face: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
        pick::stored_face(record, face, point).map_err(refused)
    }

    fn stored_edge(&self, record: &Brep, edge: usize, point: [f64; 3]) -> Result<bool, PointsRefused> {
        pick::stored_edge(record, edge, point).map_err(refused)
    }

    fn edge_end(&self, record: &Brep, point: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<EdgeEnd, PointsRefused> {
        Ok(match pick::edge_end(record, point, direction, tolerance).map_err(refused)? {
            pick::EdgeEnd::NotEdge => EdgeEnd::NotEdge,
            pick::EdgeEnd::Face(face) => EdgeEnd::Face(face),
            pick::EdgeEnd::Both => EdgeEnd::Both,
        })
    }

    fn flush_contact_points(&self, target: &Brep, tool: &Brep) -> Option<Vec<[f64; 3]>> {
        let (target, _) = solidcore_ops::Body::from_record(target, true).ok()?;
        let (tool, _) = solidcore_ops::Body::from_record(tool, true).ok()?;
        solidcore_ops::flush_contact_points(&target, &tool).ok()
    }

    fn unit_direction(&self, direction: [f64; 3]) -> Option<[f64; 3]> {
        measure::unit_direction(direction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapter's points are solidcore-ops' own, a refusal in its words.
    #[test]
    fn the_adapters_points_are_solidcore_ops() {
        let s = Solidcore;
        let d = s.point_distance([0.0; 3], [3.0, 4.0, 0.0]).unwrap();
        let k = measure::point_distance([0.0; 3], [3.0, 4.0, 0.0]).unwrap();
        assert_eq!((d.value, d.bound), (k.value, k.bound));
        assert_eq!(
            s.points_meet([0.0; 3], [0.0, 0.0, 1e-12], 1e-9),
            measure::points_meet([0.0; 3], [0.0, 0.0, 1e-12], 1e-9).map_err(|e| PointsRefused(e.to_string()))
        );
        let pts = [[0.0, 0.0], [2.0, 0.0], [1.0, 3.0]];
        let c = s.centroid_and_mean_radius(&pts).unwrap();
        let k = measure::centroid_and_mean_radius(&pts).unwrap();
        assert_eq!((c.centroid, c.mean_distance), (k.centroid, k.mean_distance));
        assert_eq!(s.polyline_2d_closest_point([1.0, 1.0], &pts).unwrap(), measure::polyline_2d_closest_point([1.0, 1.0], &pts).unwrap());
        for v in [[3.0, 4.0, 0.0], [1e-300, 0.0, 0.0], [0.0; 3], [f64::NAN, 1.0, 0.0]] {
            assert_eq!(s.unit_direction(v), measure::unit_direction(v));
        }
        // a refusal carries solidcore's words whole
        let words = measure::point_distance([f64::NAN, 0.0, 0.0], [0.0; 3]).unwrap_err().to_string();
        assert_eq!(s.point_distance([f64::NAN, 0.0, 0.0], [0.0; 3]), Err(PointsRefused(words)));
    }
}
