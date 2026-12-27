//! solidcore's curves and fitting ([`Curves`]): each the solidcore-ops call this crate's callers
//! made before the interface existed, its refusal's words kept whole.

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::{curve, curve_fit, curve_knots, fit_projection, pcurve, point_identity, rational_rim, spline, sweep};
use solidcore_record::brep::{Curve, Curve2};
use solidcore_record::curve_query::{
    Crossing, CubicPiece, CurvePoint, CurveRayPoint, EllipseClosest, EllipseTarget, FitSplineBounds, PlanarBsplineClosest, PlaneSection,
};
use solidcore_record::projection::PlanarSpline;
use solidcore_record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::curves::{
    BezierChain, EllipseArc, FitSplineSpanHits, FitSplineSpanProgress, FitSplineSpanQuery, RationalCurveRef, RimError, RimPiece,
};
use solidcraft_kernel_api::{CurveAt, CurveOrder, CurveRefused, CurveSample, Curves};

use super::Solidcore;

/// solidcore's refusal, in its words.
fn refused(e: solidcore_ops::Error) -> CurveRefused {
    CurveRefused(e.to_string())
}

struct SpanHits(fit_projection::SpanHitSearch);

impl FitSplineSpanHits for SpanHits {
    fn advance(&mut self) -> FitSplineSpanProgress {
        match self.0.advance(1) {
            fit_projection::SpanHitProgress::Pending => FitSplineSpanProgress::Pending,
            fit_projection::SpanHitProgress::Complete(roots) => FitSplineSpanProgress::Complete(roots),
            fit_projection::SpanHitProgress::Unresolved(roots) => FitSplineSpanProgress::Unresolved(roots),
        }
    }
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

