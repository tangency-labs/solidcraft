//! Odd-degree fit-point Hermite splines with a parameter interval between each pair of fit points.
//!
//! A handle tip stores the derivative of order `k` divided by `3^k`. The final point reverses
//! the handle direction for odd derivative orders so those handles point outward from the curve.
//!
//! # Representation error certificate design
//!
//! The input points, handle tips, parameters, degree, and requested continuity define the source
//! curve in exact arithmetic. Treat each stored `f64` as an exact real input, enclose the exact
//! interval differences and handle derivatives, and assemble an interval enclosure of the exact
//! block-tridiagonal continuity system. A floating-point solve can supply a candidate solution,
//! but a verified sparse linear solve must establish that the system is regular and enclose its
//! unique solution. If that proof does not close with finite bounds, the result is uncertified;
//! it does not invalidate or reject the source spline.
//!
//! From the enclosed source derivatives, evaluate the Hermite-to-Bernstein formulas with outward
//! arithmetic, including the exact local-to-absolute frame maps. Treat each returned `f64` Bezier
//! control as an exact point and subtract the enclosed source control. Bernstein basis functions
//! are non-negative and sum to one on a span, so the convex hull of these coefficient differences
//! bounds the positional deviation over the entire span. Apply the same construction to finite
//! differences of the coefficient differences, divided by the actual parameter interval to the
//! requested derivative order, to bound endpoint derivative errors. A separate outward-rounded
//! comparison of adjacent stored spans bounds their joint mismatch.
//!
//! This route follows verified-solution methods for floating-point linear systems (Rump,
//! *Verification methods: rigorous results using floating-point arithmetic*, *Acta Numerica* 19,
//! 287–449, 2010, <https://doi.org/10.1017/S0962492910000061>) and the Bernstein convex-hull
//! property used by the kernel's existing certificates (`docs/definitions-and-certificates.md`,
//! §4.2). The kernel already has outward-rounded intervals, but it does not yet have a verified
//! block-tridiagonal solve for this continuity system. That solver and its successful enclosure
//! conditions need design review before the bound API is implemented.

use crate::error::{geom::GeomFailure, topology::TopologyFailure};
use crate::math::Vec2;
use crate::{Result, SolidError};
use microlp::{
    ComparisonOp, OptimizationDirection, Problem, SolutionStatus, SolveOutcome, Variable,
};

#[path = "fit_spline_hits.rs"]
mod hits;
pub use hits::{SpanHitProgress, SpanHitSearch};
mod endpoint;
pub use endpoint::{curvature_from_derivatives, endpoint_derivatives_from_handle_tips};

const OP: &str = "curve::fit_point_spline";
const MAX_FIT_POINTS: usize = 16_384;
const MAX_COORDINATE: f64 = 1e9;
const MAX_BLOCK: usize = 4;
const PIVOT_TOLERANCE: f64 = 1e-12;

type Block = [[f64; MAX_BLOCK]; MAX_BLOCK];
type VectorBlock = [Vec2; MAX_BLOCK];
type BezierChain = Vec<Vec<Vec2>>;

fn bad<T>(reason: &'static str) -> Result<T> {
    Err(SolidError::invalid_input(OP, reason))
}

fn fit_point_matrix_entry_mut<T>(rows: &mut [Vec<T>], row: usize, column: usize) -> Result<&mut T> {
    rows.get_mut(row)
        .and_then(|values| values.get_mut(column))
        .ok_or_else(|| {
            SolidError::invalid_input(OP, "fit-point continuity matrix entry is missing")
        })
}

fn fit_point_tensor_entry_mut<T>(
    rows: &mut [Vec<Vec<T>>],
    first: usize,
    second: usize,
    third: usize,
) -> Result<&mut T> {
    rows.get_mut(first)
        .and_then(|values| values.get_mut(second))
        .and_then(|values| values.get_mut(third))
        .ok_or_else(|| {
            SolidError::invalid_input(OP, "fit-point continuity tensor entry is missing")
        })
}

fn fit_point_tensor_value<T: Copy>(
    rows: &[Vec<Vec<T>>],
    first: usize,
    second: usize,
    third: usize,
) -> Result<T> {
    rows.get(first)
        .and_then(|values| values.get(second))
        .and_then(|values| values.get(third))
        .copied()
        .ok_or_else(|| {
            SolidError::invalid_input(OP, "fit-point continuity tensor entry is missing")
        })
}

fn singular<T>(measure: f64) -> Result<T> {
    Err(SolidError::geom(OP, GeomFailure::Singular { measure }))
}

fn reserve_exact<T>(values: &mut Vec<T>, additional: usize) -> Result<()> {
    values
        .try_reserve_exact(additional)
        .map_err(|_| SolidError::topology(OP, TopologyFailure::AllocationFailed))
}

fn finite(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

fn bounded(point: Vec2) -> bool {
    finite(point) && point.x.abs() < MAX_COORDINATE && point.y.abs() < MAX_COORDINATE
}

fn divided(point: Vec2, divisor: f64) -> Vec2 {
    Vec2::new(point.x / divisor, point.y / divisor)
}

fn derivative_handle_divisor(order: usize) -> Result<f64> {
    if order == 0 {
        return bad("fit-point derivative handle order must be positive");
    }
    let mut divisor: f64 = 1.0;
    for _ in 0..order {
        divisor *= 3.0;
        if !divisor.is_finite() {
            return bad("fit-point derivative handle order is outside the numeric range");
        }
    }
    Ok(divisor)
}

fn degree_order(degree: usize) -> Result<usize> {
    match degree {
        3 | 5 | 7 | 9 => Ok((degree - 1) / 2),
        _ => bad("fit-point spline degree must be 3, 5, 7, or 9"),
    }
}

fn validate_points(points: &[Vec2]) -> Result<()> {
    if !(2..=MAX_FIT_POINTS).contains(&points.len()) || points.iter().any(|point| !bounded(*point))
    {
        return bad("fit-point spline needs a bounded set of at least two fit points");
    }
    Ok(())
}

fn validate_parameters(points: &[Vec2], parameters: &[f64]) -> Result<Vec<f64>> {
    if !parameters.is_empty() && parameters.len() != points.len() {
        return bad("fit-point parameters do not match the fit points");
    }
    let mut intervals = Vec::with_capacity(points.len().saturating_sub(1));
    for index in 0..points.len().saturating_sub(1) {
        let start = if parameters.is_empty() {
            index as f64
        } else {
            *parameters
                .get(index)
                .ok_or_else(|| SolidError::invalid_input(OP, "fit-point parameter is missing"))?
        };
        let end = if parameters.is_empty() {
            (index + 1) as f64
        } else {
            *parameters
                .get(index + 1)
                .ok_or_else(|| SolidError::invalid_input(OP, "fit-point parameter is missing"))?
        };
        let interval = end - start;
        if !start.is_finite()
            || !end.is_finite()
            || !interval.is_finite()
            || interval <= 1e-12
            || interval > MAX_COORDINATE
        {
            return bad("fit-point parameters must be finite and strictly increasing");
        }
        intervals.push(interval);
    }
    if !parameters.is_empty()
        && parameters
            .iter()
            .any(|parameter| !parameter.is_finite() || parameter.abs() > MAX_COORDINATE)
    {
        return bad("fit-point parameters are outside the supported range");
    }
    Ok(intervals)
}

fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut value = 1.0;
    for i in 1..=k {
        value *= (n + 1 - i) as f64 / i as f64;
    }
    value
}

fn falling_factorial(n: usize, k: usize) -> f64 {
    let mut value = 1.0;
    for i in 0..k {
        value *= (n - i) as f64;
    }
    value
}

/// Degree-elevate a polynomial Bezier span without changing its curve.
pub fn elevate_bezier_control_points(controls: &[Vec2], target_degree: usize) -> Result<Vec<Vec2>> {
    if controls.len() < 2
        || controls.len() > 10
        || target_degree > 9
        || controls.len().saturating_sub(1) > target_degree
        || controls.iter().any(|point| !bounded(*point))
    {
        return bad("Bezier controls cannot be elevated to the requested degree");
    }
    let mut elevated = controls.to_vec();
    while elevated.len() <= target_degree {
        let degree = elevated.len().saturating_sub(1);
        let divisor = (degree + 1) as f64;
        let mut next = vec![Vec2::ZERO; degree + 2];
        let (Some(first), Some(last)) = (elevated.first().copied(), elevated.last().copied())
        else {
            return bad("Bezier controls are incomplete during degree elevation");
        };
        let Some(next_first) = next.first_mut() else {
            return bad("elevated Bezier controls are incomplete");
        };
        *next_first = first;
        let Some(next_last) = next.last_mut() else {
            return bad("elevated Bezier controls are incomplete");
        };
        *next_last = last;
        for (index, target) in next.iter_mut().enumerate().take(degree + 1).skip(1) {
            let (Some(left), Some(right)) = (elevated.get(index - 1), elevated.get(index)) else {
                return bad("Bezier controls are incomplete during degree elevation");
            };
            let ratio = index as f64 / divisor;
            *target = *left * ratio + *right * (1.0 - ratio);
        }
        elevated = next;
    }
    if elevated.iter().any(|point| !bounded(*point)) {
        return bad("elevated Bezier controls are outside the supported range");
    }
    Ok(elevated)
}

/// Derivatives of a Bezier span at one endpoint, measured in its unit parameter interval.
pub fn bezier_endpoint_derivatives(
    controls: &[Vec2],
    order_count: usize,
    at_end: bool,
) -> Result<Vec<Vec2>> {
    let Some(degree) = controls.len().checked_sub(1) else {
        return bad("Bezier span has no controls");
    };
    if controls.len() > 10 || order_count > degree || controls.iter().any(|point| !bounded(*point))
    {
        return bad("Bezier span cannot provide the requested endpoint derivatives");
    }
    let mut differences = controls.to_vec();
    if at_end {
        differences.reverse();
    }
    let mut derivatives = Vec::new();
    reserve_exact(&mut derivatives, order_count)?;
    for order in 1..=order_count {
        let next_len = differences.len().saturating_sub(1);
        for index in 0..next_len {
            let (Some(a), Some(b)) = (
                differences.get(index).copied(),
                differences.get(index + 1).copied(),
            ) else {
                return bad("Bezier derivative controls are incomplete");
            };
            let Some(target) = differences.get_mut(index) else {
                return bad("Bezier derivative controls are incomplete");
            };
            *target = b - a;
        }
        differences.truncate(next_len);
        let Some(first) = differences.first().copied() else {
            return bad("Bezier endpoint derivative is missing");
        };
        let sign = if at_end && order % 2 == 1 { -1.0 } else { 1.0 };
        let derivative = first * (falling_factorial(degree, order) * sign);
        if !bounded(derivative) {
            return bad("Bezier endpoint derivative is outside the supported range");
        }
        derivatives.push(derivative);
    }
    Ok(derivatives)
}

