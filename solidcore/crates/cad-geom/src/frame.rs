//! Proper orthonormal frames from a first axis and a second direction, the check that three
//! axes form one, the parallel transport of a perpendicular from one tangent to the next, and
//! the rotation-minimising frames along a polyline, on plain `[x, y, z]` numbers. The arithmetic
//! is solidcore's (`geom::affine_fit`, `geom::form_pipe::sweep`) operation for operation, and
//! those modules call these, so the two give the same bits.

use crate::det;
use crate::vector::{add, cross, dot, length, length_and_unit, length_squared, scaled, sub};

/// A direction whose length is not above this has no direction for [`frame`].
pub const DIRECTION_EPS: f64 = 1e-9;

fn finite(v: [f64; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

/// `v` over its length, when that length is finite and above [`DIRECTION_EPS`].
fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = length(v);
    (len > DIRECTION_EPS && len.is_finite()).then(|| [v[0] / len, v[1] / len, v[2] / len])
}

/// Whether `x`, `y` and `z` are a proper (right-handed) orthonormal frame to within `tolerance`:
/// each finite and of squared length within `tolerance` of 1, each pair's dot product within
/// `tolerance` of 0 and `(x × y) · z` at least `1 - tolerance`. `tolerance` must be finite and in
/// `[0, 1)`.
#[must_use]
pub fn proper_axes([x, y, z]: [[f64; 3]; 3], tolerance: f64) -> bool {
    tolerance.is_finite()
        && (0.0..1.0).contains(&tolerance)
        && [x, y, z]
            .iter()
            .all(|&v| finite(v) && (length_squared(v) - 1.0).abs() <= tolerance)
        && dot(x, y).abs() <= tolerance
        && dot(y, z).abs() <= tolerance
        && dot(z, x).abs() <= tolerance
        && dot(cross(x, y), z) >= 1.0 - tolerance
}

/// The proper frame `[x, y, z]` whose `x` is along `x` and whose xy-plane holds `xy`; `None`
/// when `x`, or `x × xy`, has no direction.
#[must_use]
pub fn frame(x: [f64; 3], xy: [f64; 3]) -> Option<[[f64; 3]; 3]> {
    let x = unit(x)?;
    let z = unit(cross(x, xy))?;
    Some([x, cross(z, x), z])
}

/// The unit axes and the major radius of the ellipse about `center` lying in the plane of
/// `normal`, its major axis running to `major_end`: `x` is the unit direction from `center` to
/// `major_end`, `y` is the unit `normal` crossed with `x`, and the radius is the distance to
/// `major_end`. `None` for a `major_end` on `center` or a `normal` with no length, or numbers
/// that are not finite.
#[must_use]
pub fn ellipse_axes(
    center: [f64; 3],
    major_end: [f64; 3],
    normal: [f64; 3],
) -> Option<([f64; 3], [f64; 3], f64)> {
    let (radius, x) = length_and_unit(sub(major_end, center))?;
    let (_, n) = length_and_unit(normal)?;
    Some((x, cross(n, x), radius))
}

/// Why [`transport`] gives no direction. Its words are the kernel's Form pipe words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportRefused {
    /// The next tangent turns back on the previous one.
    Reverses,
    /// The carried direction lies along the next tangent.
    LostPerpendicular,
}

impl std::fmt::Display for TransportRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Reverses => "pipe path reverses direction",
            Self::LostPerpendicular => "pipe frame lost a perpendicular direction",
        })
    }
}

impl std::error::Error for TransportRefused {}

/// Carries `u`, perpendicular to the unit tangent `a`, to the unit tangent `b`: it turns `u` by
/// the rotation taking `a` to `b` (`u + k × u + k × (k × u) / (1 + a · b)` with `k = a × b`),
/// then takes the part perpendicular to `b` and makes it unit.
///
/// # Errors
///
/// [`TransportRefused::Reverses`] when `a · b` is within `1e-10` of `-1`;
/// [`TransportRefused::LostPerpendicular`] when the result has no direction.
pub fn transport(u: [f64; 3], a: [f64; 3], b: [f64; 3]) -> Result<[f64; 3], TransportRefused> {
    let along = dot(a, b).clamp(-1.0, 1.0);
    if along < -1.0 + 1e-10 {
        return Err(TransportRefused::Reverses);
    }
    let axis = cross(a, b);
    let turned = cross(axis, cross(axis, u));
    let k = 1.0 + along;
    let rotated = add(
        add(u, cross(axis, u)),
        [turned[0] / k, turned[1] / k, turned[2] / k],
    );
    unit(sub(rotated, scaled(b, dot(rotated, b)))).ok_or(TransportRefused::LostPerpendicular)
}

/// The most points of a closed polyline that [`minimal_frames`] measures.
pub const MAX_CLOSED_POINTS: usize = 32_768;

/// Why [`minimal_frames`] gives no frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramesRefused {
    /// The polyline has no segment.
    Empty,
    /// Two neighbouring points are one.
    Repeated,
    /// The polyline turns straight back at a point.
    Reverses,
    /// The first tangent has no perpendicular.
    NoPerpendicular,
    /// A perpendicular could not be carried from one point to the next.
    Transport(TransportRefused),
    /// A closed polyline has fewer than two points or more than [`MAX_CLOSED_POINTS`].
    Samples,
    /// The length of a closed polyline is not finite.
    Length,
}

