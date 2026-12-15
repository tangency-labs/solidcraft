//! Simplification of a sampled polyline in model space.
use crate::Vec3;

/// Simplify through the shared polyline implementation, retaining kernel vector types.
#[must_use]
pub fn simplify(points: &[Vec3], tol: f64, min_step: f64) -> Vec<Vec3> {
    let points: Vec<_> = points.iter().map(|p| [p.x, p.y, p.z].into()).collect();
    cad_geom::polyline::simplify(&points, tol, min_step)
        .into_iter()
        .map(|p| Vec3::new(p.x, p.y, p.z))
        .collect()
}
#[cfg(test)]

mod tests {
    use super::*;
    use crate::geom::geom_utility::p1::segment_point_distance;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// A circle of `r` in `n` segments (closed: the last point is the first).
    fn circle(r: f64, n: usize) -> Vec<Vec3> {
        (0..=n)
            .map(|i| std::f64::consts::TAU * (i % n) as f64 / n as f64)
            .map(|a| {
                let (sin, cos) = crate::math::det::sin_cos(a);
                v(r * cos, r * sin, 0.0)
            })
            .collect()
    }

    #[test]
    fn a_fine_circle_keeps_only_the_points_its_tolerance_needs_and_no_point_moves_further() {
        let fine = circle(10.0, 720);
        let tol = 0.05;
        let coarse = simplify(&fine, tol, 0.0);
        assert_eq!(
            (coarse.first(), coarse.last()),
            (fine.first(), fine.last()),
            "the ends stay"
        );
        // A chord of sagitta 0.05 on r 10 spans 2·acos(1 − 0.005) ≈ 11.5°: about 32 segments.
        assert!(
            (20..=64).contains(&(coarse.len() - 1)),
            "{} segments",
            coarse.len() - 1
        );
        let worst = fine
            .iter()
            .map(|p| {
                coarse
                    .windows(2)
                    .map(|w| segment_point_distance(w[0], w[1], *p).0)
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        assert!(
            worst <= tol,
            "every dropped point lies within the tolerance: {worst}"
        );
    }

    #[test]
    fn straight_runs_and_short_edges_are_left_as_they_are_where_nothing_can_go() {
        let line: Vec<Vec3> = (0..10).map(|i| v(f64::from(i), 0.0, 0.0)).collect();
        assert_eq!(
            simplify(&line, 0.01, 0.0),
            vec![line[0], line[9]],
            "a straight run is its two ends"
        );
        let corner = vec![v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0)];
        assert_eq!(
            simplify(&corner, 0.1, 0.0),
            corner,
            "a corner larger than the tolerance stays"
        );
        assert_eq!(
            simplify(&corner[..2], 5.0, 0.0),
            corner[..2],
            "a single segment stays"
        );
        assert_eq!(
            simplify(&corner, 0.0, 0.0),
            corner,
            "no tolerance, no change"
        );
        assert_eq!(
            simplify(&corner, f64::NAN, 0.0),
            corner,
            "a tolerance that is not a number changes nothing"
        );
    }

    #[test]
    fn a_closed_loop_stays_a_loop_and_points_that_are_not_numbers_are_kept() {
        let tiny = simplify(&circle(1.0, 64), 10.0, 0.0);
        assert!(
            tiny.len() >= 3 && tiny.first() == tiny.last(),
            "a loop smaller than the tolerance keeps its far point: {tiny:?}"
        );
        let odd = vec![v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 0.0), v(2.0, 0.0, 0.0)];
        assert_eq!(
            simplify(&odd, 1.0, 0.0).len(),
            3,
            "a point at no known distance is kept"
        );
    }

    #[test]
    fn consecutive_coincident_points_are_merged_at_the_requested_distance() {
        let points = [v(0.0, 0.0, 0.0), v(1e-10, 0.0, 0.0), v(1.0, 0.0, 0.0)];
        assert_eq!(simplify(&points, 0.0, 1e-9), [points[0], points[2]]);
        assert_eq!(simplify(&points, 0.0, 0.0), points);
    }

    #[test]
    fn close_corners_that_define_a_step_stay_within_the_requested_tolerance() {
        let step = [
            v(0.0, 0.0, 0.0),
            v(10.0, 0.0, 0.0),
            v(10.0, 0.09, 0.0),
            v(20.0, 0.09, 0.0),
        ];
        assert_eq!(simplify(&step, 0.001, 0.1), step);
    }

    #[test]
    fn merging_keeps_both_endpoints_and_a_closed_loops_turn() {
        let ends = [v(0.0, 0.0, 0.0), v(0.01, 0.0, 0.0)];
        assert_eq!(simplify(&ends, 1.0, 0.1), ends);
        let short_end = [ends[0], v(10.0, 0.0, 0.0), v(10.0, 0.01, 0.0)];
        assert_eq!(simplify(&short_end, 0.001, 0.1), short_end);
        let points = [ends[0], ends[1], ends[0]];
        assert_eq!(simplify(&points, 1.0, 0.1), points);
    }

    #[test]
    fn merging_checks_points_already_omitted_in_the_original_span() {
        let points = [
            v(0.0, 0.7, 0.0),
            v(1.0, -0.4, 0.0),
            v(2.0, -0.4, 0.0),
            v(3.0, -0.2, 0.0),
            v(4.0, 0.9, 0.0),
        ];
        // Points 1 and 2 are both retained. Merging them would put point 2 only
        // 0.398 from the new segment, but the already omitted point 3 is 0.612 away.
        let expected = [points[0], points[1], points[2], points[4]];
        assert_eq!(simplify(&points, 0.4, 0.0), expected);
        assert_eq!(simplify(&points, 0.4, 1.05), expected);
    }
}