/// Derivatives of a polynomial Bezier span at `parameter`, measured in its local unit interval.
pub fn bezier_derivatives_at(
    controls: &[Vec2],
    order_count: usize,
    parameter: f64,
) -> Result<Vec<Vec2>> {
    let Some(degree) = controls.len().checked_sub(1) else {
        return bad("Bezier span has no controls");
    };
    if controls.len() > 10
        || order_count > degree
        || controls.iter().any(|point| !bounded(*point))
        || !parameter.is_finite()
        || !(0.0..=1.0).contains(&parameter)
    {
        return bad("Bezier span cannot provide the requested derivatives");
    }
    let mut differences = controls.to_vec();
    let mut derivatives = Vec::new();
    reserve_exact(&mut derivatives, order_count)?;
    for order in 1..=order_count {
        let next_len = differences.len().saturating_sub(1);
        for index in 0..next_len {
            let (Some(a), Some(b)) = (
                differences.get(index).copied(),
                differences.get(index + 1).copied(),
            ) else {
                return bad("Bezier derivative controls are incomplete");
            };
            let Some(target) = differences.get_mut(index) else {
                return bad("Bezier derivative controls are incomplete");
            };
            *target = b - a;
        }
        differences.truncate(next_len);
        let scale = falling_factorial(degree, order);
        let mut row = differences
            .iter()
            .map(|value| *value * scale)
            .collect::<Vec<_>>();
        while row.len() > 1 {
            for index in 0..row.len().saturating_sub(1) {
                let (Some(a), Some(b)) = (row.get(index).copied(), row.get(index + 1).copied())
                else {
                    return bad("Bezier derivative evaluation is incomplete");
                };
                let Some(target) = row.get_mut(index) else {
                    return bad("Bezier derivative evaluation is incomplete");
                };
                *target = a * (1.0 - parameter) + b * parameter;
            }
            row.pop();
        }
        let Some(derivative) = row.first().copied() else {
            return bad("Bezier derivative evaluation is empty");
        };
        if !bounded(derivative) {
            return bad("Bezier derivative is outside the supported range");
        }
        derivatives.push(derivative);
    }
    Ok(derivatives)
}

fn set_bezier_start_derivatives(controls: &mut [Vec2], derivatives: &[Vec2]) -> Result<()> {
    let Some(degree) = controls.len().checked_sub(1) else {
        return bad("Bezier span has no controls");
    };
    if controls.len() > 10
        || derivatives.len() > degree
        || controls.iter().any(|point| !bounded(*point))
        || derivatives.iter().any(|d| !bounded(*d))
    {
        return bad("Bezier endpoint derivatives do not fit its controls");
    }
    for (index, derivative) in derivatives.iter().enumerate() {
        let order = index + 1;
        let mut known_difference = Vec2::ZERO;
        for control in 0..order {
            let coefficient = binomial(order, control);
            let sign = if (order - control) % 2 == 0 {
                1.0
            } else {
                -1.0
            };
            let Some(point) = controls.get(control).copied() else {
                return bad("Bezier endpoint controls are incomplete");
            };
            known_difference += point * (coefficient * sign);
        }
        let Some(target) = controls.get_mut(order) else {
            return bad("Bezier endpoint control is missing");
        };
        *target = *derivative / falling_factorial(degree, order) - known_difference;
        if !bounded(*target) {
            return bad("adjusted Bezier control is outside the supported range");
        }
    }
    Ok(())
}

/// Set the requested derivatives at one endpoint while keeping the other control points as
/// determined by the corresponding triangular Bernstein system.
pub fn set_bezier_endpoint_derivatives(
    controls: &mut [Vec2],
    derivatives: &[Vec2],
    at_end: bool,
) -> Result<()> {
    if at_end {
        let mut reversed = controls.to_vec();
        reversed.reverse();
        let reversed_derivatives: Vec<Vec2> = derivatives
            .iter()
            .enumerate()
            .map(|(index, derivative)| {
                if (index + 1) % 2 == 1 {
                    -*derivative
                } else {
                    *derivative
                }
            })
            .collect();
        set_bezier_start_derivatives(&mut reversed, &reversed_derivatives)?;
        reversed.reverse();
        if controls.len() != reversed.len() {
            return bad("reversed Bezier controls changed length");
        }
        for (target, source) in controls.iter_mut().zip(reversed) {
            *target = source;
        }
        Ok(())
    } else {
        set_bezier_start_derivatives(controls, derivatives)
    }
}

/// A fit-point derivative handle tip, including the outward convention at a final endpoint.
pub fn fit_point_derivative_tip(
    point: Vec2,
    derivative: Vec2,
    order: usize,
    at_final: bool,
) -> Result<Vec2> {
    if order == 0 || !bounded(point) || !bounded(derivative) {
        return bad("fit-point derivative handle input is outside the supported range");
    }
    let offset = divided(derivative, derivative_handle_divisor(order)?);
    let tip = if at_final && order % 2 == 1 {
        point - offset
    } else {
        point + offset
    };
    if !bounded(tip) {
        return bad("fit-point derivative handle is outside the supported range");
    }
    Ok(tip)
}

/// Whether adjacent Bezier spans have derivative data that can share one fit-point handle row.
pub fn spans_share_fit_point_handles(left: &[Vec2], right: &[Vec2], degree: usize) -> Result<bool> {
    let order_count = degree_order(degree)?;
    let left_derivatives = bezier_endpoint_derivatives(left, order_count, true)?;
    let right_derivatives = bezier_endpoint_derivatives(right, order_count, false)?;
    let Some(origin) = left.last().copied() else {
        return bad("the left Bezier span has no endpoint");
    };
    let extent = left
        .iter()
        .chain(right)
        .fold(1e-9_f64, |scale, point| scale.max(point.distance(origin)));
    let coordinate_scale = left.iter().chain(right).fold(0.0_f64, |scale, point| {
        scale.max(point.x.abs()).max(point.y.abs())
    });
    let tolerance = (extent * 2e-11).max(coordinate_scale * (128.0 * f64::EPSILON));
    Ok(left_derivatives
        .iter()
        .zip(right_derivatives)
        .all(|(a, b)| a.distance(b) <= tolerance))
}

/// Distance between two finite planar points.
pub fn point_distance(a: Vec2, b: Vec2) -> Option<f64> {
    if !finite(a) || !finite(b) {
        return None;
    }
    let distance = crate::math::det::hypot(a.x - b.x, a.y - b.y);
    distance.is_finite().then_some(distance)
}

/// Whether all fit points and the visible derivative tips lie on the chord of one spline span.
/// Solver-owned higher derivatives are omitted when their slots exceed the visible handle count.
pub fn stays_on_chord_line(
    points: &[Vec2],
    tips: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    span: usize,
) -> bool {
    let Ok(order) = degree_order(degree) else {
        return false;
    };
    if tips.len() != points.len() {
        return false;
    }
    let Some((&start, &end)) = points.get(span).zip(points.get(span.saturating_add(1))) else {
        return false;
    };
    let chord = end - start;
    let Some(axis) = crate::math::unit_2d([chord.x, chord.y]).map(Vec2::from_array) else {
        return false;
    };
    let visible = order.saturating_sub(continuity.saturating_sub(order));
    let on_line = |point: Vec2| {
        let offset = point - start;
        let cross = offset.x * axis.y - offset.y * axis.x;
        cross.abs() <= 32.0 * f64::EPSILON * (1.0 + crate::math::det::hypot(offset.x, offset.y))
    };
    points.iter().copied().all(on_line)
        && tips.iter().enumerate().all(|(index, row)| {
            let count = if index == 0 || index + 1 == points.len() {
                order
            } else {
                visible
            };
            row.iter().take(count).copied().all(on_line)
        })
}

/// Whether a polynomial Bezier segment stays on its endpoint chord and travels forward along it.
pub fn bezier_is_forward_on_chord(controls: &[Vec2]) -> bool {
    fn check(controls: &[Vec2], origin: Vec2, axis: Vec2, tolerance: f64, depth: usize) -> bool {
        let along = |point: Vec2| (point - origin).dot(axis);
        if controls.iter().any(|point| {
            let offset = *point - origin;
            (offset.x * axis.y - offset.y * axis.x).abs() > tolerance
        }) {
            return false;
        }
        if controls.windows(2).all(|pair| match pair {
            [first, second] => along(*first) <= along(*second) + tolerance,
            _ => false,
        }) {
            return true;
        }
        let (Some(first), Some(last)) = (controls.first().copied(), controls.last().copied())
        else {
            return false;
        };
        if depth == 0 || along(first) > along(last) + tolerance {
            return false;
        }
        let count = controls.len();
        let mut row = [Vec2::ZERO; 10];
        let mut left = [Vec2::ZERO; 10];
        let mut right = [Vec2::ZERO; 10];
        let (Some(row_controls), Some(left_first), Some(right_last)) = (
            row.get_mut(..count),
            controls.first().copied(),
            controls.last().copied(),
        ) else {
            return false;
        };
        if row_controls.len() != controls.len() {
            return false;
        }
        for (target, source) in row_controls.iter_mut().zip(controls) {
            *target = *source;
        }
        let (Some(left_start), Some(right_end)) = (left.first_mut(), right.get_mut(count - 1))
        else {
            return false;
        };
        *left_start = left_first;
        *right_end = right_last;
        let mut size = count;
        while size > 1 {
            for index in 0..size.saturating_sub(1) {
                let Some(next) = index.checked_add(1) else {
                    return false;
                };
                let (Some(first), Some(second)) = (row.get(index).copied(), row.get(next).copied())
                else {
                    return false;
                };
                let Some(target) = row.get_mut(index) else {
                    return false;
                };
                *target = (first + second) * 0.5;
            }
            size -= 1;
            let (Some(left_point), Some(right_point)) =
                (row.first().copied(), row.get(size - 1).copied())
            else {
                return false;
            };
            let (Some(left_target), Some(right_target)) =
                (left.get_mut(count - size), right.get_mut(size - 1))
            else {
                return false;
            };
            *left_target = left_point;
            *right_target = right_point;
        }
        let (Some(left_controls), Some(right_controls)) = (left.get(..count), right.get(..count))
        else {
            return false;
        };
        check(left_controls, origin, axis, tolerance, depth - 1)
            && check(right_controls, origin, axis, tolerance, depth - 1)
    }

    if !(2..=10).contains(&controls.len()) || controls.iter().any(|point| !finite(*point)) {
        return false;
    }
    let (Some(start), Some(end)) = (controls.first().copied(), controls.last().copied()) else {
        return false;
    };
    let chord = end - start;
    let Some(axis) = crate::math::unit_2d([chord.x, chord.y]).map(Vec2::from_array) else {
        return false;
    };
    let tolerance = 32.0 * f64::EPSILON * (1.0 + crate::math::det::hypot(chord.x, chord.y));
    check(controls, start, axis, tolerance, 12)
}

/// One bounded Newton refinement for a fit-spline interval and its local Bezier parameter.
pub fn cursor_refinement_step(
    point: Vec2,
    nearby_point: Vec2,
    tangent: Vec2,
    interval: f64,
    nearby_interval: f64,
    parameter: f64,
    target: Vec2,
    bounds: [f64; 2],
) -> Option<(f64, f64)> {
    if !finite(point)
        || !finite(nearby_point)
        || !finite(tangent)
        || !finite(target)
        || !interval.is_finite()
        || interval <= 0.0
        || !nearby_interval.is_finite()
        || nearby_interval == interval
        || !parameter.is_finite()
        || !bounds[0].is_finite()
        || bounds[0] <= 0.0
        || !bounds[1].is_finite()
        || bounds[1] <= bounds[0]
    {
        return None;
    }
    let along_interval = (nearby_point - point) / (nearby_interval - interval);
    let error = target - point;
    let determinant = along_interval.x * tangent.y - along_interval.y * tangent.x;
    let along_interval_length = crate::math::det::hypot(along_interval.x, along_interval.y);
    let tangent_length = crate::math::det::hypot(tangent.x, tangent.y);
    if !determinant.is_finite()
        || determinant.abs() <= 1e-12 * along_interval_length * tangent_length
    {
        return None;
    }
    let step_interval = (error.x * tangent.y - error.y * tangent.x) / determinant;
    let step_parameter = (along_interval.x * error.y - along_interval.y * error.x) / determinant;
    let damping = (0.25 * interval / step_interval.abs())
        .min(0.25 / step_parameter.abs())
        .min(1.0);
    let next_interval = (interval + damping * step_interval).clamp(bounds[0], bounds[1]);
    let next_parameter = (parameter + damping * step_parameter).clamp(0.0, 1.0);
    (next_interval.is_finite()
        && next_parameter.is_finite()
        && (next_interval != interval || next_parameter != parameter))
        .then_some((next_interval, next_parameter))
}

