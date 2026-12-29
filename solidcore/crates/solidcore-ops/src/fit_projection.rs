//! Fit-spline projection workflows, converting planar records to the kernel's construction.
//! Every interpolation, compact conversion and certified extent calculation is kernel-owned.

use solidcore::curve::fit_point_spline as fit_kernel;
use solidcore::curve::fit_projection as kernel;
use solidcore_convert::{record_vec2, vec2};
use solidcore_record::curve_query::PlanarBsplineClosest;
use solidcore_record::{Seg2, Vec2};

use crate::error::status;
use crate::spline_projection::PlanarSpline;
use crate::Result;

pub use fit_kernel::{SpanHitProgress, SpanHitSearch};

/// Exact Hermite spans and the solved dense derivative-handle rows.
pub type FitPointSplineBezierOutput = (Vec<Vec<Vec2>>, Vec<Vec<Vec2>>);

/// Prepare root isolation for the interval of one fit spline span.
#[allow(clippy::too_many_arguments)]
pub fn fit_spline_span_hits(
    fit_points: &[Vec2],
    handle_tips: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    parameters: &[f64],
    span: usize,
    bounds: [f64; 2],
    target: Vec2,
) -> Result<Option<SpanHitSearch>> {
    let tips: Vec<_> = handle_tips
        .iter()
        .map(|row| row.iter().copied().map(vec2).collect())
        .collect();
    SpanHitSearch::new(
        &points(fit_points),
        &tips,
        degree,
        continuity,
        parameters,
        span,
        bounds,
        vec2(target),
    )
    .map_err(status)
}

fn points(p: &[Vec2]) -> Vec<solidcore::math::Vec2> {
    p.iter().copied().map(vec2).collect()
}

/// Convert the selected natural or cyclic fit to exact control splines, each within `limit`.
pub fn fit_splines(p: &[Vec2], periodic: bool, limit: usize) -> Result<Vec<PlanarSpline>> {
    kernel::fit_splines(&points(p), periodic, limit)
        .map(|curves| {
            curves
                .into_iter()
                .map(|s| PlanarSpline {
                    degree: s.degree,
                    knots: s.knots,
                    weights: s.weights,
                    points: s.points.into_iter().map(record_vec2).collect(),
                })
                .collect()
        })
        .map_err(status)
}

/// The exact cubic Bézier pieces of the selected natural or cyclic fit.
pub fn fit_beziers(p: &[Vec2], periodic: bool) -> Result<Vec<[Vec2; 4]>> {
    kernel::fit_beziers(&points(p), periodic)
        .map(|spans| {
            spans
                .into_iter()
                .map(|span| span.map(record_vec2))
                .collect()
        })
        .map_err(status)
}

/// Unit- or nonuniform-parameter Hermite spans and dense derivative tips after continuity solving.
pub fn fit_point_spline_beziers_with_parameters(
    fit_points: &[Vec2],
    handle_tips: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    parameters: &[f64],
) -> Result<FitPointSplineBezierOutput> {
    let points = points(fit_points);
    let tips: Vec<Vec<solidcore::math::Vec2>> = handle_tips
        .iter()
        .map(|row| row.iter().copied().map(vec2).collect())
        .collect();
    fit_kernel::fit_point_spline_beziers_with_parameters(
        &points, &tips, degree, continuity, parameters,
    )
    .map(|(spans, resolved)| {
        (
            spans
                .into_iter()
                .map(|span| span.into_iter().map(record_vec2).collect())
                .collect(),
            resolved
                .into_iter()
                .map(|row| row.into_iter().map(record_vec2).collect())
                .collect(),
        )
    })
    .map_err(status)
}

/// Optimize higher-order fit-point derivative tips under the requested continuity and distance bound.
pub fn fit_point_spline_min_l1_handles(
    fit_points: &[Vec2],
    old_handle_tips: &[Vec<Vec2>],
    seeded_handle_tips: &[Vec<Vec2>],
    locked_higher_handles: &[Vec<bool>],
    degree: usize,
    continuity: usize,
    parameters: &[f64],
) -> Result<Vec<Vec<Vec2>>> {
    let points = points(fit_points);
    let old_tips: Vec<Vec<solidcore::math::Vec2>> = old_handle_tips
        .iter()
        .map(|row| row.iter().copied().map(vec2).collect())
        .collect();
    let seeded_tips: Vec<Vec<solidcore::math::Vec2>> = seeded_handle_tips
        .iter()
        .map(|row| row.iter().copied().map(vec2).collect())
        .collect();
    fit_kernel::fit_point_spline_min_l1_handles(
        &points,
        &old_tips,
        &seeded_tips,
        locked_higher_handles,
        degree,
        continuity,
        parameters,
    )
    .map(|rows| {
        rows.into_iter()
            .map(|row| row.into_iter().map(record_vec2).collect())
            .collect()
    })
    .map_err(status)
}