/// The rotation-minimising frame `[up, side, tangent]` at every point of the polyline `points`,
/// with `side = tangent × up`. A `closed` polyline has a segment from its last point back to
/// its first, which is not repeated.
///
/// The tangent at a point is the bisector of the directions of the two segments that meet
/// there, and at an end of an open polyline the direction of its one segment. The first `up` is
/// the first tangent crossed with X, or with Y where the tangent is near X, and each next one
/// is the one before carried by [`transport`]. Round a closed polyline the carried `up` comes
/// back turned about the first tangent: that angle is taken out again in proportion to the
/// length walked, so that the frames close.
///
/// # Errors
///
/// A [`FramesRefused`]: what the polyline lacks.
pub fn minimal_frames(
    points: &[[f64; 3]],
    closed: bool,
) -> Result<Vec<[[f64; 3]; 3]>, FramesRefused> {
    let count = if closed {
        points.len()
    } else {
        points.len().saturating_sub(1)
    };
    let segments = points.iter().zip(points.iter().cycle().skip(1));
    let directions = segments
        .take(count)
        .map(|(a, b)| unit(sub(*b, *a)).ok_or(FramesRefused::Repeated))
        .collect::<Result<Vec<_>, _>>()?;
    let first = *directions.first().ok_or(FramesRefused::Empty)?;
    let last = *directions.last().ok_or(FramesRefused::Empty)?;
    let bisect = |a, b| unit(add(a, b)).ok_or(FramesRefused::Reverses);
    let mut tangents = Vec::with_capacity(points.len());
    tangents.push(if closed { bisect(last, first)? } else { first });
    for (&a, &b) in directions.iter().zip(directions.iter().skip(1)) {
        tangents.push(bisect(a, b)?);
    }
    if !closed {
        tangents.push(last);
    }
    let start = *tangents.first().ok_or(FramesRefused::Empty)?;
    let axis = if start[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let mut up = unit(unit(cross(start, axis)).unwrap_or([0.0, 0.0, 1.0]))
        .ok_or(FramesRefused::NoPerpendicular)?;
    let mut out = Vec::with_capacity(points.len());
    let mut previous = start;
    for (index, tangent) in tangents.into_iter().enumerate() {
        if index > 0 {
            up = transport(up, previous, tangent).map_err(FramesRefused::Transport)?;
        }
        out.push([up, cross(tangent, up), tangent]);
        previous = tangent;
    }
    if closed {
        let arrived = transport(up, previous, start).map_err(FramesRefused::Transport)?;
        let first_up = out.first().ok_or(FramesRefused::Empty)?[0];
        let correction = det::atan2(dot(start, cross(arrived, first_up)), dot(arrived, first_up));
        let (first, last) = points
            .first()
            .zip(points.last())
            .ok_or(FramesRefused::Empty)?;
        if !(2..=MAX_CLOSED_POINTS).contains(&points.len()) {
            return Err(FramesRefused::Samples);
        }
        let steps = points.iter().zip(points.iter().skip(1));
        let open = steps.clone().map(|(a, b)| length(sub(*b, *a))).sum::<f64>();
        if !open.is_finite() {
            return Err(FramesRefused::Length);
        }
        let total = open + length(sub(*first, *last));
        let mut walked = 0.0;
        let distances = std::iter::once(0.0).chain(steps.map(|(a, b)| length(sub(*a, *b))));
        for (frame, distance) in out.iter_mut().zip(distances) {
            walked += distance;
            let angle = correction * walked / total;
            let [u, v, tangent] = *frame;
            let up = add(scaled(u, det::cos(angle)), scaled(v, det::sin(angle)));
            *frame = [up, cross(tangent, up), tangent];
        }
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_proper_and_keeps_its_first_axis() {
        let axes = frame([2.0, 0.0, 0.0], [1.0, 3.0, 0.0]).unwrap();
        assert_eq!(axes, [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        assert!(proper_axes(axes, 1e-12));
        assert!(!proper_axes([axes[1], axes[0], axes[2]], 1e-12));
        assert!(frame([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]).is_none());
        assert!(frame([1e-10, 0.0, 0.0], [0.0, 1.0, 0.0]).is_none());
        assert!(!proper_axes(axes, 1.0));
    }

    #[test]
    fn an_ellipse_has_its_major_direction_and_the_normal_crossed_with_it() {
        let (x, y, radius) =
            ellipse_axes([1.0, 2.0, 3.0], [1.0, 9.0, 3.0], [0.0, 0.0, 2.0]).unwrap();
        assert_eq!((x, y, radius), ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], 7.0));
        assert!(ellipse_axes([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], [0.0, 0.0, 1.0]).is_none());
        assert!(ellipse_axes([1.0, 2.0, 3.0], [1.0, 9.0, 3.0], [0.0; 3]).is_none());
    }

    #[test]
    fn transport_turns_a_perpendicular_with_its_tangent() {
        let x = transport([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]).unwrap();
        assert!(dot(x, [0.0, 0.0, -1.0]) > 1.0 - 1e-15);
        assert_eq!(
            transport([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
            Err(TransportRefused::Reverses)
        );
        assert_eq!(
            transport([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [0.0, 0.0, 1.0]),
            Err(TransportRefused::LostPerpendicular)
        );
    }
}