/// Whether two finite vectors point to opposite sides of a line through their origin.
pub fn vectors_have_negative_dot(a: Vec2, b: Vec2) -> Option<bool> {
    if !finite(a) || !finite(b) {
        return None;
    }
    let a_length = crate::math::det::hypot(a.x, a.y);
    let b_length = crate::math::det::hypot(b.x, b.y);
    if !a_length.is_finite() || !b_length.is_finite() {
        return None;
    }
    if a_length == 0.0 || b_length == 0.0 {
        return Some(false);
    }
    let dot = (a.x / a_length) * (b.x / b_length) + (a.y / a_length) * (b.y / b_length);
    dot.is_finite().then_some(dot < 0.0)
}

/// Rotate `vector` by the signed angle from `from` to `to`, preserving its magnitude.
fn rotate_vector_between(from: Vec2, to: Vec2, vector: Vec2) -> Option<Vec2> {
    if !finite(from) || !finite(to) || !finite(vector) {
        return None;
    }
    let from_length = crate::math::det::hypot(from.x, from.y);
    let to_length = crate::math::det::hypot(to.x, to.y);
    if !from_length.is_finite()
        || !to_length.is_finite()
        || from_length <= 1e-9
        || to_length <= 1e-9
    {
        return None;
    }
    let (from_x, from_y) = (from.x / from_length, from.y / from_length);
    let (to_x, to_y) = (to.x / to_length, to.y / to_length);
    let cosine = from_x * to_x + from_y * to_y;
    let sine = from_x * to_y - from_y * to_x;
    let rotated = Vec2::new(
        vector.x * cosine - vector.y * sine,
        vector.x * sine + vector.y * cosine,
    );
    finite(rotated).then_some(rotated)
}

/// Rotate `vector` from `from` toward `to` around `center`, preserving its length.
pub fn rotate_point_between(center: Vec2, from: Vec2, to: Vec2, vector: Vec2) -> Option<Vec2> {
    let point = center + rotate_vector_between(from, to, vector)?;
    finite(point).then_some(point)
}

/// Map a sketch pointer to the dragged point, applying its mirrored tangent scale and offset.
pub fn fit_point_drag_apply(pointer: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
    let point = Vec2::new(
        pointer.x * scale.x + offset.x,
        pointer.y * scale.y + offset.y,
    );
    finite(point).then_some(point)
}

/// Map a dragged point back to the sketch pointer, applying the inverse mirror and offset.
pub fn fit_point_drag_pointer(point: Vec2, offset: Vec2, scale: Vec2) -> Option<Vec2> {
    let pointer = Vec2::new(
        (point.x - offset.x) * scale.x,
        (point.y - offset.y) * scale.y,
    );
    finite(pointer).then_some(pointer)
}

/// Offset that maps a pointer to an existing point under an axis-aligned mirror scale.
pub fn fit_point_drag_offset(point: Vec2, pointer: Vec2, scale: Vec2) -> Option<Vec2> {
    let offset = Vec2::new(point.x - pointer.x * scale.x, point.y - pointer.y * scale.y);
    finite(offset).then_some(offset)
}

/// Move a dragged handle by a scaled pointer delta.
pub fn fit_point_drag_delta(
    handle: Vec2,
    pointer_start: Vec2,
    pointer_now: Vec2,
    scale: Vec2,
) -> Option<Vec2> {
    let delta = pointer_now - pointer_start;
    let target = Vec2::new(handle.x + delta.x * scale.x, handle.y + delta.y * scale.y);
    finite(target).then_some(target)
}

/// The centre and radius of the osculating circle from a point and its first two derivatives.
pub fn osculating_circle_from_derivatives(
    point: Vec2,
    tangent: Vec2,
    acceleration: Vec2,
) -> Option<(Vec2, f64)> {
    if !finite(point) || !finite(tangent) || !finite(acceleration) {
        return None;
    }
    let cross = tangent.x * acceleration.y - tangent.y * acceleration.x;
    let speed_squared = tangent.x * tangent.x + tangent.y * tangent.y;
    if !cross.is_finite()
        || !speed_squared.is_finite()
        || speed_squared <= 1e-18
        || cross.abs() <= 1e-12 * speed_squared
    {
        return None;
    }
    let center = point + Vec2::new(-tangent.y, tangent.x) * (speed_squared / cross);
    let radius = crate::math::det::hypot(center.x - point.x, center.y - point.y);
    (bounded(center) && radius.is_finite() && radius > 0.0 && radius < MAX_COORDINATE)
        .then_some((center, radius))
}

/// Acceleration at `fit` for the osculating circle through `pointer`, keeping the tangential
/// component of `current_acceleration` unchanged.
pub fn osculating_circle_acceleration(
    fit: Vec2,
    pointer: Vec2,
    tangent: Vec2,
    current_acceleration: Vec2,
) -> Option<Vec2> {
    if !finite(fit) || !finite(pointer) || !finite(tangent) || !finite(current_acceleration) {
        return None;
    }
    let speed = crate::math::det::hypot(tangent.x, tangent.y);
    if !speed.is_finite() || speed <= 1e-9 {
        return None;
    }
    let direction = Vec2::new(tangent.x / speed, tangent.y / speed);
    let normal = Vec2::new(-direction.y, direction.x);
    let from_fit = pointer - fit;
    let distance_squared = from_fit.dot(from_fit);
    let twice_normal_distance = 2.0 * from_fit.dot(normal);
    if distance_squared <= 1e-18
        || !distance_squared.is_finite()
        || twice_normal_distance.abs() <= from_fit.length() * 1e-9
    {
        return None;
    }
    let signed_radius = distance_squared / twice_normal_distance;
    if !signed_radius.is_finite() || signed_radius.abs() <= 1e-9 {
        return None;
    }
    let target_normal = speed * speed / signed_radius;
    let acceleration = direction * current_acceleration.dot(direction) + normal * target_normal;
    finite(acceleration).then_some(acceleration)
}

#[derive(Clone, Debug)]
struct FramedBezier {
    origin: Vec2,
    scale: f64,
    controls: Vec<Vec2>,
}

fn max_component(point: Vec2) -> f64 {
    point.x.abs().max(point.y.abs())
}

/// Bernstein controls from the endpoint derivatives through `m`, computed around this span's
/// midpoint and in units of its largest endpoint or parameter-scaled derivative displacement.
fn hermite_controls_in_span_frame(
    start: Vec2,
    end: Vec2,
    start_derivatives: &[Vec2],
    end_derivatives: &[Vec2],
    degree: usize,
    interval: f64,
) -> Result<FramedBezier> {
    let m = (degree - 1) / 2;
    if start_derivatives.len() != m || end_derivatives.len() != m {
        return bad("Hermite derivative rows do not match the degree");
    }

    let origin = start * 0.5 + end * 0.5;
    let mut scale = max_component(start - origin).max(max_component(end - origin));
    for order in 1..=m {
        let interval_power = crate::math::det::powi(interval, order as i32);
        for derivative in [
            start_derivatives.get(order - 1),
            end_derivatives.get(order - 1),
        ] {
            let Some(derivative) = derivative.copied() else {
                return bad("Hermite derivative is missing while scaling its span frame");
            };
            let extent = derivative * interval_power;
            if !finite(extent) {
                return bad("Hermite span frame is outside the numeric range");
            }
            scale = scale.max(max_component(extent));
        }
    }
    if !scale.is_finite() {
        return bad("Hermite span frame is outside the numeric range");
    }
    if scale == 0.0 {
        scale = 1.0;
    }

    let local_start = divided(start - origin, scale);
    let local_end = divided(end - origin, scale);
    let local_start_derivatives: Vec<Vec2> = start_derivatives
        .iter()
        .map(|derivative| divided(*derivative, scale))
        .collect();
    let local_end_derivatives: Vec<Vec2> = end_derivatives
        .iter()
        .map(|derivative| divided(*derivative, scale))
        .collect();
    let controls = hermite_controls(
        local_start,
        local_end,
        &local_start_derivatives,
        &local_end_derivatives,
        degree,
        interval,
    )?;
    Ok(FramedBezier {
        origin,
        scale,
        controls,
    })
}

/// Bernstein controls from the endpoint derivatives through `m` on a parameter interval.
/// Coordinates are expected in a span-local frame so translations do not enter the Hermite sums.
fn hermite_controls(
    start: Vec2,
    end: Vec2,
    start_derivatives: &[Vec2],
    end_derivatives: &[Vec2],
    degree: usize,
    interval: f64,
) -> Result<Vec<Vec2>> {
    let m = (degree - 1) / 2;
    if start_derivatives.len() != m || end_derivatives.len() != m {
        return bad("Hermite derivative rows do not match the degree");
    }

    let mut controls = vec![Vec2::ZERO; degree + 1];
    let Some(first) = controls.first_mut() else {
        return bad("Hermite span has no controls");
    };
    *first = start;
    let Some(last) = controls.get_mut(degree) else {
        return bad("Hermite span has no final control");
    };
    *last = end;

    for order in 1..=m {
        let Some(derivative) = start_derivatives.get(order - 1).copied() else {
            return bad("Hermite start derivative is missing");
        };
        let mut value = divided(
            derivative * crate::math::det::powi(interval, order as i32),
            falling_factorial(degree, order),
        );
        for index in 0..order {
            let Some(control) = controls.get(index).copied() else {
                return bad("Hermite start controls are incomplete");
            };
            let sign = if ((order - index) & 1) == 0 {
                1.0
            } else {
                -1.0
            };
            value -= control * (sign * binomial(order, index));
        }
        let Some(control) = controls.get_mut(order) else {
            return bad("Hermite start control is missing");
        };
        *control = value;
    }

    for order in 1..=m {
        let Some(derivative) = end_derivatives.get(order - 1).copied() else {
            return bad("Hermite end derivative is missing");
        };
        let mut value = divided(
            derivative * crate::math::det::powi(interval, order as i32),
            falling_factorial(degree, order),
        );
        for index in 0..order {
            let Some(control) = controls.get(degree - index).copied() else {
                return bad("Hermite end controls are incomplete");
            };
            let sign = if (index & 1) == 0 { 1.0 } else { -1.0 };
            value -= control * (sign * binomial(order, index));
        }
        if (order & 1) == 0 {
            let Some(control) = controls.get_mut(degree - order) else {
                return bad("Hermite end control is missing");
            };
            *control = value;
        } else {
            let Some(control) = controls.get_mut(degree - order) else {
                return bad("Hermite end control is missing");
            };
            *control = -value;
        }
    }

    if controls.iter().any(|point| !bounded(*point)) {
        return bad("Hermite controls are outside the supported range");
    }
    Ok(controls)
}

/// Endpoint derivatives of the framed Bezier, in the input frame and stored parameter interval.
fn framed_global_endpoint_derivative(
    span: &FramedBezier,
    degree: usize,
    order: usize,
    at_end: bool,
    interval: f64,
) -> Result<Vec2> {
    let derivative =
        endpoint_derivative_in_parameter(&span.controls, degree, order, at_end, interval)?
            * span.scale;
    if !bounded(derivative) {
        return bad("global Bernstein derivative is outside the supported range");
    }
    Ok(derivative)
}