/// Derivatives encoded by one fit-point spline endpoint's derivative-handle tips.
pub fn fit_point_spline_endpoint_derivatives(
    point: Vec2,
    handle_tips: &[Vec2],
    at_final_point: bool,
) -> Result<Vec<Vec2>> {
    fit_kernel::endpoint_derivatives_from_handle_tips(
        vec2(point),
        &handle_tips.iter().copied().map(vec2).collect::<Vec<_>>(),
        at_final_point,
    )
    .map(|derivatives| derivatives.into_iter().map(record_vec2).collect())
    .map_err(status)
}

/// Natural derivative-handle tips for an odd-degree unit-interval fit.
pub fn default_fit_point_spline_handle_tips(
    fit_points: &[Vec2],
    degree: usize,
) -> Result<Vec<Vec<Vec2>>> {
    fit_kernel::default_fit_point_spline_handle_tips(&points(fit_points), degree)
        .map(|rows| {
            rows.into_iter()
                .map(|row| row.into_iter().map(record_vec2).collect())
                .collect()
        })
        .map_err(status)
}

/// Degree-elevate a Bezier span without changing its represented curve.
pub fn elevate_bezier_control_points(controls: &[Vec2], target_degree: usize) -> Result<Vec<Vec2>> {
    fit_kernel::elevate_bezier_control_points(&points(controls), target_degree)
        .map(|elevated| elevated.into_iter().map(record_vec2).collect())
        .map_err(status)
}

/// Derivatives of a Bezier span at one endpoint, measured in its unit parameter interval.
pub fn bezier_endpoint_derivatives(
    controls: &[Vec2],
    order_count: usize,
    at_end: bool,
) -> Result<Vec<Vec2>> {
    fit_kernel::bezier_endpoint_derivatives(&points(controls), order_count, at_end)
        .map(|derivatives| derivatives.into_iter().map(record_vec2).collect())
        .map_err(status)
}

/// Derivatives of a polynomial Bezier span at a local parameter in `[0, 1]`.
pub fn bezier_derivatives_at(
    controls: &[Vec2],
    order_count: usize,
    parameter: f64,
) -> Result<Vec<Vec2>> {
    fit_kernel::bezier_derivatives_at(&points(controls), order_count, parameter)
        .map(|derivatives| derivatives.into_iter().map(record_vec2).collect())
        .map_err(status)
}

/// Set a Bezier span's derivatives at one endpoint, preserving any change only on success.
pub fn set_bezier_endpoint_derivatives(
    controls: &mut [Vec2],
    derivatives: &[Vec2],
    at_end: bool,
) -> Result<()> {
    let mut controls_core = points(controls);
    let derivatives_core = points(derivatives);
    fit_kernel::set_bezier_endpoint_derivatives(&mut controls_core, &derivatives_core, at_end)
        .map_err(status)?;
    for (target, point) in controls.iter_mut().zip(controls_core) {
        *target = record_vec2(point);
    }
    Ok(())
}

/// A fit-point derivative handle tip, including the outward convention at a final endpoint.
pub fn fit_point_derivative_tip(
    point: Vec2,
    derivative: Vec2,
    order: usize,
    at_final: bool,
) -> Result<Vec2> {
    fit_kernel::fit_point_derivative_tip(vec2(point), vec2(derivative), order, at_final)
        .map(record_vec2)
        .map_err(status)
}

/// Whether adjacent Bezier spans can share one fit-point derivative handle row.
pub fn spans_share_fit_point_handles(left: &[Vec2], right: &[Vec2], degree: usize) -> Result<bool> {
    fit_kernel::spans_share_fit_point_handles(&points(left), &points(right), degree).map_err(status)
}

