//! solidcore's curves and fitting ([`Curves`]): each the solidcore-ops call this crate's callers
//! made before the interface existed, its refusal's words kept whole.

use solidcore_ops::{curve, curve_fit, fit_projection, pcurve, point_identity, rational_rim, spline};
use solidcore_record::brep::{Curve, Curve2};
use solidcore_record::curve_query::{Crossing, CubicPiece, CurvePoint, CurveRayPoint, FitSplineBounds, PlanarBsplineClosest, PlaneSection};
use solidcore_record::projection::PlanarSpline;
use solidcore_record::{Plane, Seg2, Vec2};
use solidcraft_kernel_api::curves::{RationalCurveRef, RimError, RimPiece};
use solidcraft_kernel_api::{CurveRefused, CurveSample, Curves};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> CurveRefused {
    CurveRefused(e.to_string())
}

fn rim_curve(source: RationalCurveRef<'_>) -> rational_rim::Curve<'_> {
    rational_rim::Curve { degree: source.degree, knots: source.knots, ctrl: source.controls }
}

fn rim_pieces<'a>(source: impl ExactSizeIterator<Item = RimPiece<'a>>) -> Result<Vec<([f64; 2], rational_rim::Curve<'a>)>, RimError> {
    // Limit the descriptor array before allocating. The kernel checks the knot and control data.
    const MAX_PIECES: usize = 512;
    if !(1..=MAX_PIECES).contains(&source.len()) {
        return Err(RimError::Invalid("rational rim requires a bounded complete piece sequence".into()));
    }
    Ok(source.take(MAX_PIECES + 1).map(|(range, curve)| (range, rim_curve(curve))).collect())
}

fn rim_error(error: rational_rim::SplineError) -> RimError {
    match error {
        rational_rim::SplineError::Invalid(message) => RimError::Invalid(message),
        rational_rim::SplineError::TooLarge(message) => RimError::TooLarge(message),
    }
}

impl Curves for Solidcore {
    fn rational_rim_gap(
        &self,
        first: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        second: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        reversed: [bool; 2],
        tolerance: f64,
        work: &mut usize,
    ) -> Result<Option<f64>, RimError> {
        rational_rim::rational_rim_gap(&rim_pieces(first)?, &rim_pieces(second)?, reversed, tolerance, work).map_err(rim_error)
    }

    fn rational_rim_to_native_gap(
        &self,
        fitted: &mut dyn ExactSizeIterator<Item = RimPiece<'_>>,
        native: RationalCurveRef<'_>,
        reversed: [bool; 2],
        tolerance: f64,
        work: &mut usize,
    ) -> Result<Option<f64>, RimError> {
        rational_rim::rational_rim_to_native_gap(&rim_pieces(fitted)?, &rim_curve(native), reversed, tolerance, work).map_err(rim_error)
    }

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
