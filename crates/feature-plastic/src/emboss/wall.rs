//! Closed-form maths of a plane or an ellipse meeting a cylindrical wall, and of the cosine a
//! wrapped profile unrolls to; all on plain numbers.

use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_math::prelude::*;

/// The directions at the line where a plane touches a cylindrical wall.
#[derive(Clone, Copy)]
pub(super) struct WallFrame {
    /// From the axis to the line of contact.
    pub(super) radial: Vec3,
    /// The direction a profile's x runs in on the wall: the axis crossed with `radial` outside,
    /// `radial` crossed with the axis in a bore.
    pub(super) tangent: Vec3,
}

/// The frame of the plane with unit `normal`, through the point `w` from a point of the axis
/// (unit direction `axis`), on the wall of radius `radius`: `None` unless the plane is parallel
/// to the axis and `tol` (times ten) from touching the wall. An exterior wall needs the normal
/// pointing away from the axis; a bore takes either side.
pub(super) fn wall_frame(normal: Vec3, w: Vec3, axis: Vec3, radius: f64, convex: bool, tol: f64) -> Option<WallFrame> {
    if normal.dot(axis).abs() > 1e-8 {
        return None;
    }
    let s = w.dot(normal);
    let radial = if convex {
        if (s - radius).abs() > tol * 10.0 {
            return None;
        }
        normal
    } else {
        if (s.abs() - radius).abs() > tol * 10.0 {
            return None;
        }
        normal * if s < 0.0 { -1.0 } else { 1.0 }
    };
    let radial = radial.unit_by_reciprocal()?;
    let tangent = if convex { axis.cross(radial) } else { radial.cross(axis) };
    Some(WallFrame { radial, tangent })
}

/// The angle of `p` about the axis through `o` (unit direction `axis`), from `radial` towards
/// `tangent`, in (-pi, pi].
pub(super) fn angle_about(p: Vec3, o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3) -> f64 {
    let w = p - o;
    let w = w - axis * w.dot(axis);
    w.dot(tangent).det_atan2(w.dot(radial))
}

/// Whether the line from `a` to `b` runs along the direction `axis`, to `tol` (and a relative
/// 1e-7 of its length). An `axis` that is zero or not finite is no direction and is refused.
///
/// # Errors
/// When `axis` is zero or not finite.
pub(super) fn line_along_axis(a: Vec3, b: Vec3, axis: Vec3, tol: f64) -> Result<bool, &'static str> {
    let axis = axis.unit_by_reciprocal().ok_or("the axis is not a direction")?;
    let d = b - a;
    Ok(d.cross(axis).length() <= 1e-7 * (1.0 + d.length()) + tol)
}

/// Whether the circle of `radius` with the frame `origin`, `x_axis`, `y_axis` is the circle of
/// the wall of radius `r` round the axis through `o` (direction `axis`): the same radius, its
/// plane square to the axis and its centre on it.
pub(super) fn circle_round_axis(origin: Vec3, x_axis: Vec3, y_axis: Vec3, radius: f64, o: Vec3, axis: Vec3, r: f64) -> bool {
    let (Some(axis), Some(z)) = (axis.unit_by_reciprocal(), x_axis.cross(y_axis).unit_by_reciprocal()) else {
        return false;
    };
    let c = origin - o;
    let off = c - axis * c.dot(axis);
    r.is_finite() && r > 0.0 && (radius - r).abs() <= 1e-7 * (1.0 + r) && z.dot(axis).abs() >= 1.0 - 1e-9 && off.length() <= 1e-7 * (1.0 + r)
}