/// Shared origin for the fit-point chain, chosen at the centre of its coordinate bounds.
fn fit_point_frame_origin(points: &[Vec2]) -> Result<Vec2> {
    let Some(first) = points.first().copied() else {
        return bad("fit-point spline has no points for its local frame");
    };
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for point in points.iter().copied().skip(1) {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    Ok(Vec2::new(
        min_x * 0.5 + max_x * 0.5,
        min_y * 0.5 + max_y * 0.5,
    ))
}

/// Convert span-local Bezier controls back to absolute coordinates, keeping each fit point exact.
/// Rounding at this representation boundary can change derivatives reconstructed from adjacent
/// spans; sharing derivatives before this conversion does not certify continuity afterward.
fn absolute_span_controls(
    span: &FramedBezier,
    chain_origin: Vec2,
    start: Vec2,
    end: Vec2,
) -> Result<Vec<Vec2>> {
    let mut controls: Vec<Vec2> = span
        .controls
        .iter()
        .map(|control| chain_origin + (span.origin + *control * span.scale))
        .collect();
    let Some(first) = controls.first_mut() else {
        return bad("Hermite span has no first control");
    };
    *first = start;
    let Some(last) = controls.last_mut() else {
        return bad("Hermite span has no final control");
    };
    *last = end;
    if controls.iter().any(|control| !bounded(*control)) {
        return bad("Hermite controls are outside the supported range");
    }
    Ok(controls)
}

/// Derivative of a Bernstein span at its start or end.
fn endpoint_derivative(
    controls: &[Vec2],
    degree: usize,
    order: usize,
    at_end: bool,
) -> Result<Vec2> {
    if controls.len() != degree + 1 || order > degree {
        return bad("Bernstein derivative order or control count is invalid");
    }
    let mut difference = Vec2::ZERO;
    for index in 0..=order {
        let control_index = if at_end { degree - index } else { index };
        let Some(control) = controls.get(control_index).copied() else {
            return bad("Bernstein endpoint control is missing");
        };
        let sign = if at_end {
            if (index & 1) == 0 {
                1.0
            } else {
                -1.0
            }
        } else if ((order - index) & 1) == 0 {
            1.0
        } else {
            -1.0
        };
        difference += control * (sign * binomial(order, index));
    }
    let derivative = difference * falling_factorial(degree, order);
    if !finite(derivative) {
        return bad("Bernstein endpoint derivative is outside the numeric range");
    }
    Ok(derivative)
}

fn endpoint_derivative_in_parameter(
    controls: &[Vec2],
    degree: usize,
    order: usize,
    at_end: bool,
    interval: f64,
) -> Result<Vec2> {
    let divisor = crate::math::det::powi(interval, order as i32);
    // Vec2's `/` treats a divisor small relative to either component as zero and returns the
    // numerator unchanged. Global derivatives must scale both components even when h^order is
    // tiny compared with the local derivative.
    let value = divided(
        endpoint_derivative(controls, degree, order, at_end)?,
        divisor,
    );
    if !finite(value) {
        return bad("global Bernstein derivative is outside the supported range");
    }
    Ok(value)
}

#[cfg(test)]
fn global_endpoint_derivative(
    controls: &[Vec2],
    degree: usize,
    order: usize,
    at_end: bool,
    interval: f64,
) -> Result<Vec2> {
    let value = endpoint_derivative_in_parameter(controls, degree, order, at_end, interval)?;
    if !bounded(value) {
        return bad("global Bernstein derivative is outside the supported range");
    }
    Ok(value)
}

fn handle_derivative(point: Vec2, tip: Vec2, order: usize, at_final_point: bool) -> Result<Vec2> {
    let offset = if at_final_point && (order & 1) != 0 {
        point - tip
    } else {
        tip - point
    };
    Ok(offset * derivative_handle_divisor(order)?)
}

fn derivative_handle_tip(
    point: Vec2,
    derivative: Vec2,
    order: usize,
    at_final_point: bool,
) -> Result<Vec2> {
    let offset = divided(derivative, derivative_handle_divisor(order)?);
    Ok(if at_final_point && (order & 1) != 0 {
        point - offset
    } else {
        point + offset
    })
}

/// Default dense derivative-handle tips for fit-point splines.
///
/// The first derivative follows the chord-parameter natural fit tangent, represented by one third
/// of that tangent. Higher derivatives start at zero, so their tips lie at their fit points. At
/// the final fit point, odd derivative orders use the opposite tip direction; even orders do not.
pub fn default_fit_point_spline_handle_tips(
    points: &[Vec2],
    degree: usize,
) -> Result<Vec<Vec<Vec2>>> {
    let m = degree_order(degree)?;
    validate_points(points)?;
    let spans = super::fit_projection::natural_spans(points)?;
    if spans.len() != points.len() - 1 {
        return bad("natural tangent data does not match fit points");
    }

    let mut rows = Vec::new();
    reserve_exact(&mut rows, points.len())?;
    for (index, point) in points.iter().copied().enumerate() {
        let at_final = index + 1 == points.len();
        let span_index = if at_final {
            index.saturating_sub(1)
        } else {
            if points.get(index + 1).is_none() {
                return bad("natural endpoint tangent has no adjacent fit point");
            }
            index
        };
        let Some(span) = spans.get(span_index) else {
            return bad("natural tangent span is missing");
        };
        let local_derivative = if at_final { span.3 } else { span.2 };
        if !finite(local_derivative) {
            return bad("natural tangent is outside the numeric range");
        }
        let tangent_tip = derivative_handle_tip(point, local_derivative, 1, at_final)?;
        if !bounded(tangent_tip) {
            return bad("natural tangent handle is outside the supported range");
        }
        let mut row = Vec::new();
        reserve_exact(&mut row, m)?;
        row.resize(m, point);
        let Some(first) = row.first_mut() else {
            return bad("fit-point spline has no tangent handle slot");
        };
        *first = tangent_tip;
        rows.push(row);
    }
    Ok(rows)
}

/// Build exact Bernstein spans from dense derivative-handle tips.
///
/// Each span uses its stored parameter interval, or a unit interval if no parameters are
/// supplied. At an interior fit point, when continuity is above the polynomial's base
/// continuity, the highest derivative slots are solved so adjacent spans match through
/// the requested order. The returned handle rows contain the resolved tips.
pub fn fit_point_spline_beziers_with_parameters(
    points: &[Vec2],
    handle_tips: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    parameters: &[f64],
) -> Result<(BezierChain, BezierChain)> {
    let m = degree_order(degree)?;
    validate_points(points)?;
    let intervals = validate_parameters(points, parameters)?;
    if !(m..=degree - 1).contains(&continuity) {
        return bad("fit-point spline continuity is outside the supported range");
    }
    if handle_tips.len() != points.len()
        || handle_tips
            .iter()
            .any(|row| row.len() != m || row.iter().any(|tip| !bounded(*tip)))
    {
        return bad("derivative handle rows do not match the fit points and degree");
    }

    // Remove the chain's absolute translation before the continuity equations combine endpoint
    // coordinates. Handle offsets are translation invariant, so derive those directly from the
    // stored point/tip pairs before moving the fit points into this shared frame.
    let chain_origin = fit_point_frame_origin(points)?;
    let local_points: Vec<Vec2> = points.iter().map(|point| *point - chain_origin).collect();
    let hidden_count = continuity - m;
    let hidden_orders: Vec<usize> = (0..hidden_count).map(|index| m - index).collect();
    let mut derivatives = Vec::with_capacity(points.len());
    for (point_index, (point, row)) in points.iter().copied().zip(handle_tips).enumerate() {
        let at_endpoint = point_index == 0 || point_index + 1 == points.len();
        let at_final = point_index + 1 == points.len();
        let mut values = Vec::with_capacity(m);
        for order in 1..=m {
            let Some(tip) = row.get(order - 1).copied() else {
                return bad("derivative handle slot is missing");
            };
            let hidden = !at_endpoint && hidden_orders.contains(&order);
            values.push(if hidden {
                Vec2::ZERO
            } else {
                handle_derivative(point, tip, order, at_final)?
            });
        }
        derivatives.push(values);
    }

    if hidden_count > 0 && points.len() > 2 {
        let (lower, diagonal, upper) =
            continuity_blocks(degree, continuity, &hidden_orders, &intervals)?;
        let right_hand_side = continuity_right_hand_side(
            &local_points,
            &derivatives,
            degree,
            continuity,
            &intervals,
        )?;
        let solved =
            solve_block_tridiagonal(&lower, &diagonal, &upper, &right_hand_side, hidden_count)?;
        for (block_index, values) in solved.iter().enumerate() {
            let point_index = block_index + 1;
            let Some(row) = derivatives.get_mut(point_index) else {
                return bad("continuity solve returned an unknown fit point");
            };
            for (slot, order) in hidden_orders.iter().copied().enumerate() {
                let Some(value) = values.get(slot).copied() else {
                    return bad("continuity solve returned an incomplete derivative row");
                };
                let Some(target) = row.get_mut(order - 1) else {
                    return bad("continuity solve returned an invalid derivative order");
                };
                *target = value;
            }
        }
    }

    let mut resolved_tips = handle_tips.to_vec();
    for (point_index, row) in derivatives.iter().enumerate() {
        let at_final = point_index + 1 == points.len();
        for order in 1..=m {
            let Some(derivative) = row.get(order - 1).copied() else {
                return bad("resolved derivative row is incomplete");
            };
            let endpoint_higher_derivative = (point_index == 0 || at_final) && order > 1;
            let solver_owned = point_index > 0 && !at_final && hidden_orders.contains(&order);
            if !endpoint_higher_derivative && !solver_owned {
                continue;
            }
            let local_point = local_points.get(point_index).copied().ok_or_else(|| {
                SolidError::invalid_input(
                    OP,
                    "fit point is missing while resolving a derivative handle",
                )
            })?;
            let local_tip = derivative_handle_tip(local_point, derivative, order, at_final)?;
            let tip = chain_origin + local_tip;
            if !bounded(tip) {
                return bad("resolved derivative handle is outside the supported range");
            }
            let Some(row) = resolved_tips.get_mut(point_index) else {
                return bad("resolved derivative row is missing");
            };
            let Some(target) = row.get_mut(order - 1) else {
                return bad("resolved derivative slot is missing");
            };
            *target = tip;
        }
    }

    let mut spans = Vec::with_capacity(points.len() - 1);
    for index in 0..points.len() - 1 {
        let Some(start) = local_points.get(index).copied() else {
            return bad("fit-point span start is missing");
        };
        let Some(end) = local_points.get(index + 1).copied() else {
            return bad("fit-point span end is missing");
        };
        let Some(start_derivatives) = derivatives.get(index) else {
            return bad("fit-point span start derivatives are missing");
        };
        let Some(end_derivatives) = derivatives.get(index + 1) else {
            return bad("fit-point span end derivatives are missing");
        };
        let Some(interval) = intervals.get(index).copied() else {
            return bad("fit-point span interval is missing");
        };
        let framed = hermite_controls_in_span_frame(
            start,
            end,
            start_derivatives,
            end_derivatives,
            degree,
            interval,
        )?;
        let world_start = points
            .get(index)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "fit-point span start is missing"))?;
        let world_end = points
            .get(index + 1)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "fit-point span end is missing"))?;
        spans.push(absolute_span_controls(
            &framed,
            chain_origin,
            world_start,
            world_end,
        )?);
    }
    Ok((spans, resolved_tips))
}

