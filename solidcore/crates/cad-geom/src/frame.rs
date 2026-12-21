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
/// the rotation taking `a` to `b` (`u + k × u + k × (k × u) / (1 + a · b)` with `k = a × b`,
/// and `1 + a · b` as `|k|² / (1 - a · b)` past a quarter turn), then takes the part perpendicular
/// to `b` and makes it unit.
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
    // 1 + a · b, written as |a × b|² / (1 - a · b) when the turn is past a quarter (equal for unit
    // tangents, as |a × b|² = 1 - (a · b)²), so a tangent just short of reversing does not lose k
    // to cancellation and the turn stays a rotation to rounding, as in [`z_frame`].
    let k = if along < 0.0 {
        length_squared(axis) / (1.0 - along)
    } else {
        1.0 + along
    };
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

/// Why [`z_frame`] has no frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZFrameRefused {
    /// `z` is zero or not finite.
    NoZ,
    /// The `x` given is zero or not finite.
    NoX,
    /// The `x` given lies along `z` (its part across `z` is not above [`DIRECTION_EPS`] of its
    /// length).
    XAlongZ,
}

/// The proper frame `[x, y, z]` of something placed with its +z along `z` (any finite non-zero
/// length). With `x`, it is turned about `z` so that its x is `x`'s part across `z`. With none,
/// it is the shortest turn taking +Z to `z` (`k = Z × z`, `R = I + [k]× + [k]×² / (1 + Z · z)`),
/// and a half turn about +X when `z` is within `1e-12` of -Z.
///
/// # Errors
///
/// [`ZFrameRefused`] for a `z` or `x` with no direction, or an `x` along `z`.
pub fn z_frame(z: [f64; 3], x: Option<[f64; 3]>) -> Result<[[f64; 3]; 3], ZFrameRefused> {
    let (_, z) = length_and_unit(z).ok_or(ZFrameRefused::NoZ)?;
    if let Some(x) = x {
        let (_, x) = length_and_unit(x).ok_or(ZFrameRefused::NoX)?;
        let x = unit(sub(x, scaled(z, dot(x, z)))).ok_or(ZFrameRefused::XAlongZ)?;
        return Ok([x, cross(z, x), z]);
    }
    let [a, b, c] = z;
    // 1 + c, written as (a² + b²) / (1 - c) on the lower half (equal for a unit z), so a z just
    // off -Z does not lose k to cancellation and the frame stays orthonormal to rounding.
    let k = if c < 0.0 {
        (a * a + b * b) / (1.0 - c)
    } else {
        1.0 + c
    };
    if k <= 1e-12 {
        return Ok([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
    }
    Ok([
        [1.0 - a * a / k, -a * b / k, -a],
        [-a * b / k, 1.0 - b * b / k, -b],
        z,
    ])
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_z_frame_is_proper_takes_the_shortest_turn_and_keeps_a_given_x() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        // Already +Z, a quarter turn onto +X, a half turn onto -Z, and an oblique axis.
        assert_eq!(
            z_frame([0.0, 0.0, 2.0], None).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        );
        assert_eq!(
            z_frame([3.0, 0.0, 0.0], None).unwrap(),
            [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
        );
        assert_eq!(
            z_frame([0.0, 0.0, -1.0], None).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]
        );
        let oblique = z_frame([1.0, 1.0, 1.0], None).unwrap();
        assert!(proper_axes(oblique, 1e-12));
        // The shortest turn leaves Z × z where it is.
        let k = unit(cross([0.0, 0.0, 1.0], oblique[2])).unwrap();
        let turned =
            [0, 1, 2].map(|i| oblique[0][i] * k[0] + oblique[1][i] * k[1] + oblique[2][i] * k[2]);
        assert!(
            (0..3).all(|i| (turned[i] - k[i]).abs() < 1e-12),
            "{turned:?}"
        );
        // Just off -Z (2e-6 rad on x, 3e-6 rad on y), where 1 + c would cancel: still proper,
        // and its z is the z given.
        for z in [[2e-6, 0.0, -1.0], [0.0, 3e-6, -1.0]] {
            let near = z_frame(z, None).unwrap();
            assert!(proper_axes(near, 1e-12), "{z:?}: {near:?}");
            let (_, unit_z) = length_and_unit(z).unwrap();
            assert!(
                (0..3).all(|i| (near[2][i] - unit_z[i]).abs() < 1e-15),
                "{z:?}: {near:?}"
            );
        }
        // A given x: its part across z.
        let given = z_frame([0.0, 0.0, 1.0], Some([1.0, 1.0, 5.0])).unwrap();
        assert!(proper_axes(given, 1e-12));
        assert!(
            (given[0][0] - s).abs() < 1e-12
                && (given[0][1] - s).abs() < 1e-12
                && given[0][2] == 0.0
        );
        assert_eq!(z_frame([0.0; 3], None), Err(ZFrameRefused::NoZ));
        assert_eq!(z_frame([f64::NAN, 0.0, 1.0], None), Err(ZFrameRefused::NoZ));
        assert_eq!(
            z_frame([0.0, 0.0, 1.0], Some([0.0; 3])),
            Err(ZFrameRefused::NoX)
        );
        assert_eq!(
            z_frame([0.0, 0.0, 1.0], Some([0.0, 0.0, -3.0])),
            Err(ZFrameRefused::XAlongZ)
        );
    }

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

    #[test]
    fn transport_just_short_of_reversing_is_the_exact_turn() {
        // a = +Z turned by pi - eps about +Y onto b = (sin eps, 0, -cos eps). The turn takes
        // +X to (cos(pi - eps), 0, -sin(pi - eps)) = (b_z, 0, -b_x) and leaves +Y, so u = (X + Y)
        // / sqrt 2 goes to ((b_z, 0, -b_x) + Y) / sqrt 2, written from b's own components. With
        // 1 + a · b ~ eps² / 2 down to 1e-10, that sum keeps only ~6 digits and the old form was
        // off by up to ~1e-6; the |a × b|² / (1 - a · b) form keeps it to rounding.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let u = [s, s, 0.0];
        let mut worst = 0.0_f64;
        for i in 0..200 {
            let eps = 1.5e-5 + f64::from(i) * 1.3e-7;
            let b = unit([det::sin(eps), 0.0, -det::cos(eps)]).unwrap();
            assert!(dot([0.0, 0.0, 1.0], b) >= -1.0 + 1e-10, "{eps}");
            let carried = transport(u, [0.0, 0.0, 1.0], b).unwrap();
            let expected = unit([s * b[2], s, -s * b[0]]).unwrap();
            worst = worst.max(length(sub(carried, expected)));
            assert!(dot(carried, b).abs() < 1e-15, "{eps}: {carried:?}");
        }
        assert!(worst < 1e-12, "worst {worst:e}");
    }
}