/// The cosine `[zc, p, q]` (`y = zc + p cos φ + q sin φ`, φ the angle round the wall) that the
/// ellipse with the frame `origin`, `x_axis`, `y_axis` and `radii` on a wall of radius `r`
/// unrolls to. Such an ellipse projects along the axis to the wall's circle, so its parameter is
/// `cos t = (a xr cos φ + a xt sin φ) / r`, `sin t = (b yr cos φ + b yt sin φ) / r` (x, y the
/// frame's axes in the wall's `radial`, `tangent` directions) and its height
/// `zc + a xz cos t + b yz sin t` follows. `None` if the ellipse is not centred on the axis or
/// does not project to that circle.
#[allow(clippy::too_many_arguments)]
pub(super) fn ellipse_on_wall(
    origin: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
    radii: [f64; 2],
    o: Vec3,
    axis: Vec3,
    radial: Vec3,
    tangent: Vec3,
    r: f64,
) -> Option<[f64; 3]> {
    if !(r.is_finite() && r > 0.0) {
        return None;
    }
    let c = origin - o;
    let [a, b] = radii;
    let zc = c.dot(axis);
    if (c - axis * zc).length() > 1e-7 * (1.0 + r) || !a.is_finite() || !b.is_finite() {
        return None;
    }
    let parts = |v: Vec3| (v.dot(radial), v.dot(tangent), v.dot(axis));
    let ((xr, xt, xz), (yr, yt, yz)) = (parts(x_axis), parts(y_axis));
    // The map (cos t, sin t) -> wall point must be r times a rotation or reflection.
    let (n00, n01, n10, n11) = (a * xr, b * yr, a * xt, b * yt);
    let r2 = r * r;
    let off = (n00 * n00 + n01 * n01 - r2).abs().max((n10 * n10 + n11 * n11 - r2).abs()).max((n00 * n10 + n01 * n11).abs());
    if off > 1e-6 * r2 {
        return None;
    }
    Some([zc, (a * a * xz * xr + b * b * yz * yr) / r, (a * a * xz * xt + b * b * yz * yt) / r])
}