/// Choose higher-order derivative handles that satisfy the requested continuity while changing
/// the old higher-order handles by the smallest coordinate-wise L1 amount. Fit points and first
/// derivatives stay fixed. Each handle offset coordinate is bounded to twenty times the largest
/// absolute offset coordinate across the existing handles.
pub fn fit_point_spline_min_l1_handles(
    points: &[Vec2],
    old_handle_tips: &[Vec<Vec2>],
    seeded_handle_tips: &[Vec<Vec2>],
    locked_higher_handles: &[Vec<bool>],
    degree: usize,
    continuity: usize,
    parameters: &[f64],
) -> Result<Vec<Vec<Vec2>>> {
    let m = degree_order(degree)?;
    validate_points(points)?;
    let intervals = validate_parameters(points, parameters)?;
    if !(m..=degree - 1).contains(&continuity) {
        return bad("fit-point spline continuity is outside the supported range");
    }
    let Some(old_order) = old_handle_tips.first().map(Vec::len) else {
        return bad("old fit-point derivative rows are missing");
    };
    if old_order >= m
        || old_handle_tips.len() != points.len()
        || old_handle_tips
            .iter()
            .any(|row| row.len() != old_order || row.iter().any(|tip| !bounded(*tip)))
        || seeded_handle_tips.len() != points.len()
        || seeded_handle_tips
            .iter()
            .any(|row| row.len() != m || row.iter().any(|tip| !bounded(*tip)))
        || locked_higher_handles.len() != points.len()
        || locked_higher_handles.iter().any(|row| row.len() != m)
    {
        return bad("fit-point derivative rows do not match the old and new degrees");
    }

    let mut largest_old_coordinate: f64 = 0.0;
    for (point, row) in points.iter().zip(old_handle_tips) {
        for tip in row {
            largest_old_coordinate = largest_old_coordinate
                .max((tip.x - point.x).abs())
                .max((tip.y - point.y).abs());
        }
    }
    if !largest_old_coordinate.is_finite() {
        return bad("old fit-point derivative handles are outside the numeric range");
    }
    let scale = if largest_old_coordinate > 0.0 {
        largest_old_coordinate
    } else {
        1.0
    };
    let variable_count = points
        .len()
        .checked_mul(m.saturating_sub(1))
        .ok_or_else(|| {
            SolidError::invalid_input(OP, "fit-point derivative handle count overflow")
        })?;
    if variable_count == 0 {
        return Ok(seeded_handle_tips.to_vec());
    }

    let mut derivatives = Vec::with_capacity(points.len());
    for (point_index, (point, row)) in points.iter().copied().zip(seeded_handle_tips).enumerate() {
        let at_final = point_index + 1 == points.len();
        let mut values = Vec::with_capacity(m);
        for order in 1..=m {
            let tip = row.get(order - 1).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "fit-point derivative slot is missing")
            })?;
            values.push(if order == 1 {
                handle_derivative(point, tip, order, at_final)?
            } else {
                Vec2::ZERO
            });
        }
        derivatives.push(values);
    }

    let chain_origin = fit_point_frame_origin(points)?;
    let local_points: Vec<Vec2> = points.iter().map(|point| *point - chain_origin).collect();
    let continuity_orders: Vec<usize> = (m + 1..=continuity).collect();
    let equation_count = points
        .len()
        .saturating_sub(2)
        .saturating_mul(continuity_orders.len());
    let mut matrix = vec![vec![0.0; variable_count]; equation_count];
    let mut right_hand_side = vec![[0.0; 2]; equation_count];

    if equation_count > 0 {
        let mut base_left = vec![vec![Vec2::ZERO; continuity_orders.len()]; intervals.len()];
        let mut base_right = vec![vec![Vec2::ZERO; continuity_orders.len()]; intervals.len()];
        let mut basis_start_at_start =
            vec![vec![vec![0.0; continuity_orders.len()]; m.saturating_sub(1)]; intervals.len()];
        let mut basis_start_at_end =
            vec![vec![vec![0.0; continuity_orders.len()]; m.saturating_sub(1)]; intervals.len()];
        let mut basis_end_at_start =
            vec![vec![vec![0.0; continuity_orders.len()]; m.saturating_sub(1)]; intervals.len()];
        let mut basis_end_at_end =
            vec![vec![vec![0.0; continuity_orders.len()]; m.saturating_sub(1)]; intervals.len()];
        for span_index in 0..intervals.len() {
            let start = local_points
                .get(span_index)
                .copied()
                .ok_or_else(|| SolidError::invalid_input(OP, "fit-point span start is missing"))?;
            let end_index = span_index + 1;
            let end = local_points
                .get(end_index)
                .copied()
                .ok_or_else(|| SolidError::invalid_input(OP, "fit-point span end is missing"))?;
            let start_derivatives = derivatives.get(span_index).ok_or_else(|| {
                SolidError::invalid_input(OP, "fit-point span start derivatives are missing")
            })?;
            let end_derivatives = derivatives.get(end_index).ok_or_else(|| {
                SolidError::invalid_input(OP, "fit-point span end derivatives are missing")
            })?;
            let interval = intervals.get(span_index).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "fit-point span interval is missing")
            })?;
            let base_controls = hermite_controls_in_span_frame(
                start,
                end,
                start_derivatives,
                end_derivatives,
                degree,
                interval,
            )?;
            for (q_index, order) in continuity_orders.iter().copied().enumerate() {
                *fit_point_matrix_entry_mut(&mut base_left, span_index, q_index)? =
                    framed_global_endpoint_derivative(
                        &base_controls,
                        degree,
                        order,
                        false,
                        interval,
                    )?;
                *fit_point_matrix_entry_mut(&mut base_right, span_index, q_index)? =
                    framed_global_endpoint_derivative(
                        &base_controls,
                        degree,
                        order,
                        true,
                        interval,
                    )?;
            }
            for slot in 1..m {
                let order = slot + 1;
                let divisor = derivative_handle_divisor(order)?;
                let start_basis = Vec2::new(scale * divisor, 0.0);
                let mut start_values = vec![Vec2::ZERO; m];
                let Some(value) = start_values.get_mut(slot) else {
                    return bad("fit-point derivative slot is missing");
                };
                *value = start_basis;
                let start_controls = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &start_values,
                    &vec![Vec2::ZERO; m],
                    degree,
                    interval,
                )?;
                for (q_index, derivative_order) in continuity_orders.iter().copied().enumerate() {
                    *fit_point_tensor_entry_mut(
                        &mut basis_start_at_start,
                        span_index,
                        slot - 1,
                        q_index,
                    )? = framed_global_endpoint_derivative(
                        &start_controls,
                        degree,
                        derivative_order,
                        false,
                        interval,
                    )?
                    .x;
                    *fit_point_tensor_entry_mut(
                        &mut basis_start_at_end,
                        span_index,
                        slot - 1,
                        q_index,
                    )? = framed_global_endpoint_derivative(
                        &start_controls,
                        degree,
                        derivative_order,
                        true,
                        interval,
                    )?
                    .x;
                }

                let end_sign = if end_index + 1 == points.len() && order % 2 == 1 {
                    -1.0
                } else {
                    1.0
                };
                let mut end_values = vec![Vec2::ZERO; m];
                let Some(value) = end_values.get_mut(slot) else {
                    return bad("fit-point derivative slot is missing");
                };
                *value = Vec2::new(scale * divisor * end_sign, 0.0);
                let end_controls = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &vec![Vec2::ZERO; m],
                    &end_values,
                    degree,
                    interval,
                )?;
                for (q_index, derivative_order) in continuity_orders.iter().copied().enumerate() {
                    *fit_point_tensor_entry_mut(
                        &mut basis_end_at_start,
                        span_index,
                        slot - 1,
                        q_index,
                    )? = framed_global_endpoint_derivative(
                        &end_controls,
                        degree,
                        derivative_order,
                        false,
                        interval,
                    )?
                    .x;
                    *fit_point_tensor_entry_mut(
                        &mut basis_end_at_end,
                        span_index,
                        slot - 1,
                        q_index,
                    )? = framed_global_endpoint_derivative(
                        &end_controls,
                        degree,
                        derivative_order,
                        true,
                        interval,
                    )?
                    .x;
                }
            }
        }

        for joint_index in 1..points.len() - 1 {
            let previous_span = joint_index - 1;
            let next_span = joint_index;
            for (q_index, _) in continuity_orders.iter().enumerate() {
                let equation = (joint_index - 1) * continuity_orders.len() + q_index;
                let left = base_right
                    .get(previous_span)
                    .and_then(|row| row.get(q_index))
                    .copied()
                    .ok_or_else(|| {
                        SolidError::invalid_input(
                            OP,
                            "fit-point left continuity derivative is missing",
                        )
                    })?;
                let right = base_left
                    .get(next_span)
                    .and_then(|row| row.get(q_index))
                    .copied()
                    .ok_or_else(|| {
                        SolidError::invalid_input(
                            OP,
                            "fit-point right continuity derivative is missing",
                        )
                    })?;
                let rhs = right_hand_side.get_mut(equation).ok_or_else(|| {
                    SolidError::invalid_input(OP, "fit-point continuity right-hand side is missing")
                })?;
                *rhs = [right.x - left.x, right.y - left.y];
                for slot in 1..m {
                    let previous_start_coefficient = fit_point_tensor_value(
                        &basis_start_at_end,
                        previous_span,
                        slot - 1,
                        q_index,
                    )?;
                    let previous_end_coefficient = fit_point_tensor_value(
                        &basis_end_at_end,
                        previous_span,
                        slot - 1,
                        q_index,
                    )?;
                    let next_start_coefficient = fit_point_tensor_value(
                        &basis_start_at_start,
                        next_span,
                        slot - 1,
                        q_index,
                    )?;
                    let next_end_coefficient =
                        fit_point_tensor_value(&basis_end_at_start, next_span, slot - 1, q_index)?;
                    let left_variable = (joint_index - 1) * (m - 1) + slot - 1;
                    let joint_variable = joint_index * (m - 1) + slot - 1;
                    let next_variable = (joint_index + 1) * (m - 1) + slot - 1;
                    *fit_point_matrix_entry_mut(&mut matrix, equation, left_variable)? +=
                        previous_start_coefficient;
                    *fit_point_matrix_entry_mut(&mut matrix, equation, joint_variable)? +=
                        previous_end_coefficient - next_start_coefficient;
                    *fit_point_matrix_entry_mut(&mut matrix, equation, next_variable)? -=
                        next_end_coefficient;
                }
            }
        }
    }

    let mut normalized_matrix = Vec::with_capacity(equation_count);
    let mut normalized_rhs_x = Vec::with_capacity(equation_count);
    let mut normalized_rhs_y = Vec::with_capacity(equation_count);
    for (row, rhs) in matrix.iter().zip(right_hand_side) {
        let norm = row
            .iter()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let [rhs_x, rhs_y] = rhs;
        if norm == 0.0 {
            if rhs_x.abs().max(rhs_y.abs()) > 1e-10 {
                return bad("the requested spline continuity cannot be met with bounded handles");
            }
            continue;
        }
        let mut normalized = Vec::with_capacity(row.len());
        for value in row {
            normalized.push(*value / norm);
        }
        let x = rhs_x / norm;
        let y = rhs_y / norm;
        if normalized.iter().any(|value| !value.is_finite()) || !x.is_finite() || !y.is_finite() {
            return bad("the continuity handle system is outside the numeric range");
        }
        normalized_matrix.push(normalized);
        normalized_rhs_x.push(x);
        normalized_rhs_y.push(y);
    }

    let mut x_bounds = Vec::with_capacity(variable_count);
    let mut y_bounds = Vec::with_capacity(variable_count);
    let mut old_targets = Vec::new();
    let mut seed_targets = Vec::with_capacity(variable_count);
    for (row_index, ((fit, seed_row), locked_row)) in points
        .iter()
        .copied()
        .zip(seeded_handle_tips)
        .zip(locked_higher_handles)
        .enumerate()
    {
        let old_row = old_handle_tips.get(row_index).ok_or_else(|| {
            SolidError::invalid_input(OP, "old fit-point derivative row is missing")
        })?;
        for (slot, seed) in seed_row.iter().copied().enumerate().skip(1) {
            let variable = row_index * (m - 1) + slot - 1;
            let seed_offset = (seed - fit) / scale;
            if !finite(seed_offset) {
                return bad("a seeded derivative handle is outside the numeric range");
            }
            seed_targets.push(seed_offset);
            let was_existing = slot < old_order;
            let target = if was_existing {
                let old_tip = old_row.get(slot).copied().ok_or_else(|| {
                    SolidError::invalid_input(OP, "old fit-point derivative slot is missing")
                })?;
                Some((old_tip - fit) / scale)
            } else {
                None
            };
            if let Some(target) = target {
                if !finite(target) {
                    return bad("an old derivative handle is outside the numeric range");
                }
                old_targets.push((variable, target));
            }
            let locked = locked_row.get(slot).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "fit-point handle lock row is incomplete")
            })?;
            let value = if locked {
                target.ok_or_else(|| {
                    SolidError::invalid_input(OP, "a new derivative handle cannot be locked")
                })?
            } else {
                Vec2::ZERO
            };
            if locked {
                x_bounds.push((value.x, value.x));
                y_bounds.push((value.y, value.y));
            } else {
                let limit = 20.0 * largest_old_coordinate / scale;
                x_bounds.push((-limit, limit));
                y_bounds.push((-limit, limit));
            }
        }
    }

    let solved_x = solve_handle_axis_l1(
        &normalized_matrix,
        &normalized_rhs_x,
        &x_bounds,
        &old_targets,
        &seed_targets,
        0,
    )?;
    let solved_y = solve_handle_axis_l1(
        &normalized_matrix,
        &normalized_rhs_y,
        &y_bounds,
        &old_targets,
        &seed_targets,
        1,
    )?;

    let mut resolved = seeded_handle_tips.to_vec();
    for (row_index, (fit, row)) in points.iter().copied().zip(&mut resolved).enumerate() {
        for (slot, tip) in row.iter_mut().enumerate().skip(1) {
            let variable = row_index * (m - 1) + slot - 1;
            let x = solved_x.get(variable).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "optimized x handle coordinate is missing")
            })?;
            let y = solved_y.get(variable).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "optimized y handle coordinate is missing")
            })?;
            let offset = Vec2::new(x * scale, y * scale);
            if !finite(offset)
                || offset.x.abs() > 20.0 * largest_old_coordinate + 256.0 * f64::EPSILON * scale
                || offset.y.abs() > 20.0 * largest_old_coordinate + 256.0 * f64::EPSILON * scale
            {
                return bad("the optimized derivative handle exceeds its coordinate bound");
            }
            *tip = fit + offset;
            if !bounded(*tip) {
                return bad("the optimized derivative handle is outside the supported range");
            }
        }
    }

    let (_, fitted_tips) = fit_point_spline_beziers_with_parameters(
        points, &resolved, degree, continuity, parameters,
    )?;
    let tolerance = scale * 2e-7
        + points.iter().fold(0.0_f64, |largest, point| {
            largest.max(point.x.abs()).max(point.y.abs())
        }) * 256.0
            * f64::EPSILON;
    let largest_resolved_mismatch = resolved
        .iter()
        .zip(&fitted_tips)
        .flat_map(|(expected, actual)| {
            expected
                .iter()
                .zip(actual)
                .map(|(expected, actual)| expected.distance(*actual))
        })
        .fold(0.0_f64, f64::max);
    if largest_resolved_mismatch > tolerance {
        return bad("the optimized handles do not satisfy the requested spline continuity");
    }
    Ok(resolved)
}

