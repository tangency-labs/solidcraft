//! The frame a profile wraps onto a cylindrical wall in, from a plane tangent to the wall.
//!
//! The wall's own normal points away from its axis outside (a convex wall) and towards it in a
//! bore. The wrapped profile's x then runs so that x, then the axis, turn about that normal: the
//! same handedness of a loop on either wall.

use crate::math::det;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// A unit vector along `a`, or `None` where it is zero or not finite.
fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = dot(a, a).sqrt();
    (n.is_finite() && n > 0.0).then(|| scale(a, 1.0 / n))
}

/// The directions at the line where a plane touches a cylindrical wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallFrame {
    /// From the axis to the line of contact.
    pub radial: [f64; 3],
    /// The direction a profile's x runs in on the wall: the axis crossed with `radial` outside,
    /// `radial` crossed with the axis in a bore.
    pub tangent: [f64; 3],
}

/// The frame of the plane with unit `normal`, through the point `w` from a point of the axis
/// (unit direction `axis`), on the wall of radius `radius`: `None` unless the plane is parallel
/// to the axis and `tol` (times ten) from touching the wall. An exterior wall needs the normal
/// pointing away from the axis; a bore takes either side.
#[must_use]
pub fn wall_frame(
    normal: [f64; 3],
    w: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    convex: bool,
    tol: f64,
) -> Option<WallFrame> {
    if dot(normal, axis).abs() > 1e-8 {
        return None;
    }
    let s = dot(w, normal);
    let radial = if convex {
        if (s - radius).abs() > tol * 10.0 {
            return None;
        }
        normal
    } else {
        if (s.abs() - radius).abs() > tol * 10.0 {
            return None;
        }
        scale(normal, if s < 0.0 { -1.0 } else { 1.0 })
    };
    let radial = unit(radial)?;
    let tangent = if convex {
        cross(axis, radial)
    } else {
        cross(radial, axis)
    };
    Some(WallFrame { radial, tangent })
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

/// The height of `p` above the point `o` along the unit direction `axis`.
#[must_use]
pub fn height_along(p: [f64; 3], o: [f64; 3], axis: [f64; 3]) -> f64 {
    dot(sub(p, o), axis)
}

/// The angle of `p` about the axis through `o` (unit direction `axis`), from `radial` towards
/// `tangent`, in (-pi, pi].
#[must_use]
pub fn angle_about(
    p: [f64; 3],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
) -> f64 {
    let w = sub(p, o);
    let w = sub(w, scale(axis, dot(w, axis)));
    det::atan2(dot(w, tangent), dot(w, radial))
}

/// The point `p` on the unrolled wall of radius `radius` about the axis through `o` (unit
/// direction `axis`): x the arc length from `radial` towards `tangent`, in `[0, 2 pi radius)`
/// ([`angle_about`]), y the height along the axis ([`height_along`]). `None` for a point within
/// `tol` of the axis, which has no angle.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guard
#[must_use]
pub fn unroll(
    p: [f64; 3],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
    radius: f64,
    tol: f64,
) -> Option<[f64; 2]> {
    let w = sub(p, o);
    let w = sub(w, scale(axis, dot(w, axis)));
    if !(det::hypot(dot(w, radial), dot(w, tangent)) > tol) {
        return None;
    }
    let mut angle = angle_about(p, o, axis, radial, tangent);
    if angle < 0.0 {
        angle += std::f64::consts::TAU;
    }
    if angle >= std::f64::consts::TAU {
        angle = 0.0;
    }
    Some([radius * angle, height_along(p, o, axis)])
}

/// Most steps of a lattice round a wall (the cells round it fit a `u32`, with room).
const MAX_ROUND_STEPS: f64 = 2_147_483_647.0;

/// The integer steps `[a, b]` with `a v1 + b v2 = (circumference, 0)`: how a lattice with the
/// steps `v1`, `v2` on the unrolled wall goes round it once. `Ok(None)` when no whole steps do,
/// to within `1e-9` of the circumference.
///
/// # Errors
/// In words, when the steps are parallel (or not finite).
pub fn closing_steps(
    v1: [f64; 2],
    v2: [f64; 2],
    circumference: f64,
) -> Result<Option<[i64; 2]>, &'static str> {
    let c = circumference;
    let cross = v1[0] * v2[1] - v1[1] * v2[0];
    if !(cross.is_finite() && cross != 0.0) {
        return Err("the lattice's steps are parallel");
    }
    let a = c * v2[1] / cross;
    let b = -c * v1[1] / cross;
    if a.is_finite() && b.is_finite() && a.abs() <= MAX_ROUND_STEPS && b.abs() <= MAX_ROUND_STEPS {
        let (ar, br) = (a.round(), b.round());
        let rx = ar * v1[0] + br * v2[0] - c;
        let ry = ar * v1[1] + br * v2[1];
        if (ar != 0.0 || br != 0.0) && det::hypot(rx, ry) <= 1e-9 * c {
            #[allow(clippy::cast_possible_truncation)]
            return Ok(Some([ar as i64, br as i64]));
        }
    }
    Ok(None)
}