/// The box `[x_low, x_high, y_low, y_high]` round the cosine `y = zc + p cos(x / r) + q sin(x / r)`
/// between `xa` and `xb` (either order), exact: its extremes are where its derivative is zero.
pub(super) fn wave_bounds(xa: f64, xb: f64, r: f64, zc: f64, p: f64, q: f64) -> [f64; 4] {
    let height = |x: f64| zc + p * (x / r).det_cos() + q * (x / r).det_sin();
    let (lo, hi) = (xa.min(xb), xa.max(xb));
    if !(r.is_finite() && r > 0.0) {
        // No unrolling: the box that holds the cosine at any phase.
        let amp = p.det_hypot(q);
        return [lo, hi, zc - amp, zc + amp];
    }
    let (ya, yb) = (height(lo), height(hi));
    let (mut zl, mut zh) = (ya.min(yb), ya.max(yb));
    let (amp, peak) = (p.det_hypot(q), q.det_atan2(p));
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

/// The box `[angle_low, angle_high, height_low, height_high]` round every curve that lies in the
/// convex hull of `points` (a B-spline's control points, or a NURBS's with positive weights), seen
/// from the axis through `o` (unit direction `axis`): angles from `radial` towards `tangent`, on
/// the turn about the angle `near`, heights along the axis from `o`. Exact: the hull lies in the
/// wedge between the points' least and greatest angles once that wedge is narrower than a half
/// turn (a wedge that narrow is convex), and between their heights. `None` when the wedge is a
/// half turn or wider, a point is on the axis (it has no angle), or a number is not finite.
pub(super) fn hull_round_axis(points: &[Vec3], o: Vec3, axis: Vec3, radial: Vec3, tangent: Vec3, near: f64) -> Option<[f64; 4]> {
    let tau = std::f64::consts::TAU;
    if points.is_empty() || !near.is_finite() {
        return None;
    }
    let mut b = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
    for &p in points {
        let w = p - o;
        let h = w.dot(axis);
        let off = (w - axis * h).length();
        if !(off > 0.0 && off.is_finite() && h.is_finite()) {
            return None;
        }
        let a = angle_about(p, o, axis, radial, tangent) - near;
        let a = near + (a - tau * (a / tau).round());
        b = [b[0].min(a), b[1].max(a), b[2].min(h), b[3].max(h)];
    }
    (b[1] - b[0] < std::f64::consts::PI && b.iter().all(|v| v.is_finite())).then_some(b)
}

#[cfg(test)]
mod angle_tests {
    use super::*;

    #[test]
    fn the_angle_about_an_axis_runs_from_radial_towards_tangent() {
        let (z, x, y, o) = (Vec3::from([0.0, 0.0, 1.0]), Vec3::from([1.0, 0.0, 0.0]), Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0; 3]));
        assert!((angle_about(Vec3::from([0.0, 2.0, 5.0]), o, z, x, y) - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((angle_about(Vec3::from([-3.0, 0.0, -1.0]), o, z, x, y) - std::f64::consts::PI).abs() < 1e-12);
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
        let (z, x, y, o) = (Vec3::from([0.0, 0.0, 1.0]), Vec3::from([1.0, 0.0, 0.0]), Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0; 3]));
        assert_eq!(line_along_axis(Vec3::from([1.0, 1.0, 0.0]), Vec3::from([1.0, 1.0, 4.0]), z, 1e-9), Ok(true));
        assert_eq!(line_along_axis(Vec3::from([1.0, 1.0, 0.0]), Vec3::from([2.0, 1.0, 4.0]), z, 1e-9), Ok(false));
        assert!(circle_round_axis(Vec3::from([0.0, 0.0, 3.0]), x, y, 2.0, o, z, 2.0));
        assert!(!circle_round_axis(Vec3::from([1.0, 0.0, 3.0]), x, y, 2.0, o, z, 2.0));
    }

    #[test]
    fn a_slanted_circle_cut_unrolls_to_a_cosine() {
        // The cut of a plane tilted 45 degrees about y across a wall of radius 2 on the z axis:
        // an ellipse with radii (2 sqrt 2, 2) in the plane, centred on the axis.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let got = ellipse_on_wall(
            Vec3::from([0.0, 0.0, 1.0]),
            Vec3::from([s, 0.0, s]),
            Vec3::from([0.0, 1.0, 0.0]),
            [2.0 * 2f64.sqrt(), 2.0],
            Vec3::from([0.0; 3]),
            Vec3::from([0.0, 0.0, 1.0]),
            Vec3::from([1.0, 0.0, 0.0]),
            Vec3::from([0.0, 1.0, 0.0]),
            2.0,
        )
        .unwrap();
        // y = 1 + 2 cos(phi): at phi = 0 the plane z = x + 1 reaches x = 2, z = 3.
        assert!((got[0] - 1.0).abs() < 1e-12 && (got[1] - 2.0).abs() < 1e-12 && got[2].abs() < 1e-12);
        // A circle the wall does not hold is refused.
        assert!(
            ellipse_on_wall(
                Vec3::from([0.0; 3]),
                Vec3::from([1.0, 0.0, 0.0]),
                Vec3::from([0.0, 1.0, 0.0]),
                [3.0, 2.0],
                Vec3::from([0.0; 3]),
                Vec3::from([0.0, 0.0, 1.0]),
                Vec3::from([1.0, 0.0, 0.0]),
                Vec3::from([0.0, 1.0, 0.0]),
                2.0
            )
            .is_none()
        );
    }

    #[test]
    fn a_hull_is_boxed_by_its_points_angles_and_heights() {
        let (z, x, y, o) = (Vec3::from([0.0, 0.0, 1.0]), Vec3::from([1.0, 0.0, 0.0]), Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0; 3]));
        let quarter = std::f64::consts::FRAC_PI_2;
        // Points at 0, 45 and 90 degrees round z, heights 1 to 3: the wedge from 0 to a quarter.
        let pts = [Vec3::from([2.0, 0.0, 1.0]), Vec3::from([3.0, 3.0, 3.0]), Vec3::from([0.0, 5.0, 2.0])];
        let b = hull_round_axis(&pts, o, z, x, y, 0.0).unwrap();
        assert!(b[0].abs() < 1e-15 && (b[1] - quarter).abs() < 1e-15 && b[2] == 1.0 && b[3] == 3.0, "{b:?}");
        // Taken on the turn about `near`: a whole turn on, the box is a turn on.
        let tau = std::f64::consts::TAU;
        let c = hull_round_axis(&pts, o, z, x, y, tau).unwrap();
        assert!((c[0] - tau).abs() < 1e-12 && (c[1] - tau - quarter).abs() < 1e-12, "{c:?}");
        // Across the angle pi: one wedge about pi, not split there.
        let back = [Vec3::from([-1.0, 0.1, 0.0]), Vec3::from([-1.0, -0.1, 0.0])];
        let d = hull_round_axis(&back, o, z, x, y, std::f64::consts::PI).unwrap();
        assert!(d[0] < std::f64::consts::PI && d[1] > std::f64::consts::PI && d[1] - d[0] < 0.3, "{d:?}");
        // A wedge of a half turn or more, a point on the axis, no points or a NaN: no box.
        assert!(hull_round_axis(&[Vec3::from([1.0, 0.0, 0.0]), Vec3::from([-1.0, 0.0, 0.0])], o, z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[Vec3::from([1.0, 0.0, 0.0]), Vec3::from([0.0, 0.0, 4.0])], o, z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[], o, z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[Vec3::from([f64::NAN, 1.0, 0.0])], o, z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&pts, o, z, x, y, f64::INFINITY).is_none());
    }

    #[test]
    fn hostile_numbers_are_refused_not_answered() {
        let (z, x, y, o) = (Vec3::from([0.0, 0.0, 1.0]), Vec3::from([1.0, 0.0, 0.0]), Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0; 3]));
        let s = std::f64::consts::SQRT_2;
        for r in [f64::NAN, f64::INFINITY, 0.0, -2.0] {
            assert!(ellipse_on_wall(o, Vec3::from([s, 0.0, 0.0]), Vec3::from([0.0, s, 0.0]), [2.0, 2.0], o, z, x, y, r).is_none());
        }
        // A wall of no radius has no unrolling: the box holds the cosine at any phase.
        let b = wave_bounds(-1.0, 1.0, 0.0, 0.0, 1.0, 0.0);
        assert_eq!(b, [-1.0, 1.0, -1.0, 1.0]);
        assert!(wave_bounds(-1.0, 1.0, f64::NAN, 0.0, 1.0, 0.0).iter().all(|v| v.is_finite()));
        // A zero or non-finite axis is no direction.
        assert!(line_along_axis(o, Vec3::from([5.0, 0.0, 3.0]), Vec3::from([0.0; 3]), 1e-9).is_err());
        assert!(line_along_axis(o, Vec3::from([5.0, 0.0, 3.0]), Vec3::from([f64::NAN, 0.0, 1.0]), 1e-9).is_err());
        // A circle of another radius than the wall's, or tilted, is not the wall's circle.
        assert!(!circle_round_axis(Vec3::from([0.0, 0.0, 3.0]), x, y, 5.0, o, z, 2.0));
        let t = std::f64::consts::FRAC_1_SQRT_2;
        assert!(!circle_round_axis(Vec3::from([0.0, 0.0, 3.0]), x, Vec3::from([0.0, t, t]), 2.0, o, z, 2.0));
        // A frame longer than one is judged by its direction, not its length.
        assert!(circle_round_axis(Vec3::from([0.0, 0.0, 3.0]), Vec3::from([5.0, 0.0, 0.0]), Vec3::from([0.0, 5.0, 0.0]), 2.0, o, z, 2.0));
        assert!(!circle_round_axis(Vec3::from([0.0, 0.0, 3.0]), Vec3::from([5.0, 0.0, 0.0]), Vec3::from([0.0, 3.0, 4.0]), 2.0, o, z, 2.0));
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn an_outside_wall_and_a_bore_wrap_the_same_way_about_their_own_normals() {
        let z = Vec3::from([0.0, 0.0, 1.0]);
        let outside = wall_frame(Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0, 10.0, 0.0]), z, 10.0, true, 1e-8).unwrap();
        assert_eq!(outside.radial, Vec3::from([0.0, 1.0, 0.0]));
        assert_eq!(outside.tangent, Vec3::from([-1.0, 0.0, 0.0]));
        // A bore takes the normal either way; the contact line is the same.
        for n in [1.0, -1.0] {
            let bore = wall_frame(Vec3::from([0.0, n, 0.0]), Vec3::from([0.0, 8.0, 0.0]), z, 8.0, false, 1e-8).unwrap();
            assert_eq!(bore.radial, Vec3::from([0.0, 1.0, 0.0]));
            assert_eq!(bore.tangent, Vec3::from([1.0, 0.0, 0.0]));
        }
    }

    #[test]
    fn a_plane_that_does_not_touch_or_leans_has_no_frame() {
        let z = Vec3::from([0.0, 0.0, 1.0]);
        // The wrong side of an outside wall, a plane clear of the wall, a plane across the axis.
        assert!(wall_frame(Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0, -10.0, 0.0]), z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame(Vec3::from([0.0, 1.0, 0.0]), Vec3::from([0.0, 9.0, 0.0]), z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame(Vec3::from([0.0, 0.0, 1.0]), Vec3::from([0.0, 0.0, 10.0]), z, 10.0, false, 1e-8).is_none());
    }
}