/// Whether a fit spline's points and visible derivative tips lie on one span's endpoint chord.
pub fn fit_point_spline_stays_on_chord_line(
    fit_points: &[Vec2],
    tips: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    span: usize,
) -> bool {
    let points_core = points(fit_points);
    let tips_core: Vec<_> = tips.iter().map(|row| points(row)).collect();
    fit_kernel::stays_on_chord_line(&points_core, &tips_core, degree, continuity, span)
}

/// Whether polynomial Bezier controls stay on their endpoint chord and travel forward.
pub fn bezier_is_forward_on_chord(controls: &[Vec2]) -> bool {
    fit_kernel::bezier_is_forward_on_chord(&points(controls))
}

/// One bounded Newton refinement for a fit-spline interval and local Bezier parameter.
pub fn fit_point_spline_cursor_refinement_step(
    point: Vec2,
    nearby_point: Vec2,
    tangent: Vec2,
    interval: f64,
    nearby_interval: f64,
    parameter: f64,
    target: Vec2,
    bounds: [f64; 2],
) -> Option<(f64, f64)> {
    fit_kernel::cursor_refinement_step(
        vec2(point),
        vec2(nearby_point),
        vec2(tangent),
        interval,
        nearby_interval,
        parameter,
        vec2(target),
        bounds,
    )
}

/// Distance between two finite planar points.
pub fn point_distance(a: Vec2, b: Vec2) -> Option<f64> {
    fit_kernel::point_distance(vec2(a), vec2(b))
}

/// Whether two finite vectors point to opposite sides of a line through their origin.
pub fn vectors_have_negative_dot(a: Vec2, b: Vec2) -> Option<bool> {
    fit_kernel::vectors_have_negative_dot(vec2(a), vec2(b))
}

/// Rotate `vector` from `from` toward `to` around `center`, preserving its length.
pub fn rotate_point_between(center: Vec2, from: Vec2, to: Vec2, vector: Vec2) -> Option<Vec2> {
    fit_kernel::rotate_point_between(vec2(center), vec2(from), vec2(to), vec2(vector))
        .map(record_vec2)
}

/// Map a sketch pointer to the dragged point under the mirrored tangent scale and offset.
pub fn fit_point_drag_apply(pointer: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
    fit_kernel::fit_point_drag_apply(vec2(pointer), vec2(offset), vec2(scale)).map(record_vec2)
}

/// Map a dragged point back to the sketch pointer under the mirrored tangent scale and offset.
pub fn fit_point_drag_pointer(point: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
    fit_kernel::fit_point_drag_pointer(vec2(point), vec2(offset), vec2(scale)).map(record_vec2)
}

/// Offset that maps a pointer to an existing point under an axis-aligned mirror scale.
pub fn fit_point_drag_offset(point: Vec2, pointer: Vec2, scale: Vec2) -> Option<Vec2> {
    fit_kernel::fit_point_drag_offset(vec2(point), vec2(pointer), vec2(scale)).map(record_vec2)
}

/// Move a dragged handle by a scaled pointer delta.
pub fn fit_point_drag_delta(
    handle: Vec2,
    pointer_start: Vec2,
    pointer_now: Vec2,
    scale: Vec2,
) -> Option<Vec2> {
    fit_kernel::fit_point_drag_delta(
        vec2(handle),
        vec2(pointer_start),
        vec2(pointer_now),
        vec2(scale),
    )
    .map(record_vec2)
}

/// The centre and radius of the osculating circle from a point and its first two derivatives.
pub fn osculating_circle_from_derivatives(
    point: Vec2,
    tangent: Vec2,
    acceleration: Vec2,
) -> Option<(Vec2, f64)> {
    fit_kernel::osculating_circle_from_derivatives(vec2(point), vec2(tangent), vec2(acceleration))
        .map(|(center, radius)| (record_vec2(center), radius))
}

/// The curvature vector towards the centre of curvature from first and second derivatives.
pub fn curvature_from_derivatives(tangent: Vec2, acceleration: Vec2) -> Option<Vec2> {
    fit_kernel::curvature_from_derivatives(vec2(tangent), vec2(acceleration)).map(record_vec2)
}