/// The sign of a wall frame's tangent: `1.0` when it is `axis x radial` (right-handed about the
/// axis), `-1.0` when it is the other way.
///
/// # Errors
/// What is wrong with the frame, in words: `axis` and `radial` not unit and square to each other
/// (to 1e-6), or `tangent` not square to both.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guard
pub fn frame_sign(
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
) -> Result<f64, &'static str> {
    let is_unit = |v: [f64; 3]| (length(v) - 1.0).abs() <= 1e-6;
    if !(is_unit(axis) && is_unit(radial) && dot(axis, radial).abs() <= 1e-6) {
        return Err("the axis and the x direction must be unit and square to each other");
    }
    let along = dot(tangent, cross(axis, radial));
    if !((along.abs() - 1.0).abs() <= 1e-6) {
        return Err("the tangent must be square to the axis and the x direction");
    }
    Ok(along.signum())
}

/// The row-major placement that turns by `angle` (right-handed) about the line through `q` along
/// the unit `k`, then shifts by `shift` along `k`.
#[must_use]
pub fn turn_and_shift(q: [f64; 3], k: [f64; 3], angle: f64, shift: f64) -> [[f64; 4]; 4] {
    let [x, y, z] = k;
    let (s, c) = (det::sin(angle), det::cos(angle));
    let d = 1.0 - c;
    let rows = [
        [c + x * x * d, x * y * d - z * s, x * z * d + y * s],
        [y * x * d + z * s, c + y * y * d, y * z * d - x * s],
        [z * x * d - y * s, z * y * d + x * s, c + z * z * d],
    ];
    let turned = rows.map(|row| dot(row, q));
    let t = [
        q[0] - turned[0] + k[0] * shift,
        q[1] - turned[1] + k[1] * shift,
        q[2] - turned[2] + k[2] * shift,
    ];
    let [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]] = rows;
    [
        [a00, a01, a02, t[0]],
        [a10, a11, a12, t[1]],
        [a20, a21, a22, t[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

/// The box `[x0, y0, x1, y1]` of an outline that is one rectangle along the axes: at least four
/// lines (each `[start, end]`), each along x or y within `tol`, whose box has the area `area`.
/// `None` otherwise.
#[must_use]
pub fn box_of_lines(lines: &[[[f64; 2]; 2]], area: f64, tol: f64) -> Option<[f64; 4]> {
    if lines.len() < 4 {
        return None;
    }
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &[a, e] in lines {
        if !((a[0] - e[0]).abs() <= tol || (a[1] - e[1]).abs() <= tol) {
            return None;
        }
        let [x0, y0, x1, y1] = b;
        b = [
            x0.min(a[0]).min(e[0]),
            y0.min(a[1]).min(e[1]),
            x1.max(a[0]).max(e[0]),
            y1.max(a[1]).max(e[1]),
        ];
    }
    let [x0, y0, x1, y1] = b;
    let boxed = (x1 - x0) * (y1 - y0);
    (boxed.is_finite() && (boxed - area).abs() <= 1e-9 * boxed + tol * (x1 - x0 + y1 - y0))
        .then_some(b)
}

/// Whether the line from `a` to `b` runs along the direction `axis`, to `tol` (and a relative
/// 1e-7 of its length). An `axis` that is zero or not finite is no direction and is refused.
///
/// # Errors
/// When `axis` is zero or not finite.
pub fn line_along_axis(
    a: [f64; 3],
    b: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Result<bool, &'static str> {
    let axis = unit(axis).ok_or("the axis is not a direction")?;
    let d = sub(b, a);
    Ok(length(cross(d, axis)) <= 1e-7 * (1.0 + length(d)) + tol)
}

/// Whether the circle of `radius` with the frame `origin`, `x_axis`, `y_axis` is the circle of
/// the wall of radius `r` round the axis through `o` (direction `axis`): the same radius, its
/// plane square to the axis and its centre on it.
#[must_use]
pub fn circle_round_axis(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radius: f64,
    o: [f64; 3],
    axis: [f64; 3],
    r: f64,
) -> bool {
    let (Some(axis), Some(z)) = (unit(axis), unit(cross(x_axis, y_axis))) else {
        return false;
    };
    let c = sub(origin, o);
    let off = sub(c, scale(axis, dot(c, axis)));
    r.is_finite()
        && r > 0.0
        && (radius - r).abs() <= 1e-7 * (1.0 + r)
        && dot(z, axis).abs() >= 1.0 - 1e-9
        && length(off) <= 1e-7 * (1.0 + r)
}

/// The cosine `[zc, p, q]` (`y = zc + p cos φ + q sin φ`, φ the angle round the wall) that the
/// ellipse with the frame `origin`, `x_axis`, `y_axis` and `radii` on a wall of radius `r`
/// unrolls to. Such an ellipse projects along the axis to the wall's circle, so its parameter is
/// `cos t = (a xr cos φ + a xt sin φ) / r`, `sin t = (b yr cos φ + b yt sin φ) / r` (x, y the
/// frame's axes in the wall's `radial`, `tangent` directions) and its height
/// `zc + a xz cos t + b yz sin t` follows. `None` if the ellipse is not centred on the axis or
/// does not project to that circle.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn ellipse_on_wall(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radii: [f64; 2],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
    r: f64,
) -> Option<[f64; 3]> {
    if !(r.is_finite() && r > 0.0) {
        return None;
    }
    let c = sub(origin, o);
    let [a, b] = radii;
    let zc = dot(c, axis);
    if length(sub(c, scale(axis, zc))) > 1e-7 * (1.0 + r) || !a.is_finite() || !b.is_finite() {
        return None;
    }
    let parts = |v: [f64; 3]| (dot(v, radial), dot(v, tangent), dot(v, axis));
    let ((xr, xt, xz), (yr, yt, yz)) = (parts(x_axis), parts(y_axis));
    // The map (cos t, sin t) -> wall point must be r times a rotation or reflection.
    let (n00, n01, n10, n11) = (a * xr, b * yr, a * xt, b * yt);
    let r2 = r * r;
    let off = (n00 * n00 + n01 * n01 - r2)
        .abs()
        .max((n10 * n10 + n11 * n11 - r2).abs())
        .max((n00 * n10 + n01 * n11).abs());
    if off > 1e-6 * r2 {
        return None;
    }
    Some([
        zc,
        (a * a * xz * xr + b * b * yz * yr) / r,
        (a * a * xz * xt + b * b * yz * yt) / r,
    ])
}

/// The box `[x_low, x_high, y_low, y_high]` round the cosine `y = zc + p cos(x / r) + q sin(x / r)`
/// between `xa` and `xb` (either order), exact: its extremes are where its derivative is zero.
#[must_use]
pub fn wave_bounds(xa: f64, xb: f64, r: f64, zc: f64, p: f64, q: f64) -> [f64; 4] {
    let height = |x: f64| zc + p * det::cos(x / r) + q * det::sin(x / r);
    let (lo, hi) = (xa.min(xb), xa.max(xb));
    if !(r.is_finite() && r > 0.0) {
        // No unrolling: the box that holds the cosine at any phase.
        let amp = det::hypot(p, q);
        return [lo, hi, zc - amp, zc + amp];
    }
    let (ya, yb) = (height(lo), height(hi));
    let (mut zl, mut zh) = (ya.min(yb), ya.max(yb));
    let (amp, peak) = (det::hypot(p, q), det::atan2(q, p));
    let pi = std::f64::consts::PI;
    let mut k = ((lo / r - peak) / pi).ceil();
    let mut seen = 0;
    while peak + k * pi <= hi / r && seen < 8 {
        let z = zc + if k.rem_euclid(2.0) < 0.5 { amp } else { -amp };
        zl = zl.min(z);
        zh = zh.max(z);
        k += 1.0;
        seen += 1;
    }
    [lo, hi, zl, zh]
}

#[cfg(test)]
mod angle_tests {
    use super::*;

    #[test]
    fn the_angle_about_an_axis_runs_from_radial_towards_tangent() {
        let (z, x, y, o) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]);
        assert!(
            (angle_about([0.0, 2.0, 5.0], o, z, x, y) - std::f64::consts::FRAC_PI_2).abs() < 1e-12
        );
        assert!((angle_about([-3.0, 0.0, -1.0], o, z, x, y) - std::f64::consts::PI).abs() < 1e-12);
    }
}