fn solve_handle_axis_l1(
    equations: &[Vec<f64>],
    right_hand_side: &[f64],
    bounds: &[(f64, f64)],
    old_targets: &[(usize, Vec2)],
    seed_targets: &[Vec2],
    axis: usize,
) -> Result<Vec<f64>> {
    let first = solve_handle_axis_lp(
        equations,
        right_hand_side,
        bounds,
        old_targets,
        None,
        axis,
        seed_targets,
    )?;
    let second = solve_handle_axis_lp(
        equations,
        right_hand_side,
        bounds,
        old_targets,
        Some(first.1),
        axis,
        seed_targets,
    )?;
    Ok(second.0)
}

fn solve_handle_axis_lp(
    equations: &[Vec<f64>],
    right_hand_side: &[f64],
    bounds: &[(f64, f64)],
    old_targets: &[(usize, Vec2)],
    primary_limit: Option<f64>,
    axis: usize,
    seed_targets: &[Vec2],
) -> Result<(Vec<f64>, f64)> {
    if equations.len() != right_hand_side.len() || bounds.len() != seed_targets.len() {
        return bad("the continuity handle optimization system is incomplete");
    }
    let mut problem = Problem::new(OptimizationDirection::Minimize);
    let variables: Vec<Variable> = bounds
        .iter()
        .map(|&(min, max)| problem.add_var(0.0, (min, max)))
        .collect();
    for (equation, rhs) in equations.iter().zip(right_hand_side) {
        if equation.len() != variables.len() {
            return bad("the continuity handle equation has an invalid width");
        }
        problem.add_constraint(
            variables
                .iter()
                .copied()
                .zip(equation.iter().copied())
                .filter(|(_, coefficient)| *coefficient != 0.0),
            ComparisonOp::Eq,
            *rhs,
        );
    }

    let mut old_errors = Vec::with_capacity(old_targets.len());
    for &(index, target) in old_targets {
        let variable = variables
            .get(index)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "an old handle variable is missing"))?;
        let target = if axis == 0 { target.x } else { target.y };
        let error = problem.add_var(
            if primary_limit.is_none() { 1.0 } else { 0.0 },
            (0.0, f64::INFINITY),
        );
        problem.add_constraint([(variable, 1.0), (error, -1.0)], ComparisonOp::Le, target);
        problem.add_constraint([(variable, -1.0), (error, -1.0)], ComparisonOp::Le, -target);
        old_errors.push(error);
    }
    if let Some(limit) = primary_limit {
        if !old_errors.is_empty() {
            problem.add_constraint(
                old_errors.iter().copied().map(|variable| (variable, 1.0)),
                ComparisonOp::Le,
                limit + 1e-8,
            );
        }
        for (index, seed) in seed_targets.iter().enumerate() {
            let variable = variables.get(index).copied().ok_or_else(|| {
                SolidError::invalid_input(OP, "a seeded handle variable is missing")
            })?;
            let target = if axis == 0 { seed.x } else { seed.y };
            let error = problem.add_var(1.0, (0.0, f64::INFINITY));
            problem.add_constraint([(variable, 1.0), (error, -1.0)], ComparisonOp::Le, target);
            problem.add_constraint([(variable, -1.0), (error, -1.0)], ComparisonOp::Le, -target);
        }
    }

    let outcome = problem.solve().map_err(|_| {
        SolidError::invalid_input(OP, "the continuity-constrained handle optimization failed")
    })?;
    let solution = match outcome {
        SolveOutcome::Solution(solution) if solution.status() == SolutionStatus::Optimal => {
            solution
        }
        SolveOutcome::Solution(_) | SolveOutcome::Interrupted(_) => {
            return bad("the continuity-constrained handle optimization did not reach an optimum");
        }
    };
    let values = variables
        .iter()
        .map(|variable| solution.var_value(*variable))
        .collect();
    let objective = solution.objective();
    Ok((values, objective))
}

fn continuity_blocks(
    degree: usize,
    continuity: usize,
    hidden_orders: &[usize],
    intervals: &[f64],
) -> Result<(Vec<Block>, Vec<Block>, Vec<Block>)> {
    let m = (degree - 1) / 2;
    let joint_count = intervals.len().saturating_sub(1);
    let mut lower = vec![[[0.0; MAX_BLOCK]; MAX_BLOCK]; joint_count];
    let mut diagonal = vec![[[0.0; MAX_BLOCK]; MAX_BLOCK]; joint_count];
    let mut upper = vec![[[0.0; MAX_BLOCK]; MAX_BLOCK]; joint_count];
    let zeros = vec![Vec2::ZERO; m];

    for joint in 0..joint_count {
        let right_index = joint
            .checked_add(1)
            .ok_or_else(|| SolidError::invalid_input(OP, "continuity interval index overflow"))?;
        let Some(left_interval) = intervals.get(joint).copied() else {
            return bad("continuity system left interval is missing");
        };
        let Some(right_interval) = intervals.get(right_index).copied() else {
            return bad("continuity system right interval is missing");
        };
        for order in m + 1..=continuity {
            let equation = order - m - 1;
            for (slot, derivative_order) in hidden_orders.iter().copied().enumerate() {
                let mut basis = vec![Vec2::ZERO; m];
                let Some(value) = basis.get_mut(derivative_order - 1) else {
                    return bad("continuity system derivative order is invalid");
                };
                *value = Vec2::new(1.0, 0.0);

                let previous_span = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &basis,
                    &zeros,
                    degree,
                    left_interval,
                )?;
                let previous_response = framed_global_endpoint_derivative(
                    &previous_span,
                    degree,
                    order,
                    true,
                    left_interval,
                )?
                .x;

                let left_span = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &zeros,
                    &basis,
                    degree,
                    left_interval,
                )?;
                let left_response = framed_global_endpoint_derivative(
                    &left_span,
                    degree,
                    order,
                    true,
                    left_interval,
                )?
                .x;
                let right_span = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &basis,
                    &zeros,
                    degree,
                    right_interval,
                )?;
                let right_response = framed_global_endpoint_derivative(
                    &right_span,
                    degree,
                    order,
                    false,
                    right_interval,
                )?
                .x;

                let next_span = hermite_controls_in_span_frame(
                    Vec2::ZERO,
                    Vec2::ZERO,
                    &zeros,
                    &basis,
                    degree,
                    right_interval,
                )?;
                let next_response = framed_global_endpoint_derivative(
                    &next_span,
                    degree,
                    order,
                    false,
                    right_interval,
                )?
                .x;

                let Some(target) = lower
                    .get_mut(joint)
                    .and_then(|block| block.get_mut(equation))
                    .and_then(|row| row.get_mut(slot))
                else {
                    return bad("continuity system lower block is missing");
                };
                *target = previous_response;
                let Some(target) = diagonal
                    .get_mut(joint)
                    .and_then(|block| block.get_mut(equation))
                    .and_then(|row| row.get_mut(slot))
                else {
                    return bad("continuity system diagonal block is missing");
                };
                *target = left_response - right_response;
                let Some(target) = upper
                    .get_mut(joint)
                    .and_then(|block| block.get_mut(equation))
                    .and_then(|row| row.get_mut(slot))
                else {
                    return bad("continuity system upper block is missing");
                };
                *target = -next_response;
            }
        }
    }
    Ok((lower, diagonal, upper))
}