    fn ellipse_closest(
        &self,
        ellipse: &Curve,
        range: [f64; 2],
        target: &EllipseTarget,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<EllipseClosest, CurveRefused> {
        curve::ellipse_closest(ellipse, range, target, cancelled).map_err(refused)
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

    fn ellipse_length_in_plane(&self, center: [f64; 3], major_end: [f64; 3], normal: [f64; 3], minor_radius: f64) -> Result<f64, CurveRefused> {
        curve::ellipse_length_in_plane(center, major_end, normal, minor_radius).map_err(refused)
    }

    fn point_at_arc_length(&self, curve: &Curve, interval: Option<[f64; 2]>, from_end: bool, distance: f64) -> Result<CurveSample, CurveRefused> {
        curve::point_at_arc_length(curve, interval, from_end, distance)
            .map(|s| CurveSample { parameter: s.parameter, point: s.point, tangent: s.tangent, past_end: s.past_end })
            .map_err(refused)
    }

    fn length_and_midpoint(&self, curve: &Curve, interval: Option<[f64; 2]>) -> Option<(f64, [f64; 3])> {
        curve::length_and_midpoint(curve, interval)
    }

    fn curve_at(&self, curve: &Curve, t: f64, order: CurveOrder) -> Result<Option<CurveAt>, CurveRefused> {
        let eval = ExactCurve::read(curve).map_err(|e| CurveRefused(e.to_string()))?;
        let jet = |below| eval.jet_from(t, below).map(|j| CurveAt::Jet { point: j.point, tangent: j.tangent, curvature: j.curvature });
        Ok(match order {
            CurveOrder::Point => eval.point(t).map(CurveAt::Point),
            CurveOrder::Velocity => eval.derivs(t).map(|(point, first)| CurveAt::Velocity { point, first }),
            CurveOrder::Jet => jet(false),
            CurveOrder::JetBelow => jet(true),
        })
    }

    fn curve_derivatives(&self, curve: &Curve, t: f64, order: usize, below: bool) -> Result<Option<Vec<Vec3>>, CurveRefused> {
        let eval = ExactCurve::read(curve).map_err(|e| CurveRefused(e.to_string()))?;
        Ok(eval.derivatives(t, order, below))
    }

    fn fit_spline_bounds(&self, pieces: &[[[f64; 3]; 4]], near: &[(usize, [f64; 3])]) -> Result<FitSplineBounds, CurveRefused> {
        curve_fit::fit_spline_bounds(pieces, near).map_err(refused)
    }

    fn curve_distance(&self, a: &Curve, b: &Curve) -> Result<f64, CurveRefused> {
        curve_fit::curve_distance(a, b).map_err(refused)
    }

    fn conic_ellipse_arc(&self, a: Vec2, apex: Vec2, b: Vec2, w: f64) -> Option<EllipseArc> {
        let arc = solidcore_ops::prism::conic_ellipse(a, apex, b, w)?;
        Some(EllipseArc { center: arc.center, major: arc.major, ratio: arc.ratio, start: arc.start, end: arc.end })
    }

    fn join_bezier_pieces(&self, pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Result<Curve, CurveRefused> {
        let degree = pieces.first().map_or(0, |p| p.len().saturating_sub(1));
        let knots: Vec<f64> = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
        let run: Vec<sweep::Curve> = pieces
            .iter()
            .map(|p| sweep::Curve::Nurbs { degree, points: p.iter().map(|q| [q[0], q[1], 0.0, 1.0]).collect(), knots: knots.clone() })
            .collect();
        let joined = if let [one] = &run[..] { one.clone() } else { sweep::join_profile_pieces(&run).map_err(refused)? };
        let sweep::Curve::Nurbs { knots, points, .. } = joined else {
            return Err(CurveRefused("the pieces did not join into one spline".into()));
        };
        let curve = Curve::Spline { knots, points: points.iter().map(|p| [p[0], p[1], p[2]]).collect() };
        // The joints it does not need taken out as `without_smooth_joints` takes them: each
        // removal certified on the stretch it can move, each span's moves summed
        // (`curve_knots::without_smooth_joints`).
        curve_knots::without_smooth_joints(&curve, tolerance).map(|(out, _)| out).map_err(refused)
    }

    fn join_bezier_chains(&self, pieces: &[Vec<[f64; 2]>], tolerance: f64) -> Vec<BezierChain> {
        curve_knots::bezier_chains(pieces, tolerance)
            .into_iter()
            .map(|chain| {
                let run: Vec<Vec<[f64; 2]>> = chain
                    .iter()
                    .filter_map(|(i, backwards)| pieces.get(*i).map(|p| if *backwards { p.iter().rev().copied().collect() } else { p.clone() }))
                    .collect();
                BezierChain { curve: self.join_bezier_pieces(&run, tolerance), pieces: chain }
            })
            .collect()
    }

    fn without_smooth_joints(&self, curve: &Curve, tolerance: f64) -> Result<Curve, CurveRefused> {
        let (knots, count) = match curve {
            Curve::Spline { knots, points } => (knots, points.len()),
            Curve::RationalSpline { knots, homogeneous } => (knots, homogeneous.len()),
            _ => return Err(CurveRefused("only a clamped spline or rational spline has joints to take out".into())),
        };
        let degree = knots.len().checked_sub(count + 1).ok_or_else(|| CurveRefused("the spline's knots do not fit its points".into()))?;
        let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
            return Err(CurveRefused("the spline has no knots".into()));
        };
        // Knot removal takes a clamped spline only: an unclamped one would come back as it was,
        // every removal refused, which is not saying so.
        let clamped = |end: &[f64], at: f64| end.len() == degree + 1 && end.iter().all(|k| *k == at);
        if degree == 0
            || !(lo < hi)
            || !clamped(knots.get(..=degree).unwrap_or_default(), lo)
            || !clamped(knots.get(knots.len().saturating_sub(degree + 1)..).unwrap_or_default(), hi)
        {
            return Err(CurveRefused("only a clamped spline has joints to take out".into()));
        }
        // Each removal certified on the stretch it can move, each span's moves summed
        // (`curve_knots::without_smooth_joints`).
        curve_knots::without_smooth_joints(curve, tolerance).map(|(out, _)| out).map_err(refused)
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

    fn fit_point_spline_beziers_with_parameters(
        &self,
        points: &[Vec2],
        handle_tips: &[Vec<Vec2>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
    ) -> Result<(Vec<Vec<Vec2>>, Vec<Vec<Vec2>>), CurveRefused> {
        fit_projection::fit_point_spline_beziers_with_parameters(points, handle_tips, degree, continuity, parameters).map_err(refused)
    }

    fn fit_point_spline_min_l1_handles(
        &self,
        points: &[Vec2],
        old_handle_tips: &[Vec<Vec2>],
        seeded_handle_tips: &[Vec<Vec2>],
        locked_higher_handles: &[Vec<bool>],
        degree: usize,
        continuity: usize,
        parameters: &[f64],
    ) -> Result<Vec<Vec<Vec2>>, CurveRefused> {
        fit_projection::fit_point_spline_min_l1_handles(
            points,
            old_handle_tips,
            seeded_handle_tips,
            locked_higher_handles,
            degree,
            continuity,
            parameters,
        )
        .map_err(refused)
    }

    fn fit_point_spline_endpoint_derivatives(&self, point: Vec2, handle_tips: &[Vec2], at_final_point: bool) -> Result<Vec<Vec2>, CurveRefused> {
        fit_projection::fit_point_spline_endpoint_derivatives(point, handle_tips, at_final_point).map_err(refused)
    }

    fn fit_spline_span_hits(&self, query: FitSplineSpanQuery<'_>) -> Result<Option<Box<dyn FitSplineSpanHits>>, CurveRefused> {
        fit_projection::fit_spline_span_hits(
            query.points,
            query.tips,
            query.degree,
            query.continuity,
            query.parameters,
            query.span,
            query.bounds,
            query.target,
        )
        .map(|search| search.map(|search| Box::new(SpanHits(search)) as Box<dyn FitSplineSpanHits>))
        .map_err(refused)
    }

    fn default_fit_point_spline_handle_tips(&self, points: &[Vec2], degree: usize) -> Result<Vec<Vec<Vec2>>, CurveRefused> {
        fit_projection::default_fit_point_spline_handle_tips(points, degree).map_err(refused)
    }

    fn elevate_bezier_control_points(&self, controls: &[Vec2], target_degree: usize) -> Result<Vec<Vec2>, CurveRefused> {
        fit_projection::elevate_bezier_control_points(controls, target_degree).map_err(refused)
    }

    fn bezier_endpoint_derivatives(&self, controls: &[Vec2], order_count: usize, at_end: bool) -> Result<Vec<Vec2>, CurveRefused> {
        fit_projection::bezier_endpoint_derivatives(controls, order_count, at_end).map_err(refused)
    }

    fn bezier_derivatives_at(&self, controls: &[Vec2], order_count: usize, parameter: f64) -> Result<Vec<Vec2>, CurveRefused> {
        fit_projection::bezier_derivatives_at(controls, order_count, parameter).map_err(refused)
    }

    fn set_bezier_endpoint_derivatives(&self, controls: &mut [Vec2], derivatives: &[Vec2], at_end: bool) -> Result<(), CurveRefused> {
        fit_projection::set_bezier_endpoint_derivatives(controls, derivatives, at_end).map_err(refused)
    }

    fn fit_point_derivative_tip(&self, point: Vec2, derivative: Vec2, order: usize, at_final: bool) -> Result<Vec2, CurveRefused> {
        fit_projection::fit_point_derivative_tip(point, derivative, order, at_final).map_err(refused)
    }

    fn spans_share_fit_point_handles(&self, left: &[Vec2], right: &[Vec2], degree: usize) -> Result<bool, CurveRefused> {
        fit_projection::spans_share_fit_point_handles(left, right, degree).map_err(refused)
    }

    fn fit_point_spline_stays_on_chord_line(&self, points: &[Vec2], tips: &[Vec<Vec2>], degree: usize, continuity: usize, span: usize) -> bool {
        fit_projection::fit_point_spline_stays_on_chord_line(points, tips, degree, continuity, span)
    }

    fn bezier_is_forward_on_chord(&self, controls: &[Vec2]) -> bool {
        fit_projection::bezier_is_forward_on_chord(controls)
    }

    fn fit_point_spline_cursor_refinement_step(
        &self,
        point: Vec2,
        nearby_point: Vec2,
        tangent: Vec2,
        interval: f64,
        nearby_interval: f64,
        parameter: f64,
        target: Vec2,
        bounds: [f64; 2],
    ) -> Option<(f64, f64)> {
        fit_projection::fit_point_spline_cursor_refinement_step(point, nearby_point, tangent, interval, nearby_interval, parameter, target, bounds)
    }

    fn point_distance(&self, a: Vec2, b: Vec2) -> Option<f64> {
        fit_projection::point_distance(a, b)
    }

    fn vectors_have_negative_dot(&self, a: Vec2, b: Vec2) -> Option<bool> {
        fit_projection::vectors_have_negative_dot(a, b)
    }

    fn rotate_point_between(&self, center: Vec2, from: Vec2, to: Vec2, vector: Vec2) -> Option<Vec2> {
        fit_projection::rotate_point_between(center, from, to, vector)
    }

    fn fit_point_drag_apply(&self, pointer: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
        fit_projection::fit_point_drag_apply(pointer, offset, scale)
    }

    fn fit_point_drag_pointer(&self, point: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
        fit_projection::fit_point_drag_pointer(point, offset, scale)
    }

    fn fit_point_drag_offset(&self, point: Vec2, pointer: Vec2, scale: Vec2) -> Option<Vec2> {
        fit_projection::fit_point_drag_offset(point, pointer, scale)
    }

    fn fit_point_drag_delta(&self, handle: Vec2, pointer_start: Vec2, pointer_now: Vec2, scale: Vec2) -> Option<Vec2> {
        fit_projection::fit_point_drag_delta(handle, pointer_start, pointer_now, scale)
    }

    fn osculating_circle_from_derivatives(&self, point: Vec2, tangent: Vec2, acceleration: Vec2) -> Option<(Vec2, f64)> {
        fit_projection::osculating_circle_from_derivatives(point, tangent, acceleration)
    }

    fn curvature_from_derivatives(&self, tangent: Vec2, acceleration: Vec2) -> Option<Vec2> {
        fit_projection::curvature_from_derivatives(tangent, acceleration)
    }

    fn osculating_circle_acceleration(&self, fit: Vec2, pointer: Vec2, tangent: Vec2, current_acceleration: Vec2) -> Option<Vec2> {
        fit_projection::osculating_circle_acceleration(fit, pointer, tangent, current_acceleration)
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
        Some(ts.iter().map(|&t| exact.point(t).map(|p| [p.x, p.y, p.z])).collect())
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
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    /// One cubic, (t, t³) on 0..2, held as two Bézier spans joined at t = 1: joined, every copy
    /// of that knot comes out, since the curve is one polynomial there, and what is left is that
    /// cubic's own Bézier on 0..2, (0, 0) (2/3, 0) (4/3, 0) (2, 8).
    #[test]
    fn join_bezier_pieces_takes_out_a_joint_inside_one_polynomial() {
        let third = 1.0 / 3.0;
        let pieces = vec![
            vec![[0.0, 0.0], [third, 0.0], [2.0 * third, 0.0], [1.0, 1.0]],
            vec![[1.0, 1.0], [4.0 * third, 2.0], [5.0 * third, 4.0], [2.0, 8.0]],
        ];
        let Curve::Spline { knots, points } = Solidcore.join_bezier_pieces(&pieces, 1e-9).unwrap() else { panic!("a spline") };
        assert_eq!(knots.len(), 8, "{knots:?}");
        let want = [[0.0, 0.0], [2.0 * third, 0.0], [4.0 * third, 0.0], [2.0, 8.0]];
        assert_eq!(points.len(), 4);
        for (p, w) in points.iter().zip(want) {
            assert!((p[0] - w[0]).abs() < 1e-12 && (p[1] - w[1]).abs() < 1e-12, "{p:?} is not {w:?}");
        }
    }

    /// A cubic held as two Bézier spans of (t, t³), t on 0..2, joined at t = 1 (its knot held three times).
    fn two_spans() -> (Vec<f64>, Vec<[f64; 3]>) {
        let third = 1.0 / 3.0;
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
        let points = vec![
            [0.0, 0.0, 0.0],
            [third, 0.0, 0.0],
            [2.0 * third, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [4.0 * third, 2.0, 0.0],
            [5.0 * third, 4.0, 0.0],
            [2.0, 8.0, 0.0],
        ];
        (knots, points)
    }

    /// A clamped spline loses the joint it does not need, and so does a clamped rational spline
    /// (its bound the kernel's rational one); an unclamped one, or one whose knots do not fit its
    /// points, is refused with a reason, never handed back as it was.
    #[test]
    fn without_smooth_joints_takes_a_clamped_spline_and_refuses_the_rest() {
        let (knots, points) = two_spans();
        let Curve::Spline { points: fewer, .. } =
            Solidcore.without_smooth_joints(&Curve::Spline { knots: knots.clone(), points: points.clone() }, 1e-9).unwrap()
        else {
            panic!("a spline")
        };
        assert_eq!(fewer.len(), 4, "every copy of the joint comes out of one polynomial: {fewer:?}");
        // The same cubic as a rational spline, every weight 3 (each homogeneous point the point
        // times 3): the same curve, and its joint comes out under the rational bound.
        let homogeneous = points.iter().map(|p| [3.0 * p[0], 3.0 * p[1], 3.0 * p[2], 3.0]).collect();
        let Curve::RationalSpline { homogeneous: fewer, .. } =
            Solidcore.without_smooth_joints(&Curve::RationalSpline { knots: knots.clone(), homogeneous }, 1e-9).unwrap()
        else {
            panic!("a rational spline")
        };
        assert_eq!(fewer.len(), 4, "every copy of the rational curve's joint comes out: {fewer:?}");
        let mut unclamped = knots.clone();
        unclamped[0] = -1.0;
        unclamped[10] = 3.0;
        let short = knots[..6].to_vec();
        for (what, curve) in [
            ("unclamped", Curve::Spline { knots: unclamped, points: points.clone() }),
            ("knots that do not fit", Curve::Spline { knots: short, points: points.clone() }),
        ] {
            assert!(Solidcore.without_smooth_joints(&curve, 1e-9).is_err(), "{what}");
        }
    }

    /// The same cubic's two spans given on different parameter widths (the second span, t from 1
    /// to 3 of (t, t³) scaled, is the curve on a span twice as long): the join finds the widths
    /// from the speed at the joint, and the joint still comes out.
    #[test]
    fn join_bezier_pieces_finds_the_widths_that_keep_the_speed() {
        // (t, t³) on 0..1 and on 1..3: the second Bézier from the polynomial at t = 1 + 2 s.
        let b = |t0: f64, t1: f64| -> Vec<[f64; 2]> {
            let h = t1 - t0;
            let y = [t0.det_powi(3), t0.det_powi(3) + h * t0 * t0, t0.det_powi(3) + 2.0 * h * t0 * t0 + h * h * t0, t1.det_powi(3)];
            (0..4).map(|i| [t0 + h * i as f64 / 3.0, y[i]]).collect()
        };
        let Curve::Spline { points, .. } = Solidcore.join_bezier_pieces(&[b(0.0, 1.0), b(1.0, 3.0)], 1e-9).unwrap() else { panic!("a spline") };
        assert_eq!(points.len(), 4, "{points:?}");
        assert!(points.last().is_some_and(|p| (p[0] - 3.0).abs() < 1e-12 && (p[1] - 27.0).abs() < 1e-9), "{points:?}");
    }

    /// The two spans of (t, t³) given loose, the second first and backwards, with a line that
    /// leaves the cubic's end round a corner: the spans come back as one chain, run either way
    /// round, and the one cubic they were cut from (four control points, ending at the cubic's
    /// ends), the line as a chain of its own.
    #[test]
    fn join_bezier_chains_puts_loose_spans_back_together() {
        let third = 1.0 / 3.0;
        let first = vec![[0.0, 0.0], [third, 0.0], [2.0 * third, 0.0], [1.0, 1.0]];
        let second = vec![[2.0, 8.0], [5.0 * third, 4.0], [4.0 * third, 2.0], [1.0, 1.0]];
        let corner = vec![[2.0, 8.0], [3.0, 8.0], [4.0, 8.0], [5.0, 8.0]];
        let chains = Solidcore.join_bezier_chains(&[second, corner, first], 1e-9);
        assert_eq!(chains.len(), 2, "{chains:?}");
        let cubic = chains.iter().find(|c| c.pieces.len() == 2).unwrap();
        assert!(cubic.pieces == vec![(2, false), (0, true)] || cubic.pieces == vec![(0, false), (2, true)], "{:?}", cubic.pieces);
        let Ok(Curve::Spline { points, .. }) = &cubic.curve else { panic!("{cubic:?}") };
        assert_eq!(points.len(), 4, "{points:?}");
        let at = |p: &[f64; 3], x: f64, y: f64| (p[0] - x).abs() < 1e-12 && (p[1] - y).abs() < 1e-12;
        let (first, last) = (points[0], points[3]);
        assert!((at(&first, 0.0, 0.0) && at(&last, 2.0, 8.0)) || (at(&first, 2.0, 8.0) && at(&last, 0.0, 0.0)), "{points:?}");
        assert!(chains.iter().any(|c| c.pieces == vec![(1, false)] && c.curve.is_ok()));
    }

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

    /// The adapter's curve evaluation is the services' `ExactCurve`, bit for bit, at every order;
    /// a record it cannot evaluate is refused in its words.
    #[test]
    fn the_adapters_curve_at_is_curve_eval() {
        use solidcore_record::brep::Frame;
        let frame = Frame { origin: [1.0, 2.0, 3.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
        let curves = [
            Curve::Line { start: [0.0, 0.0, 0.0], end: [3.0, 4.0, 0.5] },
            Curve::Circle { frame: frame.clone(), radius: 2.5 },
            Curve::Ellipse { frame, radii: [3.0, 1.25] },
            Curve::Polyline { points: vec![[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 1.0]] },
            Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
                points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, -1.0, 0.5], [3.0, 1.0, 0.0], [4.0, 0.0, 1.0]],
            },
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![[1.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.0, 0.5], [0.0, 1.0, 0.0, 1.0]],
            },
        ];
        for curve in &curves {
            let eval = ExactCurve::read(curve).unwrap();
            for t in [0.0, 0.25, 0.4, 0.7, 1.0, 1.5, f64::NAN] {
                assert_eq!(Solidcore.curve_at(curve, t, CurveOrder::Point), Ok(eval.point(t).map(CurveAt::Point)));
                let velocity = eval.derivs(t).map(|(point, first)| CurveAt::Velocity { point, first });
                assert_eq!(Solidcore.curve_at(curve, t, CurveOrder::Velocity), Ok(velocity));
                for (order, below) in [(CurveOrder::Jet, false), (CurveOrder::JetBelow, true)] {
                    let jet = eval.jet_from(t, below).map(|j| CurveAt::Jet { point: j.point, tangent: j.tangent, curvature: j.curvature });
                    assert_eq!(Solidcore.curve_at(curve, t, order), Ok(jet));
                }
            }
        }
        let bad = Curve::Spline { knots: vec![0.0, 1.0], points: vec![[0.0; 3]; 3] };
        let words = ExactCurve::read(&bad).unwrap_err().to_string();
        assert_eq!(Solidcore.curve_at(&bad, 0.5, CurveOrder::Point), Err(CurveRefused(words)));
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