/// Acceleration at `fit` for the osculating circle through `pointer`.
pub fn osculating_circle_acceleration(
    fit: Vec2,
    pointer: Vec2,
    tangent: Vec2,
    current_acceleration: Vec2,
) -> Option<Vec2> {
    fit_kernel::osculating_circle_acceleration(
        vec2(fit),
        vec2(pointer),
        vec2(tangent),
        vec2(current_acceleration),
    )
    .map(record_vec2)
}

/// The natural interpolation's Hermite pieces, retaining its chord-length parameters.
pub fn natural_spans(p: &[Vec2]) -> Result<Vec<(Vec2, Vec2, Vec2, Vec2)>> {
    kernel::natural_spans(&points(p))
        .map(|spans| {
            spans
                .into_iter()
                .map(|(a, b, c, d)| {
                    (
                        record_vec2(a),
                        record_vec2(b),
                        record_vec2(c),
                        record_vec2(d),
                    )
                })
                .collect()
        })
        .map_err(status)
}

/// Validate the closure, distinct samples and chord regularity of cyclic interpolation.
pub fn check_periodic(p: &[Vec2]) -> Result<()> {
    kernel::check_periodic(&points(p)).map_err(status)
}

/// Check a control spline's explicit clamped knots and positive weights.
pub fn check_control(
    n: usize,
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    limit: usize,
) -> Result<()> {
    kernel::check_control(n, degree, knots, weights, limit).map_err(status)
}

/// Effective degree and clamped uniform knots for an implicit control spline.
pub fn uniform_knots(n: usize, degree: usize) -> Result<(usize, Vec<f64>)> {
    kernel::uniform_knots(n, degree).map_err(status)
}

/// A point or a certified complete line image, or `None` for a planar curve.
pub fn linear_image(
    p: &[Vec2],
    degree: usize,
    knots: &[f64],
    weights: &[f64],
    roundoff: f64,
) -> Result<Option<[Vec2; 2]>> {
    kernel::linear_image(&points(p), degree, knots, weights, roundoff)
        .map(|line| line.map(|ends| ends.map(record_vec2)))
        .map_err(status)
}

/// Homogeneous controls normalized by the largest weight without changing the represented curve.
pub fn homogeneous_controls(p: &[Vec2], weights: &[f64]) -> Result<Vec<[f64; 4]>> {
    kernel::homogeneous_controls(&points(p), weights).map_err(status)
}

/// Reverse explicit metadata while preserving the spline's exact knot spacings.
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    kernel::reversed_metadata(knots, weights)
}

/// Exact closest point on a non-rational planar B-spline, with active basis weights and normal.
#[must_use]
pub fn bspline_closest(
    ctrl: &[Vec2],
    degree: u8,
    periodic: bool,
    knots: Option<&[f64]>,
    weights: Option<&[f64]>,
    q: Vec2,
) -> Option<PlanarBsplineClosest> {
    let pts = points(ctrl);
    let hit = kernel::bspline_closest(&pts, degree, periodic, knots, weights, vec2(q))?;
    Some(PlanarBsplineClosest {
        signed_dist: hit.signed_dist,
        normal: record_vec2(hit.normal),
        degree: hit.degree,
        cp_indices: hit.cp_indices,
        basis: hit.basis,
        analytic_grad_ok: hit.analytic_grad_ok,
    })
}

/// Exact squared distance from `q` to the axis-aligned bounding box of `seg`'s control points
/// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull segments).
#[must_use]
pub fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    let q = vec2(q);
    match *seg {
        Seg2::Line { a, b } => kernel::points_aabb_dist2(&[vec2(a), vec2(b)], q),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            kernel::points_aabb_dist2(&[vec2(p0), vec2(p1), vec2(p2), vec2(p3)], q)
        }
        Seg2::Bezier { n, ref p } => {
            let mut pts = [solidcore::math::Vec2::ZERO; kernel::MAX_BSPLINE_COLS];
            let count = (usize::from(n) + 1).min(p.len()).min(pts.len());
            for (dst, src) in pts.iter_mut().zip(p.iter()).take(count) {
                *dst = vec2(*src);
            }
            pts.get(..count)
                .map_or(0.0, |slice| kernel::points_aabb_dist2(slice, q))
        }
        Seg2::Conic { a, apex, b, w } if w > 0.0 => {
            kernel::points_aabb_dist2(&[vec2(a), vec2(apex), vec2(b)], q)
        }
        Seg2::Arc { .. } | Seg2::Conic { .. } => 0.0,
    }
}