fn continuity_right_hand_side(
    points: &[Vec2],
    derivatives: &[Vec<Vec2>],
    degree: usize,
    continuity: usize,
    intervals: &[f64],
) -> Result<Vec<VectorBlock>> {
    let m = (degree - 1) / 2;
    let size = continuity - m;
    let mut rhs = vec![[Vec2::ZERO; MAX_BLOCK]; points.len().saturating_sub(2)];
    for point_index in 1..points.len() - 1 {
        let Some(left_start) = points.get(point_index - 1).copied() else {
            return bad("continuity system left point is missing");
        };
        let Some(joint) = points.get(point_index).copied() else {
            return bad("continuity system joint is missing");
        };
        let Some(right_end) = points.get(point_index + 1).copied() else {
            return bad("continuity system right point is missing");
        };
        let Some(left_start_derivatives) = derivatives.get(point_index - 1) else {
            return bad("continuity system left derivatives are missing");
        };
        let Some(joint_derivatives) = derivatives.get(point_index) else {
            return bad("continuity system joint derivatives are missing");
        };
        let Some(right_end_derivatives) = derivatives.get(point_index + 1) else {
            return bad("continuity system right derivatives are missing");
        };
        let Some(left_interval) = intervals.get(point_index - 1).copied() else {
            return bad("continuity system left interval is missing");
        };
        let Some(right_interval) = intervals.get(point_index).copied() else {
            return bad("continuity system right interval is missing");
        };
        let left = hermite_controls_in_span_frame(
            left_start,
            joint,
            left_start_derivatives,
            joint_derivatives,
            degree,
            left_interval,
        )?;
        let right = hermite_controls_in_span_frame(
            joint,
            right_end,
            joint_derivatives,
            right_end_derivatives,
            degree,
            right_interval,
        )?;
        let Some(row) = rhs.get_mut(point_index - 1) else {
            return bad("continuity system row is missing");
        };
        for order in m + 1..=continuity {
            let equation = order - m - 1;
            let left_value =
                framed_global_endpoint_derivative(&left, degree, order, true, left_interval)?;
            let right_value =
                framed_global_endpoint_derivative(&right, degree, order, false, right_interval)?;
            let Some(value) = row.get_mut(equation).filter(|_| equation < size) else {
                return bad("continuity system row has an invalid order");
            };
            *value = right_value - left_value;
        }
    }
    Ok(rhs)
}

fn matrix_product(left: &Block, right: &Block, size: usize) -> Result<Block> {
    let mut product = [[0.0; MAX_BLOCK]; MAX_BLOCK];
    for (row_index, product_row) in product.iter_mut().take(size).enumerate() {
        let Some(left_row) = left.get(row_index) else {
            return bad("continuity system matrix row is missing");
        };
        for (column, target) in product_row.iter_mut().take(size).enumerate() {
            for (inner, left_value) in left_row.iter().copied().take(size).enumerate() {
                let Some(right_value) = right.get(inner).and_then(|row| row.get(column)) else {
                    return bad("continuity system matrix column is missing");
                };
                *target += left_value * *right_value;
            }
        }
    }
    Ok(product)
}

fn matrix_vector_product(matrix: &Block, vector: &VectorBlock, size: usize) -> Result<VectorBlock> {
    let mut product = [Vec2::ZERO; MAX_BLOCK];
    for (row_index, target) in product.iter_mut().take(size).enumerate() {
        let Some(matrix_row) = matrix.get(row_index) else {
            return bad("continuity system matrix row is missing");
        };
        for (column, coefficient) in matrix_row.iter().copied().take(size).enumerate() {
            let Some(value) = vector.get(column) else {
                return bad("continuity system vector entry is missing");
            };
            *target += *value * coefficient;
        }
    }
    Ok(product)
}

/// Solve a matrix of at most four rows against one or more right-hand sides.
fn solve_small(
    mut matrix: Block,
    mut rhs: Block,
    size: usize,
    rhs_columns: usize,
) -> Result<Block> {
    if size == 0 || size > MAX_BLOCK || rhs_columns > MAX_BLOCK {
        return bad("continuity system block has invalid dimensions");
    }
    let mut row_scales = [0.0; MAX_BLOCK];
    for (row_index, matrix_row) in matrix.iter().take(size).enumerate() {
        let mut scale: f64 = 0.0;
        for value in matrix_row.iter().take(size) {
            if !value.is_finite() {
                return bad("continuity system matrix is outside the numeric range");
            }
            scale = scale.max(value.abs());
        }
        if !scale.is_finite() {
            return bad("continuity system matrix is outside the numeric range");
        }
        if scale == 0.0 {
            return singular(0.0);
        }
        let Some(target) = row_scales.get_mut(row_index) else {
            return bad("continuity system row scale is missing");
        };
        *target = scale;
    }
    for rhs_row in rhs.iter().take(size) {
        for value in rhs_row.iter().take(rhs_columns) {
            if !value.is_finite() {
                return bad("continuity system right-hand side is outside the numeric range");
            }
        }
    }

    for column in 0..size {
        let mut pivot_row = column;
        let mut best_ratio = 0.0;
        for (row_index, matrix_row) in matrix.iter().enumerate().take(size).skip(column) {
            let Some(value) = matrix_row.get(column) else {
                return bad("continuity system pivot column is missing");
            };
            let Some(scale) = row_scales.get(row_index) else {
                return bad("continuity system pivot scale is missing");
            };
            let ratio = value.abs() / scale;
            if ratio > best_ratio {
                best_ratio = ratio;
                pivot_row = row_index;
            }
        }
        if !best_ratio.is_finite() {
            return bad("continuity system pivot is outside the numeric range");
        }
        if best_ratio <= PIVOT_TOLERANCE {
            return singular(best_ratio);
        }
        if pivot_row != column {
            matrix.swap(pivot_row, column);
            rhs.swap(pivot_row, column);
            row_scales.swap(pivot_row, column);
        }
        let Some(pivot_values) = matrix.get(column).copied() else {
            return bad("continuity system pivot row is missing");
        };
        let Some(rhs_pivot_values) = rhs.get(column).copied() else {
            return bad("continuity system pivot right-hand side is missing");
        };
        let Some(pivot) = pivot_values.get(column).copied() else {
            return bad("continuity system pivot is missing");
        };
        if !pivot.is_finite() || pivot == 0.0 {
            return singular(pivot.abs());
        }
        for (row_index, matrix_row) in matrix.iter_mut().enumerate().take(size).skip(column + 1) {
            let Some(entry) = matrix_row.get(column).copied() else {
                return bad("continuity system elimination entry is missing");
            };
            let factor = entry / pivot;
            if !factor.is_finite() {
                return bad("continuity system elimination is outside the numeric range");
            }
            let Some(pivot_entry) = matrix_row.get_mut(column) else {
                return bad("continuity system elimination entry is missing");
            };
            *pivot_entry = 0.0;
            for (next_column, target) in matrix_row
                .iter_mut()
                .enumerate()
                .take(size)
                .skip(column + 1)
            {
                let Some(pivot_value) = pivot_values.get(next_column) else {
                    return bad("continuity system pivot row is incomplete");
                };
                *target -= factor * *pivot_value;
                if !target.is_finite() {
                    return bad("continuity system elimination is outside the numeric range");
                }
            }
            let Some(rhs_row) = rhs.get_mut(row_index) else {
                return bad("continuity system right-hand-side row is missing");
            };
            for (rhs_column, target) in rhs_row.iter_mut().enumerate().take(rhs_columns) {
                let Some(pivot_value) = rhs_pivot_values.get(rhs_column) else {
                    return bad("continuity system pivot right-hand side is incomplete");
                };
                *target -= factor * *pivot_value;
                if !target.is_finite() {
                    return bad("continuity system elimination is outside the numeric range");
                }
            }
        }
    }

    let mut solution = [[0.0; MAX_BLOCK]; MAX_BLOCK];
    let Some(first_rhs_row) = rhs.first() else {
        return bad("continuity system has no right-hand side");
    };
    for (rhs_column, _) in first_rhs_row.iter().take(rhs_columns).enumerate() {
        for (row_index, matrix_row) in matrix.iter().take(size).enumerate().rev() {
            let Some(rhs_row) = rhs.get(row_index) else {
                return bad("continuity system right-hand-side row is missing");
            };
            let Some(mut value) = rhs_row.get(rhs_column).copied() else {
                return bad("continuity system right-hand-side value is missing");
            };
            for (column, coefficient) in
                matrix_row.iter().enumerate().take(size).skip(row_index + 1)
            {
                let Some(solution_value) = solution
                    .get(column)
                    .and_then(|row| row.get(rhs_column))
                    .copied()
                else {
                    return bad("continuity system solution entry is missing");
                };
                value -= coefficient * solution_value;
            }
            let Some(pivot) = matrix_row.get(row_index).copied() else {
                return bad("continuity system pivot is missing");
            };
            if !pivot.is_finite() || pivot == 0.0 {
                return singular(pivot.abs());
            }
            let result = value / pivot;
            if !result.is_finite() {
                return bad("continuity solution is outside the numeric range");
            }
            let Some(target) = solution
                .get_mut(row_index)
                .and_then(|row| row.get_mut(rhs_column))
            else {
                return bad("continuity system solution entry is missing");
            };
            *target = result;
        }
    }
    Ok(solution)
}

fn solve_block_tridiagonal(
    lower: &[Block],
    diagonal: &[Block],
    upper: &[Block],
    rhs: &[VectorBlock],
    size: usize,
) -> Result<Vec<VectorBlock>> {
    if rhs.is_empty() {
        return Ok(Vec::new());
    }
    if size == 0
        || size > MAX_BLOCK
        || lower.len() != rhs.len()
        || diagonal.len() != rhs.len()
        || upper.len() != rhs.len()
    {
        return bad("continuity system block has invalid dimensions");
    }

    let mut upper_reduced = Vec::with_capacity(rhs.len());
    let mut rhs_reduced = Vec::with_capacity(rhs.len());
    for (index, source) in rhs.iter().enumerate() {
        let Some(diagonal_block) = diagonal.get(index).copied() else {
            return bad("continuity system diagonal block is missing");
        };
        let mut matrix = diagonal_block;
        let mut vector = *source;
        if index > 0 {
            let Some(lower_block) = lower.get(index) else {
                return bad("continuity system lower block is missing");
            };
            let Some(previous_upper) = upper_reduced.get(index - 1) else {
                return bad("continuity system reduction is incomplete");
            };
            let correction = matrix_product(lower_block, previous_upper, size)?;
            let Some(previous_rhs) = rhs_reduced.get(index - 1) else {
                return bad("continuity system right-hand-side reduction is incomplete");
            };
            let rhs_correction = matrix_vector_product(lower_block, previous_rhs, size)?;
            for (row_index, (vector_value, correction_value)) in vector
                .iter_mut()
                .zip(rhs_correction.iter())
                .take(size)
                .enumerate()
            {
                *vector_value -= *correction_value;
                let (Some(matrix_row), Some(correction_row)) =
                    (matrix.get_mut(row_index), correction.get(row_index))
                else {
                    return bad("continuity system matrix row is missing");
                };
                for (column, value) in matrix_row.iter_mut().take(size).enumerate() {
                    let Some(correction_value) = correction_row.get(column) else {
                        return bad("continuity system matrix column is missing");
                    };
                    *value -= *correction_value;
                }
            }
        }

        let reduced_upper = if index + 1 < rhs.len() {
            let Some(upper_block) = upper.get(index).copied() else {
                return bad("continuity system upper block is missing");
            };
            solve_small(matrix, upper_block, size, size)?
        } else {
            [[0.0; MAX_BLOCK]; MAX_BLOCK]
        };
        let mut vector_rhs = [[0.0; MAX_BLOCK]; MAX_BLOCK];
        for (row_index, value) in vector.iter().copied().take(size).enumerate() {
            let Some(rhs_row) = vector_rhs.get_mut(row_index) else {
                return bad("continuity system right-hand-side row is missing");
            };
            for (target, component) in rhs_row.iter_mut().take(2).zip([value.x, value.y]) {
                *target = component;
            }
        }
        let solved_rhs = solve_small(matrix, vector_rhs, size, 2)?;
        let mut reduced_vector = [Vec2::ZERO; MAX_BLOCK];
        for (row_index, target) in reduced_vector.iter_mut().take(size).enumerate() {
            let Some(row) = solved_rhs.get(row_index) else {
                return bad("continuity system right-hand-side row is missing");
            };
            let (Some(x), Some(y)) = (row.first(), row.get(1)) else {
                return bad("continuity system right-hand-side components are missing");
            };
            *target = Vec2::new(*x, *y);
        }
        upper_reduced.push(reduced_upper);
        rhs_reduced.push(reduced_vector);
    }

    let mut solution = vec![[Vec2::ZERO; MAX_BLOCK]; rhs.len()];
    let Some(last_rhs) = rhs_reduced.last().copied() else {
        return bad("continuity system has no final row");
    };
    let Some(last_solution) = solution.last_mut() else {
        return bad("continuity system has no final solution row");
    };
    *last_solution = last_rhs;
    let mut next_solution = last_rhs;
    let preceding_rows = solution.len().saturating_sub(1);
    for (index, current) in solution.iter_mut().take(preceding_rows).enumerate().rev() {
        let Some(reduced) = rhs_reduced.get(index) else {
            return bad("continuity right-hand side is incomplete");
        };
        let Some(coefficient) = upper_reduced.get(index) else {
            return bad("continuity upper block is incomplete");
        };
        let product = matrix_vector_product(coefficient, &next_solution, size)?;
        for (slot, target) in current.iter_mut().take(size).enumerate() {
            let (Some(reduced_value), Some(product_value)) = (reduced.get(slot), product.get(slot))
            else {
                return bad("continuity solution row is incomplete");
            };
            *target = *reduced_value - *product_value;
            if !finite(*target) {
                return bad("continuity solution is outside the numeric range");
            }
        }
        next_solution = *current;
    }
    Ok(solution)
}

