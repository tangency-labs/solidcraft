//! solidcore's curves and fitting ([`Curves`]): each the solidcore-ops call this crate's callers
//! made before the interface existed, its refusal's words kept whole.

use solidcore_ops::{curve, curve_fit, fit_projection, pcurve, point_identity, spline};
use solidcore_record::brep::{Curve, Curve2};
use solidcore_record::curve_query::{Crossing, CubicPiece, CurvePoint, CurveRayPoint, FitSplineBounds, PlanarBsplineClosest, PlaneSection};
use solidcore_record::projection::PlanarSpline;
use solidcore_record::{Plane, Seg2, Vec2};
use solidcraft_kernel_api::{CurveRefused, CurveSample, Curves};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> CurveRefused {
    CurveRefused(e.to_string())
}

impl Curves for Solidcore {
    fn piece_plane_crossings(&self, pieces: &[(&Curve, [f64; 2])], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
        curve::piece_plane_crossings(pieces, plane).map_err(refused)
    }

    fn plane_section(&self, curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<PlaneSection, CurveRefused> {
        curve::plane_section(curve, interval, plane).map_err(refused)
    }

    fn closest_point(&self, curve: &Curve, p: [f64; 3], tolerance: f64) -> Result<Option<CurvePoint>, CurveRefused> {
        curve::closest_point(curve, p, tolerance).map_err(refused)
    }

    fn plane_crossings(&self, curve: &Curve, interval: [f64; 2], plane: &Plane) -> Result<Vec<Vec2>, CurveRefused> {
        curve::plane_crossings(curve, interval, plane).map_err(refused)
    }

    fn crossings(&self, a: &Curve, b: &Curve, along: Option<[f64; 3]>, tolerance: f64) -> Result<Vec<Crossing>, CurveRefused> {
        curve::crossings(a, b, along, tolerance).map_err(refused)
    }

    fn join_curves(&self, a: &Curve, b: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
        curve::join_curves(a, b, tolerance).map_err(refused)
    }

    fn cubic_pieces(&self, points: [[f64; 3]; 4]) -> Result<Vec<CubicPiece>, CurveRefused> {
        curve::cubic_pieces(points).map_err(refused)
    }

    fn arc_through(&self, points: [[f64; 3]; 3]) -> Result<Curve, CurveRefused> {
        curve::arc_through(points).map_err(refused)
    }

    fn closest_to_ray(&self, curve: &Curve, origin: [f64; 3], direction: [f64; 3], tolerance: f64) -> Result<Option<CurveRayPoint>, CurveRefused> {
        curve::closest_to_ray(curve, origin, direction, tolerance).map_err(refused)
    }

    fn curve_interval(&self, curve: &Curve, nurbs: Option<&Curve>, interval: [f64; 2]) -> Option<[f64; 2]> {
        solidcore_ops::label::curve_interval(curve, nurbs, interval)
    }

    fn arc_length(&self, curve: &Curve, interval: Option<[f64; 2]>) -> Result<f64, CurveRefused> {
        curve::arc_length(curve, interval).map_err(refused)
    }

    fn point_at_arc_length(&self, curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused> {
        curve::point_at_arc_length(curve, interval, from_end, distance)
            .map(|s| CurveSample { parameter: s.parameter, point: s.point, tangent: s.tangent, past_end: s.past_end })
            .map_err(refused)
    }

    fn fit_spline_bounds(&self, pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused> {
        curve_fit::fit_spline_bounds(pieces, near).map_err(refused)
    }

    fn curve_distance(&self, a: &Curve, b: &Curve) -> Result<f64, CurveRefused> {
        curve_fit::curve_distance(a, b).map_err(refused)
    }

    fn rebuild_within(
        &self,
        curve: &Curve,
        degree: usize,
        tolerance: f64,
        start: Option<[f64; 3]>,
        end: Option<[f64; 3]>,
    ) -> Result<(Curve, f64), CurveRefused> {
        curve_fit::rebuild_within(curve, degree, tolerance, start, end).map_err(refused)
    }

    fn fit_splines(&self, p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>, CurveRefused> {
        fit_projection::fit_splines(p, periodic, limit).map_err(refused)
    }

    fn check_control(&self, n: usize, degree: usize, knots: &[f64], weights: &[f64], limit: usize) -> Result<(), CurveRefused> {
        fit_projection::check_control(n, degree, knots, weights, limit).map_err(refused)
    }

    fn homogeneous_controls(&self, p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>, CurveRefused> {
        fit_projection::homogeneous_controls(p, weights).map_err(refused)
    }

    fn reversed_metadata(&self, knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
        fit_projection::reversed_metadata(knots, weights)
    }

    fn linear_image(&self, p: &[Vec2], degree: usize, knots: &[f64], weights: &[f64], roundoff: f64) -> Result<Option<[Vec2; 2]>, CurveRefused> {
        fit_projection::linear_image(p, degree, knots, weights, roundoff).map_err(refused)
    }

    fn check_periodic(&self, p: &[Vec2]) -> Result<(), CurveRefused> {
        fit_projection::check_periodic(p).map_err(refused)
    }

    fn fit_beziers(&self, p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>, CurveRefused> {
        fit_projection::fit_beziers(p, periodic).map_err(refused)
    }

    fn natural_spans(&self, p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>, CurveRefused> {
        fit_projection::natural_spans(p).map_err(refused)
    }

    fn bspline_closest(
        &self,
        ctrl: &[Vec2],
        degree: u8,
        periodic: bool,
        knots: Option<&[f64]>,
        weights: Option<&[f64]>,
        q: Vec2,
    ) -> Option<PlanarBsplineClosest> {
        fit_projection::bspline_closest(ctrl, degree, periodic, knots, weights, q)
    }

    fn seg_ctrl_aabb_dist2(&self, seg: &Seg2, q: Vec2) -> f64 {
        fit_projection::seg_ctrl_aabb_dist2(seg, q)
    }

    fn ordered_nearby_points(&self, old: &[Vec2], new: &[Vec2], within: f64, work: usize) -> Result<bool, CurveRefused> {
        point_identity::ordered_nearby_points(old, new, within, work).map_err(refused)
    }

    fn pcurve_eval(&self, c: &Curve2, t: f64) -> Option<[f64; 2]> {
        pcurve::eval(c, t)
    }

    fn curve_points(&self, curve: &Curve, ts: &[f64]) -> Option<Vec<Option<[f64; 3]>>> {
        let exact = solidcore_ops::eval_curve::ExactCurve::new(curve).ok()?;
        Some(ts.iter().map(|&t| exact.point(t)).collect())
    }

    fn seg_curve(&self, seg: &Seg2, plane: &Plane) -> Result<Option<Curve>, CurveRefused> {
        let Some(placed) = solidcore_ops::sweep::Curve::from_seg2(seg, plane) else { return Ok(None) };
        placed.to_record().map(|r| Some(r.curve)).map_err(refused)
    }

    type Spline = spline::Spline;

    fn spline_max_degree(&self) -> usize {
        spline::MAX_DEGREE
    }

    fn spline(&self, degree: usize, knots: &[f64], control: &[[f64; 2]]) -> Result<spline::Spline, CurveRefused> {
        spline::spline(degree, knots, control).map_err(refused)
    }

    fn spline_degree(&self, s: &spline::Spline) -> usize {
        spline::degree(s)
    }

    fn spline_knots(&self, s: &spline::Spline) -> Vec<f64> {
        spline::knots(s).to_vec()
    }

    fn spline_control(&self, s: &spline::Spline) -> Vec<[f64; 2]> {
        spline::control(s)
    }

    fn spline_point(&self, s: &spline::Spline, u: f64, from_left: bool) -> Result<[f64; 2], CurveRefused> {
        spline::point(s, u, from_left).map_err(refused)
    }

    fn spline_derivatives(&self, s: &spline::Spline, u: f64, order: usize, from_left: bool) -> Result<Vec<[f64; 2]>, CurveRefused> {
        spline::derivatives(s, u, order, from_left).map_err(refused)
    }

    fn knot_span(&self, degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<usize> {
        spline::knot_span(degree, knots, u, from_left)
    }

    fn basis_functions(&self, degree: usize, knots: &[f64], u: f64, from_left: bool) -> Option<(usize, Vec<f64>)> {
        spline::basis_functions(degree, knots, u, from_left)
    }

    fn spline_distance_bound(&self, a: &spline::Spline, b: &spline::Spline) -> Result<f64, CurveRefused> {
        spline::distance_bound(a, b).map_err(refused)
    }

    fn spline_bezier_pieces(&self, s: &spline::Spline) -> Result<Vec<spline::Spline>, CurveRefused> {
        spline::bezier_pieces(s).map_err(refused)
    }

    fn spline_clamped(&self, s: &spline::Spline, range: [f64; 2]) -> Result<spline::Spline, CurveRefused> {
        spline::clamped(s, range).map_err(refused)
    }

    fn spline_split(&self, s: &spline::Spline, u: f64) -> Result<(spline::Spline, spline::Spline), CurveRefused> {
        spline::split(s, u).map_err(refused)
    }

    fn spline_degree_reduced(&self, s: &spline::Spline) -> Option<spline::Spline> {
        spline::degree_reduced(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapter's placed sketch segment is solidcore-ops' sweep curve's record.
    #[test]
    fn the_adapters_seg_curve_is_solidcore_ops() {
        use solidcore_ops::sweep::Curve as Placed;
        let p = Vec2::new;
        let segs = [
            Seg2::Line { a: p(0.0, 0.0), b: p(3.0, 4.0) },
            Seg2::Arc { center: p(0.0, 0.0), radius: 2.0, start: 0.0, sweep: 1.0 },
            Seg2::Arc { center: p(0.0, 0.0), radius: 2.0, start: 0.0, sweep: 0.0 },
        ];
        for seg in &segs {
            let direct = Placed::from_seg2(seg, &Plane::XY).map(|c| c.to_record().map(|r| r.curve).map_err(|e| CurveRefused(e.to_string())));
            assert_eq!(Solidcore.seg_curve(seg, &Plane::XY), direct.transpose());
        }
    }

    /// The adapter's curve queries and fits are solidcore-ops' own, a refusal in its words.
    #[test]
    fn the_adapters_curves_are_solidcore_ops() {
        let s = Solidcore;
        let arc = s.arc_through([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]).unwrap();
        assert_eq!(arc, curve::arc_through([[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]).unwrap());
        let near = s.closest_point(&arc, [0.0, 2.0, 0.0], 1e-9).unwrap();
        assert_eq!(near, curve::closest_point(&arc, [0.0, 2.0, 0.0], 1e-9).unwrap());
        let len = s.arc_length(&arc, None).unwrap();
        assert_eq!(len, curve::arc_length(&arc, None).unwrap());
        let sample = s.point_at_arc_length(&arc, None, false, len * 0.5).unwrap();
        assert_eq!(sample.point, curve::point_at_arc_length(&arc, None, false, len * 0.5).unwrap().point);
        let cubic = [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 2.0, 0.0], [4.0, 0.0, 0.0]];
        assert_eq!(s.cubic_pieces(cubic).unwrap(), curve::cubic_pieces(cubic).unwrap());
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(2.0, 0.0), Vec2::new(3.0, 1.0)];
        assert_eq!(s.fit_beziers(&pts, false).unwrap(), fit_projection::fit_beziers(&pts, false).unwrap());
        assert_eq!(s.fit_splines(&pts, false, 100).unwrap(), fit_projection::fit_splines(&pts, false, 100).unwrap());
        // a refusal carries solidcore's words whole
        let words = curve::arc_through([[0.0; 3], [0.0; 3], [0.0; 3]]).unwrap_err().to_string();
        assert_eq!(s.arc_through([[0.0; 3], [0.0; 3], [0.0; 3]]), Err(CurveRefused(words)));
    }

    /// The adapter's planar splines are solidcore-ops' splines.
    #[test]
    fn the_adapters_splines_are_solidcore_ops() {
        let s = Solidcore;
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let control = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
        let a = s.spline(3, &knots, &control).unwrap();
        let d = spline::spline(3, &knots, &control).unwrap();
        assert_eq!(s.spline_derivatives(&a, 0.5, 1, true).unwrap(), spline::derivatives(&d, 0.5, 1, true).unwrap());
        assert_eq!(s.spline_max_degree(), spline::MAX_DEGREE);
        let uniform: Vec<f64> = (0..10).map(f64::from).collect();
        assert_eq!(s.basis_functions(3, &uniform, 4.0, true), spline::basis_functions(3, &uniform, 4.0, true));
        assert_eq!(s.spline(3, &knots, &[]).unwrap_err().0, spline::spline(3, &knots, &[]).unwrap_err().to_string());
    }
}