#[cfg(test)]
mod emboss_wall_tests {
    use super::*;

    #[test]
    fn a_wave_that_peaks_inside_its_span_is_boxed_at_the_peak() {
        // y = 2 + 3 cos(x / 10) over a whole turn's middle: peak 5 at x = 0, trough -1 at x = 10 pi.
        let b = wave_bounds(-10.0, 10.0, 10.0, 2.0, 3.0, 0.0);
        assert_eq!(b[0], -10.0);
        assert_eq!(b[1], 10.0);
        assert!((b[3] - 5.0).abs() < 1e-12);
        assert!(b[2] > 2.0 && b[2] < 5.0);
    }

    #[test]
    fn the_height_line_and_circle_helpers_follow_the_axis() {
        let (z, x, y, o) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]);
        assert_eq!(height_along([0.0, 2.0, 5.0], o, z), 5.0);
        assert_eq!(
            line_along_axis([1.0, 1.0, 0.0], [1.0, 1.0, 4.0], z, 1e-9),
            Ok(true)
        );
        assert_eq!(
            line_along_axis([1.0, 1.0, 0.0], [2.0, 1.0, 4.0], z, 1e-9),
            Ok(false)
        );
        assert!(circle_round_axis([0.0, 0.0, 3.0], x, y, 2.0, o, z, 2.0));
        assert!(!circle_round_axis([1.0, 0.0, 3.0], x, y, 2.0, o, z, 2.0));
    }

    #[test]
    fn a_slanted_circle_cut_unrolls_to_a_cosine() {
        // The cut of a plane tilted 45 degrees about y across a wall of radius 2 on the z axis:
        // an ellipse with radii (2 sqrt 2, 2) in the plane, centred on the axis.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let got = ellipse_on_wall(
            [0.0, 0.0, 1.0],
            [s, 0.0, s],
            [0.0, 1.0, 0.0],
            [2.0 * 2f64.sqrt(), 2.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            2.0,
        )
        .unwrap();
        // y = 1 + 2 cos(phi): at phi = 0 the plane z = x + 1 reaches x = 2, z = 3.
        assert!(
            (got[0] - 1.0).abs() < 1e-12 && (got[1] - 2.0).abs() < 1e-12 && got[2].abs() < 1e-12
        );
        // A circle the wall does not hold is refused.
        assert!(ellipse_on_wall(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [3.0, 2.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            2.0
        )
        .is_none());
    }

    #[test]
    fn hostile_numbers_are_refused_not_answered() {
        let (z, x, y, o) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]);
        let s = std::f64::consts::SQRT_2;
        for r in [f64::NAN, f64::INFINITY, 0.0, -2.0] {
            assert!(
                ellipse_on_wall(o, [s, 0.0, 0.0], [0.0, s, 0.0], [2.0, 2.0], o, z, x, y, r)
                    .is_none()
            );
        }
        // A wall of no radius has no unrolling: the box holds the cosine at any phase.
        let b = wave_bounds(-1.0, 1.0, 0.0, 0.0, 1.0, 0.0);
        assert_eq!(b, [-1.0, 1.0, -1.0, 1.0]);
        assert!(wave_bounds(-1.0, 1.0, f64::NAN, 0.0, 1.0, 0.0)
            .iter()
            .all(|v| v.is_finite()));
        // A zero or non-finite axis is no direction.
        assert!(line_along_axis(o, [5.0, 0.0, 3.0], [0.0; 3], 1e-9).is_err());
        assert!(line_along_axis(o, [5.0, 0.0, 3.0], [f64::NAN, 0.0, 1.0], 1e-9).is_err());
        // A circle of another radius than the wall's, or tilted, is not the wall's circle.
        assert!(!circle_round_axis([0.0, 0.0, 3.0], x, y, 5.0, o, z, 2.0));
        let t = std::f64::consts::FRAC_1_SQRT_2;
        assert!(!circle_round_axis(
            [0.0, 0.0, 3.0],
            x,
            [0.0, t, t],
            2.0,
            o,
            z,
            2.0
        ));
        // A frame longer than one is judged by its direction, not its length.
        assert!(circle_round_axis(
            [0.0, 0.0, 3.0],
            [5.0, 0.0, 0.0],
            [0.0, 5.0, 0.0],
            2.0,
            o,
            z,
            2.0
        ));
        assert!(!circle_round_axis(
            [0.0, 0.0, 3.0],
            [5.0, 0.0, 0.0],
            [0.0, 3.0, 4.0],
            2.0,
            o,
            z,
            2.0
        ));
    }
}