#[cfg(test)]
mod tests {
    use super::{
        endpoint_derivative, fit_point_spline_beziers_with_parameters,
        fit_point_spline_min_l1_handles, global_endpoint_derivative, handle_derivative,
        max_component,
    };
    use crate::math::Vec2;

    fn reconstructed_endpoint_derivatives(
        controls: &[Vec2],
        at_end: bool,
        interval: f64,
    ) -> (Vec2, Vec2) {
        let (first_difference, second_difference) = if at_end {
            (
                controls[3] - controls[2],
                controls[3] - controls[2] * 2.0 + controls[1],
            )
        } else {
            (
                controls[1] - controls[0],
                controls[2] - controls[1] * 2.0 + controls[0],
            )
        };
        (
            first_difference * (3.0 / interval),
            second_difference * (6.0 / (interval * interval)),
        )
    }

    #[test]
    fn a_small_first_interval_cannot_hide_an_out_of_range_global_acceleration() {
        let points = [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)];
        let tips = [
            vec![points[0]],
            vec![Vec2::new(4.0 / 3.0, 0.0)],
            vec![points[2]],
        ];
        let parameters = [0.0, 1e-6, 1.0];

        // With a zero first tangent and a unit tangent at the joint, the first cubic's local
        // second derivative is about -6. Dividing by the stored interval squared gives a true
        // global derivative outside the supported range. Vector `/` used to leave -6 unchanged,
        // so the fitter accepted a spline whose two spans were not C2 in the stored parameter.
        let controls = [
            Vec2::ZERO,
            Vec2::ZERO,
            Vec2::new(1.0, 0.0),
            Vec2::new(1.0, 0.0),
        ];
        let local = endpoint_derivative(&controls, 3, 2, true).unwrap();
        assert!((local.x + 6.0).abs() < 1e-12);
        assert!(global_endpoint_derivative(&controls, 3, 2, true, parameters[1]).is_err());

        assert!(
            fit_point_spline_beziers_with_parameters(&points, &tips, 3, 2, &parameters).is_err(),
            "the fitter must not accept an inconsistent C2 solution when its true global derivative is unrepresentable"
        );
    }

    #[test]
    fn degree_increase_optimizes_higher_handles_inside_the_bound_and_keeps_tangents() {
        let points = [
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 2.0),
            Vec2::new(2.0, -1.0),
            Vec2::new(4.0, 1.0),
        ];
        let old_tips: Vec<Vec<Vec2>> = points
            .iter()
            .enumerate()
            .map(|(index, point)| {
                vec![
                    *point + Vec2::new(0.2 + index as f64 * 0.03, -0.1),
                    *point + Vec2::new(4.0 - index as f64 * 0.5, 3.0 + index as f64 * 0.2),
                    *point + Vec2::new(-5.0 + index as f64 * 0.3, 7.0 - index as f64 * 0.4),
                ]
            })
            .collect();
        let mut seeded: Vec<Vec<Vec2>> = old_tips
            .iter()
            .zip(points)
            .map(|(row, point)| vec![row[0], row[1], row[2], point])
            .collect();
        let locked = vec![vec![false; 4]; points.len()];
        let first =
            fit_point_spline_min_l1_handles(&points, &old_tips, &seeded, &locked, 9, 7, &[])
                .unwrap();
        let largest_old_coordinate = old_tips
            .iter()
            .zip(points)
            .flat_map(|(row, point)| {
                row.iter()
                    .map(move |tip| (tip.x - point.x).abs().max((tip.y - point.y).abs()))
            })
            .fold(0.0_f64, f64::max);
        for (point_index, row) in first.iter().enumerate() {
            assert_eq!(
                row[0], old_tips[point_index][0],
                "degree changes preserve the tangent tip"
            );
            for tip in row {
                assert!(
                    (tip.x - points[point_index].x).abs() <= 20.0 * largest_old_coordinate + 1e-10
                );
                assert!(
                    (tip.y - points[point_index].y).abs() <= 20.0 * largest_old_coordinate + 1e-10
                );
            }
        }
        let (_, resolved) =
            fit_point_spline_beziers_with_parameters(&points, &first, 9, 7, &[]).unwrap();
        for (actual, expected) in resolved.iter().flatten().zip(first.iter().flatten()) {
            assert!(actual.distance(*expected) < 1e-6);
        }

        for (index, point) in points.iter().copied().enumerate() {
            seeded[index][3] = point + Vec2::new(0.1 * (index as f64 + 1.0), -0.08);
        }
        let second =
            fit_point_spline_min_l1_handles(&points, &old_tips, &seeded, &locked, 9, 7, &[])
                .unwrap();
        let old_l1 = |tips: &[Vec<Vec2>]| {
            tips.iter()
                .zip(&old_tips)
                .flat_map(|(actual, old)| actual.iter().skip(1).zip(old.iter().skip(1)))
                .map(|(actual, old)| (actual.x - old.x).abs() + (actual.y - old.y).abs())
                .sum::<f64>()
        };
        assert!(
            old_l1(&first) > 1e-5,
            "the test data requires changing existing higher-order handles"
        );
        assert!(
            (old_l1(&first) - old_l1(&second)).abs() < 1e-6,
            "new-handle tie breaking does not worsen the old-handle L1 optimum"
        );
    }

    #[test]
    fn translated_uneven_intervals_reconstruct_c2_derivatives_within_storage_roundoff() {
        let points = [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(2.0, 0.0)];
        let tips: Vec<Vec<Vec2>> = points.iter().map(|point| vec![*point]).collect();
        let parameters = [0.0, 1e-4, 1.0001];
        let (local_spans, local_tips) =
            fit_point_spline_beziers_with_parameters(&points, &tips, 3, 2, &parameters).unwrap();

        let translation = Vec2::new(1e8, 1e8);
        let moved_points: Vec<Vec2> = points.iter().map(|point| *point + translation).collect();
        let moved_tips: Vec<Vec<Vec2>> = moved_points.iter().map(|point| vec![*point]).collect();
        let (moved_spans, moved_resolved_tips) =
            fit_point_spline_beziers_with_parameters(&moved_points, &moved_tips, 3, 2, &parameters)
                .unwrap();

        // For two unit chords with zero endpoint tangents, matching
        // -6/h0^2 + 4D/h0 to 6/h1^2 - 4D/h1 gives the shared interior tangent `D`.
        let h0 = parameters[1] - parameters[0];
        let h1 = parameters[2] - parameters[1];
        let expected_tangent = (6.0 / (h0 * h0) + 6.0 / (h1 * h1)) / (4.0 / h0 + 4.0 / h1);
        let expected_acceleration = -6.0 / (h0 * h0) + 4.0 * expected_tangent / h0;
        let local_tangent = handle_derivative(points[1], local_tips[1][0], 1, false).unwrap();
        let moved_tangent =
            handle_derivative(moved_points[1], moved_resolved_tips[1][0], 1, false).unwrap();
        let solve_roundoff = 256.0 * f64::EPSILON * expected_tangent.abs();
        assert!((local_tangent.x - expected_tangent).abs() <= solve_roundoff);
        assert!(
            (moved_tangent.x - expected_tangent).abs()
                <= 12.0 * f64::EPSILON * max_component(moved_resolved_tips[1][0])
        );

        let local_left = reconstructed_endpoint_derivatives(&local_spans[0], true, h0);
        let local_right = reconstructed_endpoint_derivatives(&local_spans[1], false, h1);
        let local_scale = local_spans
            .iter()
            .flatten()
            .map(|point| max_component(*point))
            .fold(1.0, f64::max);
        let local_ulp = f64::EPSILON * local_scale;
        let expected_acceleration_roundoff = 512.0
            * f64::EPSILON
            * (6.0 / (h0 * h0)
                + 4.0 * expected_tangent.abs() / h0
                + 6.0 / (h1 * h1)
                + 4.0 * expected_tangent.abs() / h1);
        let local_left_roundoff = 24.0 * local_ulp / (h0 * h0) + expected_acceleration_roundoff;
        let local_right_roundoff = 24.0 * local_ulp / (h1 * h1) + expected_acceleration_roundoff;
        assert!((local_left.0.x - expected_tangent).abs() <= 6.0 * local_ulp / h0 + solve_roundoff);
        assert!(
            (local_right.0.x - expected_tangent).abs() <= 6.0 * local_ulp / h1 + solve_roundoff
        );
        assert!((local_left.1.x - expected_acceleration).abs() <= local_left_roundoff);
        assert!((local_right.1.x - expected_acceleration).abs() <= local_right_roundoff);

        let moved_left = reconstructed_endpoint_derivatives(&moved_spans[0], true, h0);
        let moved_right = reconstructed_endpoint_derivatives(&moved_spans[1], false, h1);
        let world_scale = moved_spans
            .iter()
            .flatten()
            .map(|point| max_component(*point))
            .fold(1.0, f64::max);
        let world_ulp = f64::EPSILON * world_scale;
        let left_tangent_roundoff = 6.0 * world_ulp / h0;
        let right_tangent_roundoff = 6.0 * world_ulp / h1;
        let left_acceleration_roundoff = 24.0 * world_ulp / (h0 * h0);
        let right_acceleration_roundoff = 24.0 * world_ulp / (h1 * h1);

        assert!(
            max_component(moved_left.0 - local_left.0) <= left_tangent_roundoff + solve_roundoff
        );
        assert!(
            max_component(moved_right.0 - local_right.0) <= right_tangent_roundoff + solve_roundoff
        );
        assert!(
            max_component(moved_left.1 - local_left.1)
                <= left_acceleration_roundoff + local_left_roundoff
        );
        assert!(
            max_component(moved_right.1 - local_right.1)
                <= right_acceleration_roundoff + local_right_roundoff
        );
        assert!(
            max_component(moved_left.1 - moved_right.1)
                <= left_acceleration_roundoff
                    + right_acceleration_roundoff
                    + expected_acceleration_roundoff,
            "translated cubic joint second derivatives differ beyond control-storage rounding: left {:?}, right {:?}",
            moved_left.1,
            moved_right.1,
        );
    }
}
