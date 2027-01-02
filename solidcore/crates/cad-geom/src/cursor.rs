//! Planar motion of a weighted point in a constrained system.
use crate::det::DetMath;
use crate::vec_geom::Vec2Geom;
use cad_values::Vec2;

/// The second weight component multiplies a 90-degree rotation of the endpoint.
pub fn weighted(v: Vec2, w: Vec2) -> Vec2 {
    if w.y == 0.0 {
        v * w.x
    } else {
        Vec2::new(v.x * w.x - v.y * w.y, v.y * w.x + v.x * w.y)
    }
}

/// Project a displacement onto the weighted point coordinates in `axes`.
/// Each index names the first of two consecutive coordinates.
pub fn cursor_direction(v: &[f64], axes: &[(usize, Vec2)]) -> Vec2 {
    axes.iter().fold(Vec2::ZERO, |at, (i, w)| {
        at + weighted(
            Vec2::new(
                v.get(*i).copied().unwrap_or(0.0),
                v.get(i.saturating_add(1)).copied().unwrap_or(0.0),
            ),
            *w,
        )
    })
}

/// Least-squares step in an orthonormal basis `z` toward a planar target.
/// Ignore the minor axis when the projected motion is effectively rank one.
pub fn target_step(z: &[Vec<f64>], axes: &[(usize, Vec2)], error: Vec2) -> Vec<f64> {
    let mut a = 0.0;
    let mut b = 0.0;
    let mut c = 0.0;
    for q in z {
        let Vec2 { x, y } = cursor_direction(q, axes);
        a += x * x;
        b += x * y;
        c += y * y;
    }
    let high = 0.5 * (a + c + (a - c).det_hypot(2.0 * b));
    let low = if high > 0.0 {
        (a * c - b * b).max(0.0) / high
    } else {
        0.0
    };
    let axis = if a >= c {
        Vec2::new(high - c, b)
    } else {
        Vec2::new(b, high - a)
    }
    .normalized()
    .unwrap_or(if a >= c { Vec2::X } else { Vec2::Y });
    let other = Vec2::new(-axis.y, axis.x);
    let mut u = if high > 1e-12 {
        axis * (axis.dot(error) / high)
    } else {
        Vec2::ZERO
    };
    if low > high * 1e-8 {
        u += other * (other.dot(error) / low);
    }
    let mut step = vec![0.0; z.first().map_or(0, Vec::len)];
    for q in z {
        let d = cursor_direction(q, axes).dot(u);
        for (x, v) in step.iter_mut().zip(q) {
            *x += d * v;
        }
    }
    step
}

/// Is the projection stationary along a tangent that moves the point?
pub fn stationary(
    tangent: &[f64],
    step: &[f64],
    axes: &[(usize, Vec2)],
    minimum_gain: f64,
) -> bool {
    cursor_direction(tangent, axes).len2() > 1e-12
        && cursor_direction(step, axes).len2() <= minimum_gain
}

/// Limit the predictor so the change of a segment vector stays within
/// `fraction` of its length. Common translation leaves the scale unchanged.
pub fn limit_scale(
    scale: f64,
    segment: Vec2,
    start_delta: Vec2,
    end_delta: Vec2,
    fraction: f64,
) -> f64 {
    let change = (end_delta - start_delta).len();
    if change > 0.0 {
        scale.min(fraction * segment.len() / change)
    } else {
        scale
    }
}

/// Whether the segment stays above its length floor, allowing an already
/// shorter segment to grow. A vector change beyond `fraction` of the old
/// length may skip a collapse entirely, so return no verdict for such steps.
pub fn above_floor(before: Vec2, after: Vec2, fraction: f64, floor: f64) -> Option<bool> {
    let length = before.len();
    (after.dist(before) <= fraction * length).then(|| after.len() >= length.min(floor))
}
