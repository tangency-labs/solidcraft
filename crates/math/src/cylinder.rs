//! Points on a cylinder's wall, on `[x, y, z]` points.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length, length_and_unit, scaled, sub, unit};

/// A point of the generator in the unit radial direction `way`, and the normal of the plane
/// through that generator and the cylinder axis. `axis` and `way` are in the same frame.
#[must_use]
pub fn generator(origin: [f64; 3], axis: [f64; 3], radius: f64, way: [f64; 3]) -> [[f64; 3]; 2] {
    [add(origin, scaled(way, radius)), cross(axis, way)]
}

/// The vector from `point` square towards the line through `origin` along unit `axis`.
#[must_use]
pub fn towards_axis(point: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> [f64; 3] {
    let v = sub(origin, point);
    sub(v, scaled(axis, dot(v, axis)))
}

/// Whether an outward normal at a cylinder wall point faces into its unit axis.
#[must_use]
pub fn inward_normal(point: [f64; 3], origin: [f64; 3], axis: [f64; 3], normal: [f64; 3]) -> bool {
    let v = sub(point, origin);
    let radial = sub(v, scaled(axis, dot(v, axis)));
    dot(radial, normal) < 0.0
}

/// The point on the wall of the cylinder of `radius` round the unit `axis` through `axis_point`,
/// between `start` and `end` along the axis, square across from `p`, kept off the rims: where `p`
/// lies within 1% of the wall's length (at most 1e-3) of a rim or beyond it, the point is a tenth of
/// the wall's length (of at most 1) in from that rim. `None` when `p` is on the axis, or the wall has
/// no length or is not finite.
#[must_use]
pub fn wall_point(p: [f64; 3], axis_point: [f64; 3], axis: [f64; 3], radius: f64, start: f64, end: f64) -> Option<[f64; 3]> {
    let v = sub(p, axis_point);
    let along = dot(v, axis);
    let radial = sub(v, scaled(axis, along));
    let r_len = dot(radial, radial).sqrt();
    if r_len <= 1e-12 || end <= start || !(start.is_finite() && end.is_finite()) {
        return None;
    }
    let margin = ((end - start) * 0.01).min(1e-3);
    let inset = (end - start).min(1.0) * 0.1;
    let along_on = if along > start + margin && along < end - margin { along } else { along.clamp(start + inset, end - inset) };
    Some(add(add(axis_point, scaled(axis, along_on)), scaled(radial, radius / r_len)))
}

/// How far `p` lies along the unit `axis` from `axis_point`.
#[must_use]
pub fn station(p: [f64; 3], axis_point: [f64; 3], axis: [f64; 3]) -> f64 {
    dot(sub(p, axis_point), axis)
}

/// Four vectors of length `radius` square across from the unit `axis`, a quarter turn apart.
#[must_use]
pub fn quarter_radials(axis: [f64; 3], radius: f64) -> [[f64; 3]; 4] {
    let [x, ..] = axis;
    let other = if x.abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = cross(axis, other);
    let u = scaled(u, radius / dot(u, u).sqrt());
    let v = cross(axis, u);
    [u, v, scaled(u, -1.0), scaled(v, -1.0)]
}

/// How far a region reaches from its `centre` across a wall's tangent plane, at the widest: the
/// larger of its two distances from the centre to the bounds `lo` and `hi` (corners, `[x, y]` on
/// the sketch), measured along the sketch's y where `along_axis` (the text runs along the axis)
/// and along x otherwise.
#[must_use]
pub fn region_half_width([cx, cy]: [f64; 2], [lox, loy]: [f64; 2], [hix, hiy]: [f64; 2], along_axis: bool) -> f64 {
    if along_axis { (cy - loy).max(hiy - cy) } else { (cx - lox).max(hix - cx) }
}

/// How deep a prism through a wall's ring (outer radius `r`, inner radius `r_in`) reaches each side
/// of the region's tangent plane, so it covers the ring under a region `w` wide at its widest (see
/// [`region_half_width`]), for an emboss `reach` deep (its depth and overlap) and overlapping the
/// wall by `overlap`: past the ring's inside, which falls `sag` away from the tangent plane at
/// `w`, and short of the ring's far side.
#[must_use]
pub fn ring_pad(r: f64, r_in: f64, w: f64, reach: f64, overlap: f64) -> f64 {
    let sag = r - (r_in * r_in - w * w).max(0.0).sqrt();
    let far = (r + (r_in * r_in - w * w).max(0.0).sqrt() - overlap).max(r);
    (reach * 2.5 + 2.0 + sag).min(far)
}

/// The box `[angle_low, angle_high, height_low, height_high]` round every curve that lies in the
/// convex hull of `points` (a Bézier curve's control points with positive weights, a polyline's
/// points), seen from the unit `axis` through `axis_point`: angles from `radial` towards
/// `tangent` (unit, square to the axis and each other), on the turn about the angle `near`,
/// heights along the axis from `axis_point`. Exact: the hull lies in the wedge between the
/// points' least and greatest angles once that wedge is narrower than a half turn (a wedge that
/// narrow is convex), and between their heights. `None` when the wedge is a half turn or wider,
/// a point is on the axis (it has no angle), or a number is not finite.
#[must_use]
pub fn hull_round_axis(
    points: &[[f64; 3]],
    axis_point: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
    near: f64,
) -> Option<[f64; 4]> {
    let tau = std::f64::consts::TAU;
    if points.is_empty() || !near.is_finite() {
        return None;
    }
    let mut b = [f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY];
    for &p in points {
        let v = sub(p, axis_point);
        let h = dot(v, axis);
        let off = sub(v, scaled(axis, h));
        let len = dot(off, off).sqrt();
        if !(len > 0.0 && len.is_finite() && h.is_finite()) {
            return None;
        }
        let a = dot(off, tangent).det_atan2(dot(off, radial)) - near;
        let a = near + (a - tau * (a / tau).round());
        b = [b[0].min(a), b[1].max(a), b[2].min(h), b[3].max(h)];
    }
    (b[1] - b[0] < std::f64::consts::PI && b.iter().all(|v| v.is_finite())).then_some(b)
}

/// Whether a plane is transverse to the unit cylinder axis. Its two in-plane directions
/// then have no axial extent, so a profile cannot be laid out on the wall. The plane's
/// normal may have any length; a zero or non-finite normal is not transverse.
#[must_use]
pub fn plane_is_transverse(normal: [f64; 3], axis: [f64; 3]) -> bool {
    length_and_unit(normal).is_some_and(|(_, n)| dot(n, axis).abs() >= 1.0 - 1e-8)
}

/// Whether profiles laid on a cylinder's wall would lose how far apart they are: the sketch plane
/// is square to the axis (`rise`, the parts of its unit x and y along the axis, both zero), so no
/// direction of it moves a point along the wall, and two of the profiles' `centres` (`[x, y]` on
/// the sketch) differ by more than `tol` square to `round`, the parts of x and y that move a
/// point round it. Such profiles would all be laid at one height.
#[must_use]
pub fn stacks_at_one_height(rise: [f64; 2], [tx, ty]: [f64; 2], centres: &[[f64; 2]], tol: f64) -> bool {
    let lost = |[x, y]: [f64; 2]| y * tx - x * ty;
    rise.iter().all(|k| k.abs() <= 1e-8) && centres.first().is_some_and(|&first| centres.iter().any(|&c| (lost(c) - lost(first)).abs() > tol))
}

/// The angle `a` on the turn about the angle `near`: whole turns added, within a half turn of it.
pub fn on_turn_about(a: f64, near: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let a = a - near;
    near + (a - tau * (a / tau).round())
}

/// How far apart the ends of two unit axes may be for circles round them to be one circle.
const SAME_CIRCLE_AXIS: f64 = 1e-5;

/// Whether two circles, each its centre, its unit axis and its radius, are one: centres and radii
/// within `tol`, and one axis, whichever way each runs. The pieces of a round edge a body splits
/// lie on one circle so. `false` where a number isn't finite.
#[must_use]
pub fn circles_coincide(
    (centre_a, axis_a, radius_a): ([f64; 3], [f64; 3], f64),
    (centre_b, axis_b, radius_b): ([f64; 3], [f64; 3], f64),
    tol: f64,
) -> bool {
    length(sub(centre_a, centre_b)) <= tol
        && (radius_a - radius_b).abs() <= tol
        && (length(sub(axis_a, axis_b)) <= SAME_CIRCLE_AXIS || length(add(axis_a, axis_b)) <= SAME_CIRCLE_AXIS)
}

/// Whether the plane through `point` with normal `normal` is made, where it cuts a cylinder's
/// wall, of lines that run square through that wall: the plane is square to the axis (its normal
/// runs along `axis`), or it holds the axis (its normal is square to `axis`, and `origin`, a
/// point of the axis, lies within `near` of it). Directions are read within `angle` radians.
/// False for a normal or an axis of no length, and for numbers that are not finite.
#[must_use]
pub fn plane_square_through_wall(point: [f64; 3], normal: [f64; 3], origin: [f64; 3], axis: [f64; 3], angle: f64, near: f64) -> bool {
    let (Some((_, n)), Some((_, a))) = (length_and_unit(normal), length_and_unit(axis)) else {
        return false;
    };
    // A plane square to the axis is told by its normal alone: a point that is no number would pass.
    let numbers = [angle, near];
    if !point.iter().chain(&origin).chain(&numbers).all(|v| v.is_finite()) {
        return false;
    }
    // The cosine and the sine of the angle between the normal and the axis.
    let (along, off) = (dot(n, a).abs(), length_and_unit(cross(n, a)).map_or(0.0, |x| x.0));
    let slack = angle.det_sin();
    off <= slack || (along <= slack && dot(sub(origin, point), n).abs() <= near)
}

/// For a point `p` on the unit `axis` of the cylinder of `radius` through `axis_point`, between
/// `start` and `end` along it: how far `p` is from the nearer of the two rims' centres, and a point
/// of the wall beside it, as [`wall_point`] gives one. `None` when `p` lies more than `tolerance`
/// off the axis or beyond an end, or when the wall has no point to give.
#[must_use]
pub fn rim_centred_near(
    p: [f64; 3],
    axis_point: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    [start, end]: [f64; 2],
    tolerance: f64,
) -> Option<(f64, [f64; 3])> {
    let v = sub(p, axis_point);
    let along = dot(v, axis);
    let off = length(sub(v, scaled(axis, along)));
    let inside = along >= start - tolerance && along <= end + tolerance;
    if !(off <= tolerance && inside) {
        return None;
    }
    // Any direction square to the axis will do: the wall is as far away in each.
    let least = if axis[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let beside = add(add(axis_point, scaled(axis, along)), unit(cross(axis, least))?);
    let wall = wall_point(beside, axis_point, axis, radius, start, end)?;
    Some(((along - start).abs().min((end - along).abs()), wall))
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn a_point_beside_the_wall_lands_on_it_and_a_rim_pick_moves_in() {
        // radius 2 round z from 0 to 10: a pick at radius 4, height 4, lands at radius 2, height 4
        assert_eq!(wall_point([4.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, 10.0), Some([2.0, 0.0, 4.0]));
        // on the bottom rim (within 1e-3) or past the top: a tenth of at most 1 in from that rim
        assert_eq!(wall_point([0.0, 4.0, 0.0005], [0.0; 3], Z, 2.0, 0.0, 10.0), Some([0.0, 2.0, 0.1]));
        assert_eq!(wall_point([0.0, 4.0, 12.0], [0.0; 3], Z, 2.0, 0.0, 10.0), Some([0.0, 2.0, 9.9]));
        // a short wall of 0.5: 1% is 0.005, but at most 1e-3; the inset is 0.05
        assert_eq!(wall_point([1.0, 0.0, 0.0], [0.0; 3], Z, 1.0, 0.0, 0.5), Some([1.0, 0.0, 0.05]));
    }

    #[test]
    fn on_the_axis_or_with_no_wall_there_is_none() {
        assert_eq!(wall_point([0.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, 10.0), None);
        assert_eq!(wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 3.0, 3.0), None);
        assert_eq!(wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, f64::NAN, 3.0), None);
        assert_eq!(wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, f64::INFINITY), None);
    }

    #[test]
    fn the_half_width_is_the_wider_side_along_the_reading_direction() {
        let (c, lo, hi) = ([1.0, 2.0], [-3.0, -1.0], [2.0, 9.0]);
        assert_eq!(region_half_width(c, lo, hi, false), 4.0);
        assert_eq!(region_half_width(c, lo, hi, true), 7.0);
    }

    #[test]
    fn the_ring_pad_covers_the_sag_and_stops_short_of_the_far_side() {
        // r 30, r_in 28, a region 20 wide: the inside falls 30 - sqrt(784 - 400) from the tangent plane.
        let sag = 30.0 - 384.0_f64.sqrt();
        let got = ring_pad(30.0, 28.0, 20.0, 0.7, 0.2);
        assert!((got - (0.7 * 2.5 + 2.0 + sag)).abs() < 1e-12, "{got}");
        // Past the ring's inner circle the sag is the whole radius, capped at the far side: r.
        assert_eq!(ring_pad(30.0, 28.0, 29.0, 10.0, 2.0), 30.0);
        // A wide reach is cut at the far side, 30 + sqrt(784 - 100) - 0.2.
        let far = 30.0 + 684.0_f64.sqrt() - 0.2;
        assert!((ring_pad(30.0, 28.0, 10.0, 100.0, 0.2) - far).abs() < 1e-12);
    }

    #[test]
    fn a_hull_is_boxed_by_its_points_angles_and_heights() {
        let (x, y, o) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]);
        let quarter = std::f64::consts::FRAC_PI_2;
        // Points at 0, 45 and 90 degrees round z, heights 1 to 3: the wedge from 0 to a quarter.
        let pts = [[2.0, 0.0, 1.0], [3.0, 3.0, 3.0], [0.0, 5.0, 2.0]];
        let b = hull_round_axis(&pts, o, Z, x, y, 0.0).unwrap();
        assert!(b[0].abs() < 1e-15 && (b[1] - quarter).abs() < 1e-15 && b[2] == 1.0 && b[3] == 3.0, "{b:?}");
        // Taken on the turn about `near`: a whole turn on, the box is a turn on.
        let tau = std::f64::consts::TAU;
        let c = hull_round_axis(&pts, o, Z, x, y, tau).unwrap();
        assert!((c[0] - tau).abs() < 1e-12 && (c[1] - tau - quarter).abs() < 1e-12, "{c:?}");
        // Across the angle pi: one wedge about pi, not split there.
        let back = [[-1.0, 0.1, 0.0], [-1.0, -0.1, 0.0]];
        let d = hull_round_axis(&back, o, Z, x, y, std::f64::consts::PI).unwrap();
        assert!(d[0] < std::f64::consts::PI && d[1] > std::f64::consts::PI && d[1] - d[0] < 0.3, "{d:?}");
        // A wedge of a half turn or more, a point on the axis, no points or a NaN: no box.
        assert!(hull_round_axis(&[[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[[1.0, 0.0, 0.0], [0.0, 0.0, 4.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[[f64::NAN, 1.0, 0.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&pts, o, Z, x, y, f64::INFINITY).is_none());
    }

    #[test]
    fn a_plane_transverse_to_the_axis_has_no_axial_extent() {
        assert!(plane_is_transverse(Z, Z));
        assert!(plane_is_transverse([0.0, 0.0, -1.0], Z));
        assert!(!plane_is_transverse([0.0, 1.0, 0.0], Z));
        assert!(!plane_is_transverse([0.0, 0.6, 0.8], Z));
        assert!(plane_is_transverse([0.0, 0.0, 2.5], Z));
        assert!(!plane_is_transverse([0.0, 1.2, 1.6], Z));
        assert!(!plane_is_transverse([0.0, 0.0, 0.0], Z));
    }

    #[test]
    fn profiles_stack_only_where_the_plane_is_square_to_the_axis() {
        // x runs round the wall: what differs in y is lost.
        let apart = [[0.0, 8.0], [0.0, -10.0]];
        let level = [[-5.0, 8.0], [5.0, 8.0]];
        let stacks = |rise, centres: &[[f64; 2]]| stacks_at_one_height(rise, [1.0, 0.0], centres, 1e-6);
        assert!(stacks([0.0, 0.0], &apart));
        assert!(!stacks([0.0, 0.0], &level));
        assert!(!stacks([0.0, 0.0], &[[0.0, 8.0]]));
        assert!(!stacks([0.0, 0.0], &[]));
        // y runs along the axis, as on an upright sketch.
        assert!(!stacks([0.0, 1.0], &apart));
        // x is turned a quarter: now it is x that is lost.
        assert!(stacks_at_one_height([0.0, 0.0], [0.0, 1.0], &level, 1e-6));
    }

    #[test]
    fn a_plane_square_to_the_axis_or_holding_it_runs_square_through_the_wall() {
        let square = |point, normal| plane_square_through_wall(point, normal, [1.0, 2.0, 3.0], Z, 1e-4, 1e-6);
        // Square to the axis, wherever it lies, its normal either way and of any length.
        assert!(square([9.0, 9.0, 9.0], [0.0, 0.0, -2.0]));
        // Holding the axis: x = 1, and the plane x - y = -1 through (1, 2, z).
        assert!(square([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(square([0.0, 1.0, 0.0], [1.0, -1.0, 0.0]));
        // Along the axis but 1 beside it, and leaning between the two.
        assert!(!square([2.0, 2.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!square([1.0, 2.0, 3.0], [1.0, 0.0, 1.0]));
        // Nothing to read.
        assert!(!square([0.0; 3], [0.0; 3]));
        assert!(!square([f64::NAN; 3], [1.0, 0.0, 0.0]));
        assert!(!square([f64::NAN; 3], Z));
        assert!(!square([0.0, f64::INFINITY, 0.0], Z));
        let level = |origin, angle, near| plane_square_through_wall([0.0; 3], Z, origin, Z, angle, near);
        assert!(level([0.0; 3], 1e-4, 1e-6));
        assert!(!level([f64::NAN; 3], 1e-4, 1e-6));
        assert!(!level([0.0; 3], f64::NAN, 1e-6));
        assert!(!level([0.0; 3], 1e-4, f64::NAN));
    }

    #[test]
    fn two_circles_are_one_with_one_centre_radius_and_axis_whichever_way_it_runs() {
        let (centre, tol) = ([10.0, 0.0, 5.0], 1e-6);
        let circle = (centre, Z, 50.0);
        assert!(circles_coincide(circle, circle, tol));
        assert!(circles_coincide(circle, (centre, [0.0, 0.0, -1.0], 50.0), tol));
        assert!(circles_coincide(circle, ([10.0, 0.0, 5.0 + 5e-7], Z, 50.0 - 5e-7), tol));
        // Another radius, a centre moved across the axis or along it, and another axis.
        assert!(!circles_coincide(circle, (centre, Z, 50.0 + 2e-6), tol));
        assert!(!circles_coincide(circle, ([10.0 + 2e-6, 0.0, 5.0], Z, 50.0), tol));
        assert!(!circles_coincide(circle, ([10.0, 0.0, 6.0], Z, 50.0), tol));
        assert!(!circles_coincide(circle, (centre, [1.0, 0.0, 0.0], 50.0), tol));
        assert!(!circles_coincide(circle, (centre, Z, f64::NAN), tol));
        assert!(!circles_coincide(circle, ([f64::NAN, 0.0, 5.0], Z, 50.0), tol));
    }

    /// A point on the axis names the rim nearer to it, and a point of the wall next to that rim;
    /// a point beside the axis, one beyond an end and one that is no number name none.
    #[test]
    fn a_point_on_the_axis_finds_the_nearer_rim_and_a_point_of_the_wall() {
        let near = |p| rim_centred_near(p, [12.0, 12.0, 0.0], Z, 4.2, [0.0, 12.0], 1e-3);
        for (z, distance, wall_z) in [(0.0, 0.0, 0.1), (12.0, 0.0, 11.9), (5.0, 5.0, 5.0)] {
            let (d, w) = near([12.0, 12.0, z]).unwrap();
            assert!((d - distance).abs() < 1e-12, "{d} at {z}");
            let r = length([w[0] - 12.0, w[1] - 12.0, 0.0]);
            assert!((r - 4.2).abs() < 1e-12 && (w[2] - wall_z).abs() < 1e-12, "{w:?} at {z}");
        }
        for p in [[12.01, 12.0, 0.0], [12.0, 12.0, -0.01], [12.0, 12.0, 12.01], [f64::NAN, 12.0, 0.0]] {
            assert!(near(p).is_none(), "{p:?}");
        }
        // along X the wall's point is taken square to the other axis
        let (_, w) = rim_centred_near([3.0, 0.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0], 2.0, [0.0, 3.0], 1e-3).unwrap();
        assert!((length([0.0, w[1], w[2]]) - 2.0).abs() < 1e-12, "{w:?}");
    }
}
