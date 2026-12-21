use super::{bad, bounded, handle_derivative, reserve_exact, MAX_BLOCK};
use crate::math::Vec2;
use crate::Result;

/// Derivatives defined by a fit-point spline's handle tips, in increasing order.
///
/// A tip of order `k` stores the derivative divided by `3^k`. Odd-order tips at the final fit
/// point point outward, so their direction is reversed when recovering the curve derivative.
pub fn endpoint_derivatives_from_handle_tips(
    point: Vec2,
    handle_tips: &[Vec2],
    at_final_point: bool,
) -> Result<Vec<Vec2>> {
    if !bounded(point)
        || handle_tips.len() > MAX_BLOCK
        || handle_tips.iter().any(|tip| !bounded(*tip))
    {
        return bad("fit-point derivative handles are outside the supported range");
    }

    let mut derivatives = Vec::new();
    reserve_exact(&mut derivatives, handle_tips.len())?;
    for (index, tip) in handle_tips.iter().copied().enumerate() {
        let derivative = handle_derivative(point, tip, index + 1, at_final_point)?;
        if !bounded(derivative) {
            return bad("fit-point endpoint derivative is outside the supported range");
        }
        derivatives.push(derivative);
    }
    Ok(derivatives)
}

/// Curvature vector (towards the centre of curvature) from first and second derivatives.
#[must_use]
pub fn curvature_from_derivatives(tangent: Vec2, acceleration: Vec2) -> Option<Vec2> {
    if !finite(tangent) || !finite(acceleration) {
        return None;
    }
    let speed_squared = tangent.dot(tangent);
    if !speed_squared.is_finite() {
        return None;
    }
    if speed_squared <= 1e-24 {
        return Some(Vec2::ZERO);
    }

    let tangential_scale = tangent.dot(acceleration) / speed_squared;
    let normal_acceleration = acceleration - tangent * tangential_scale;
    let curvature = Vec2::new(
        normal_acceleration.x / speed_squared,
        normal_acceleration.y / speed_squared,
    );
    finite(curvature).then_some(curvature)
}

fn finite(point: Vec2) -> bool {
    point.x.is_finite() && point.y.is_finite()
}

#[cfg(test)]
mod tests {
    use super::{curvature_from_derivatives, endpoint_derivatives_from_handle_tips};
    use crate::math::Vec2;

    #[test]
    fn endpoint_derivatives_decode_first_and_second_order_handle_tips() {
        let point = Vec2::new(7.0, -4.0);
        let tangent = Vec2::new(6.0, 3.0);
        let acceleration = Vec2::new(-2.0, 8.0);
        let start_tips = [point + tangent / 3.0, point + acceleration / 9.0];
        let end_tips = [point - tangent / 3.0, point + acceleration / 9.0];

        let start = endpoint_derivatives_from_handle_tips(point, &start_tips, false).unwrap();
        let end = endpoint_derivatives_from_handle_tips(point, &end_tips, true).unwrap();

        assert!((start[0] - tangent).length() < 1e-14);
        assert!((start[1] - acceleration).length() < 1e-14);
        assert!((end[0] - tangent).length() < 1e-14);
        assert!((end[1] - acceleration).length() < 1e-14);
    }

    #[test]
    fn curvature_from_derivatives_ignores_tangential_acceleration() {
        let tangent = Vec2::new(6.0, 0.0);
        let curvature = curvature_from_derivatives(tangent, Vec2::new(3.0, 8.0)).unwrap();
        let with_more_tangential_acceleration =
            curvature_from_derivatives(tangent, Vec2::new(3003.0, 8.0)).unwrap();

        assert!((curvature - Vec2::new(0.0, 2.0 / 9.0)).length() < 1e-14);
        assert!((with_more_tangential_acceleration - curvature).length() < 1e-14);
    }
}
