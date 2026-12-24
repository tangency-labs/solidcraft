//! Points on a cylinder's wall, and the frame it was built on, on `[x, y, z]` points.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;
use crate::vector::{add, cross, dot, length, length_and_unit, length_squared, scaled, sub, unit};

/// Whether a plane is transverse to the unit cylinder axis. Its two in-plane directions
/// then have no axial extent, so a profile cannot be laid out on the wall. The plane's
/// normal may have any length; a zero or non-finite normal is not transverse.
#[must_use]
pub fn plane_is_transverse(normal: [f64; 3], axis: [f64; 3]) -> bool {
    length_and_unit(normal).is_some_and(|(_, n)| dot(n, axis).abs() >= 1.0 - 1e-8)
}

/// Enclose distances from the line `origin + t axis` over an axis-aligned box.
/// Every operation rounds outward. Component dependencies may widen the enclosure,
/// especially for tilted axes; it is a bound, not a closest-point solve.
/// Invalid inputs, a zero axis, and arithmetic overflow return `None`.
#[must_use]
pub fn box_axis_distances(
    origin: [f64; 3],
    axis: [f64; 3],
    lo: [f64; 3],
    hi: [f64; 3],
) -> Option<crate::interval::Interval> {
    use crate::interval::Interval as I;
    let mut v = [I::ZERO; 3];
    for (((out, low), high), o) in v.iter_mut().zip(lo).zip(hi).zip(origin) {
        if !low.is_finite() || !high.is_finite() || low > high || !o.is_finite() {
            return None;
        }
        *out = I { lo: low, hi: high }.sub(I::point(o));
    }
    if axis.iter().any(|a| !a.is_finite()) {
        return None;
    }
    let [x, y, z] = v;
    let [a, b, c] = axis.map(I::point);
    let cross = [
        y.mul(c).sub(z.mul(b)),
        z.mul(a).sub(x.mul(c)),
        x.mul(b).sub(y.mul(a)),
    ];
    let norm = |v: [I; 3]| {
        let sum = v.into_iter().fold(I::ZERO, |sum, x| sum.add(x.square()));
        I {
            lo: sum.lo.max(0.0),
            hi: sum.hi,
        }
        .sqrt()
    };
    let denominator = norm([a, b, c]);
    if denominator.lo <= 0.0 {
        return None;
    }
    let distance = norm(cross).div(denominator);
    distance.is_finite().then_some(distance)
}

/// The range of distances from the line `origin + t axis` that a face round it keeps within.
#[derive(Clone, Copy, Debug)]
pub struct RadiusBand {
    /// A point of the line.
    pub origin: [f64; 3],
    /// The line's direction, of any length but zero.
    pub axis: [f64; 3],
    /// The distances, rounded outward.
    pub range: crate::interval::Interval,
}

impl RadiusBand {
    /// Prove that a box lies wholly inside or wholly outside the range. Only a strict separation
    /// from the outward-rounded distances proves it; an uncertain input never does.
    #[must_use]
    pub fn excludes_box(&self, lo: [f64; 3], hi: [f64; 3]) -> bool {
        box_axis_distances(self.origin, self.axis, lo, hi)
            .is_some_and(|d| d.hi < self.range.lo || d.lo > self.range.hi)
    }
}

/// A point of the generator in the unit radial direction `way`, and the normal of the plane
/// through that generator and the cylinder axis. `axis` and `way` are in the same frame.
#[must_use]
pub fn generator(origin: [f64; 3], axis: [f64; 3], radius: f64, way: [f64; 3]) -> [[f64; 3]; 2] {
    [add(origin, scaled(way, radius)), cross(axis, way)]
}

/// The point on the wall of the cylinder of `radius` round the unit `axis` through `axis_point`,
/// between `start` and `end` along the axis, square across from `p`, kept off the rims: where `p`
/// lies within 1% of the wall's length (at most 1e-3) of a rim or beyond it, the point is a tenth of
/// the wall's length (of at most 1) in from that rim. `None` when `p` is on the axis, or the wall has
/// no length or is not finite.
#[must_use]
pub fn wall_point(
    p: [f64; 3],
    axis_point: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    start: f64,
    end: f64,
) -> Option<[f64; 3]> {
    let v = sub(p, axis_point);
    let along = dot(v, axis);
    let radial = sub(v, scaled(axis, along));
    let r_len = dot(radial, radial).sqrt();
    if r_len <= 1e-12 || end <= start || !(start.is_finite() && end.is_finite()) {
        return None;
    }
    let margin = ((end - start) * 0.01).min(1e-3);
    let inset = (end - start).min(1.0) * 0.1;
    let along_on = if along > start + margin && along < end - margin {
        along
    } else {
        along.clamp(start + inset, end - inset)
    };
    Some(add(
        add(axis_point, scaled(axis, along_on)),
        scaled(radial, radius / r_len),
    ))
}

/// The point of the circle of `radius` round `axis` (any length) about `centre` that lies
/// farthest along `along` (any length): the centre moved by `radius` along `along`'s part square
/// to the axis. A drawing's dimension to the outermost point of a round edge ends there. `None`
/// when `along` runs along the axis, so every point of the circle is as far along it, or when a
/// direction has no length, the radius isn't over 0 or a number isn't finite.
#[must_use]
pub fn circle_extreme(
    centre: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    along: [f64; 3],
) -> Option<[f64; 3]> {
    let finite = centre.iter().all(|c| c.is_finite()) && radius.is_finite();
    let (_, axis) = length_and_unit(axis)?;
    let (_, along) = length_and_unit(along)?;
    if !(finite && radius > 0.0) {
        return None;
    }
    let square = sub(along, scaled(axis, dot(along, axis)));
    let way = unit(square)?;
    Some(add(centre, scaled(way, radius)))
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
        && (length(sub(axis_a, axis_b)) <= SAME_CIRCLE_AXIS
            || length(add(axis_a, axis_b)) <= SAME_CIRCLE_AXIS)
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

/// The y axis of the frame that, turned by the angle `u` about its normal, gives the unit frame
/// `x`, `y`: `sin u x + cos u y`. A frame turned from the axes `a`, `b` is
/// `x = cos u a + sin u b`, `y = -sin u a + cos u b`; turned back with the same `sin u` and
/// `cos u`, the terms that cancel are the same floating-point products, so a frame turned from
/// world axes comes back to them exactly across them (`sin u cos u - cos u sin u` is 0), and
/// within a rounding of unit length along them. A record cylinder built on a plane is framed so
/// (`solidcore_record::brep::Surface::Cylinder`), turned by the angle its seam starts at.
#[must_use]
pub fn y_turned_back(x: [f64; 3], y: [f64; 3], u: f64) -> [f64; 3] {
    let (s, c) = crate::det::sin_cos(u);
    add(scaled(x, s), scaled(y, c))
}

/// Whether the cylinder built on the unit frame `origin`, `x`, `y` (its axis `x × y`) lies on the
/// line through `point` along the unit `axis`, and which way its own axis points along that line:
/// `Some(false)` along `axis`, `Some(true)` against it. `None` when its axis is turned off the
/// line's (by more than about 4.5e-5 rad), or its origin lies further than `off` from the line.
#[must_use]
pub fn frame_on_axis(
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    point: [f64; 3],
    axis: [f64; 3],
    off: f64,
) -> Option<bool> {
    let along = dot(cross(x, y), axis);
    let o = sub(origin, point);
    let across = sub(o, scaled(axis, dot(o, axis)));
    // Not finite: not on it.
    let on = along.abs() >= 1.0 - 1e-9 && length_squared(across) <= off * off;
    on.then_some(along < 0.0)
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
    let other = if x.abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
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
pub fn region_half_width(
    [cx, cy]: [f64; 2],
    [lox, loy]: [f64; 2],
    [hix, hiy]: [f64; 2],
    along_axis: bool,
) -> f64 {
    if along_axis {
        (cy - loy).max(hiy - cy)
    } else {
        (cx - lox).max(hix - cx)
    }
}

/// Whether profiles laid on a cylinder's wall would lose how far apart they are: the sketch plane
/// is square to the axis (`rise`, the parts of its unit x and y along the axis, both zero), so no
/// direction of it moves a point along the wall, and two of the profiles' `centres` (`[x, y]` on
/// the sketch) differ by more than `tol` square to `round`, the parts of x and y that move a
/// point round it. Such profiles would all be laid at one height.
#[must_use]
pub fn stacks_at_one_height(
    rise: [f64; 2],
    [tx, ty]: [f64; 2],
    centres: &[[f64; 2]],
    tol: f64,
) -> bool {
    let lost = |[x, y]: [f64; 2]| y * tx - x * ty;
    rise.iter().all(|k| k.abs() <= 1e-8)
        && centres
            .first()
            .is_some_and(|&first| centres.iter().any(|&c| (lost(c) - lost(first)).abs() > tol))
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
    if points.is_empty() || !near.is_finite() {
        return None;
    }
    let mut b = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for &p in points {
        let v = sub(p, axis_point);
        let h = dot(v, axis);
        let off = sub(v, scaled(axis, h));
        let len = dot(off, off).sqrt();
        if !(len > 0.0 && len.is_finite() && h.is_finite()) {
            return None;
        }
        let a = angle_near(off, radial, tangent, near);
        b = [b[0].min(a), b[1].max(a), b[2].min(h), b[3].max(h)];
    }
    (b[1] - b[0] < std::f64::consts::PI && b.iter().all(|v| v.is_finite())).then_some(b)
}

/// Which of a surface's two outline lines a picked direction means ([`nearest_outline`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NearestOutline {
    /// The index (0 or 1) of the line facing nearer the direction.
    Side(usize),
    /// Both lines face as near: the direction can't tell them apart.
    Tie,
}

/// The way from the unit `axis` of a cylinder or cone out to a line `ray` on its surface that runs from
/// the axis outward (a cone's side from its apex): the part of `ray` square to the axis, as a unit
/// vector. `None` for a line that runs along the axis, where it has no outward way.
#[must_use]
pub fn outward_way(ray: Vec3, axis: Vec3) -> Option<Vec3> {
    (ray - axis * ray.dot(axis)).normalized()
}

/// Whether `toward` faces a side of the unit `axis`: its part square to the axis, as a share of its
/// length, is longer than `tie`. False when `toward` is no direction.
#[must_use]
pub fn faces_a_side(toward: Vec3, axis: Vec3, tie: f64) -> bool {
    toward
        .normalized()
        .is_some_and(|t| (t - axis * t.dot(axis)).len() > tie)
}

/// Which of the two outline lines of a cylinder or a cone, facing the unit-or-not `ways` (outward from
/// the axis, square to it), the direction `toward` means: the line facing nearer it. `Tie` when the
/// two face as near as `tie` in their leans (cosines) toward it. `None` when `toward` is no direction.
#[must_use]
pub fn nearest_outline(ways: [Vec3; 2], toward: Vec3, tie: f64) -> Option<NearestOutline> {
    let toward = toward.normalized()?;
    let lean = ways[0].dot(toward) - ways[1].dot(toward);
    Some(if lean.abs() <= tie {
        NearestOutline::Tie
    } else {
        NearestOutline::Side(usize::from(lean < 0.0))
    })
}

/// Which of the two outline lines of a cylinder or a cone, facing `ways`, lies on the left (or on the
/// right) on a view with the unit axes `view_x` and `view_y`: travelling along the pair of lines (the
/// surface's `axis` as the view shows it) toward the view's right, or up for an upright pair, the left
/// is a quarter turn counter-clockwise of that. The index of the line facing most that way.
#[must_use]
pub fn outline_on_side(
    axis: Vec3,
    view_x: Vec3,
    view_y: Vec3,
    ways: [Vec3; 2],
    left: bool,
) -> usize {
    let (mut x, mut y) = (axis.dot(view_x), axis.dot(view_y));
    if x < -1e-9 || (x.abs() <= 1e-9 && y < 0.0) {
        (x, y) = (-x, -y);
    }
    let to_left = view_x * -y + view_y * x;
    let to_side = if left { to_left } else { -to_left };
    usize::from(ways[1].dot(to_side) > ways[0].dot(to_side))
}

/// Whether the axis `now` of a cylinder or a cone is the axis `saved` as a pair of outline lines was
/// picked on: their cosine is within `tol` of 1 (of -1 too when `reversible`, as a cylinder's two
/// lines are the same either way round). `None` when `saved` is no direction.
#[must_use]
pub fn axis_kept(saved: Vec3, now: Vec3, reversible: bool, tol: f64) -> Option<bool> {
    let saved = saved.normalized()?;
    let cos = if reversible {
        saved.dot(now).abs()
    } else {
        saved.dot(now)
    };
    Some(cos >= 1.0 - tol)
}

/// The angle of `off` (square to the axis) from the unit `radial` towards the unit `tangent`, on
/// the turn about the angle `near`: within a half turn of it.
fn angle_near(off: [f64; 3], radial: [f64; 3], tangent: [f64; 3], near: f64) -> f64 {
    on_turn_about(dot(off, tangent).det_atan2(dot(off, radial)), near)
}

/// The angle `a` on the turn about the angle `near`: whole turns added, within a half turn of it.
pub(crate) fn on_turn_about(a: f64, near: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let a = a - near;
    near + (a - tau * (a / tau).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    fn band(axis: [f64; 3], lo: f64, hi: f64) -> RadiusBand {
        RadiusBand {
            origin: [0.0; 3],
            axis,
            range: crate::interval::Interval { lo, hi },
        }
    }

    #[test]
    fn radius_band_boxes_straddling_inside_and_outside() {
        // About z, [3,4] x [0,0] has radial range [3,4].
        let d = box_axis_distances([0.0; 3], Z, [3.0, 0.0, -8.0], [4.0, 0.0, 9.0]).unwrap();
        assert!(d.lo <= 3.0 && d.lo > 2.9999999999999);
        assert!(d.hi >= 4.0 && d.hi < 4.0000000000001);
        for (lo, hi, rejected) in [
            ([3.0, 0.0, -8.0], [4.0, 0.0, 9.0], false),
            ([-1.0; 3], [1.0; 3], true), // maximum sqrt(2), inside radius 3.5
            ([5.0, 0.0, 0.0], [6.0, 1.0, 1.0], true),
        ] {
            assert_eq!(band(Z, 3.4, 3.6).excludes_box(lo, hi), rejected);
        }
        // Equality at either edge of the tolerance band must survive.
        for x in [3.0, 4.0] {
            assert!(!band(Z, 3.0, 4.0).excludes_box([x, 0.0, 0.0], [x, 0.0, 0.0]));
        }
    }

    #[test]
    fn tilted_axis_box_distance_encloses_hand_derived_range() {
        // The line (t,t,0); points (x,0,0), 2 <= x <= 4, have distance x/sqrt(2).
        let d = box_axis_distances([0.0; 3], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0], [4.0, 0.0, 0.0])
            .unwrap();
        assert!(d.lo <= 2.0_f64.sqrt() && d.lo > 2.0_f64.sqrt() - 1e-12);
        assert!(d.hi >= 8.0_f64.sqrt() && d.hi < 8.0_f64.sqrt() + 1e-12);
        assert!(band([1.0, 1.0, 0.0], 3.9, 4.1).excludes_box([2.0, 0.0, 0.0], [4.0, 0.0, 0.0]));
    }

    #[test]
    fn radius_band_uncertain_inputs_never_reject() {
        for axis in [[0.0; 3], [f64::NAN; 3], [f64::MAX; 3]] {
            assert!(!band(axis, 3.9, 4.1).excludes_box([0.0; 3], [1.0; 3]));
        }
    }

    #[test]
    fn a_circles_extreme_is_its_radius_out_along_the_direction_square_to_its_axis() {
        // A circle of radius 50 round z about (10, 0, 5) reaches x = 60 and x = -40.
        let centre = [10.0, 0.0, 5.0];
        assert_eq!(
            circle_extreme(centre, Z, 50.0, [1.0, 0.0, 0.0]),
            Some([60.0, 0.0, 5.0])
        );
        assert_eq!(
            circle_extreme(centre, Z, 50.0, [-3.0, 0.0, 0.0]),
            Some([-40.0, 0.0, 5.0])
        );
        // A direction tilted out of the circle's plane keeps only its part in that plane.
        let tilted = circle_extreme(centre, [0.0, 0.0, 2.0], 50.0, [0.0, 1.0, 1.0]);
        let off = tilted.map(|p| length(sub(p, [10.0, 50.0, 5.0])));
        assert!(off.is_some_and(|d| d < 1e-12), "{tilted:?}");
        // Along the axis every point is as far; no length, no radius or not finite: none.
        assert_eq!(circle_extreme(centre, Z, 50.0, Z), None);
        assert_eq!(circle_extreme(centre, Z, 50.0, [0.0; 3]), None);
        assert_eq!(
            circle_extreme(centre, [0.0; 3], 50.0, [1.0, 0.0, 0.0]),
            None
        );
        assert_eq!(circle_extreme(centre, Z, 0.0, [1.0, 0.0, 0.0]), None);
        assert_eq!(
            circle_extreme([f64::NAN, 0.0, 0.0], Z, 50.0, [1.0, 0.0, 0.0]),
            None
        );
        assert_eq!(
            circle_extreme(centre, Z, f64::INFINITY, [1.0, 0.0, 0.0]),
            None
        );
    }

    #[test]
    fn two_circles_are_one_with_one_centre_radius_and_axis_whichever_way_it_runs() {
        let (centre, tol) = ([10.0, 0.0, 5.0], 1e-6);
        let circle = (centre, Z, 50.0);
        assert!(circles_coincide(circle, circle, tol));
        assert!(circles_coincide(
            circle,
            (centre, [0.0, 0.0, -1.0], 50.0),
            tol
        ));
        assert!(circles_coincide(
            circle,
            ([10.0, 0.0, 5.0 + 5e-7], Z, 50.0 - 5e-7),
            tol
        ));
        // Another radius, a centre moved across the axis or along it, and another axis.
        assert!(!circles_coincide(circle, (centre, Z, 50.0 + 2e-6), tol));
        assert!(!circles_coincide(
            circle,
            ([10.0 + 2e-6, 0.0, 5.0], Z, 50.0),
            tol
        ));
        assert!(!circles_coincide(circle, ([10.0, 0.0, 6.0], Z, 50.0), tol));
        assert!(!circles_coincide(
            circle,
            (centre, [1.0, 0.0, 0.0], 50.0),
            tol
        ));
        assert!(!circles_coincide(circle, (centre, Z, f64::NAN), tol));
        assert!(!circles_coincide(
            circle,
            ([f64::NAN, 0.0, 5.0], Z, 50.0),
            tol
        ));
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
    fn a_point_beside_the_wall_lands_on_it_and_a_rim_pick_moves_in() {
        // radius 2 round z from 0 to 10: a pick at radius 4, height 4, lands at radius 2, height 4
        assert_eq!(
            wall_point([4.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, 10.0),
            Some([2.0, 0.0, 4.0])
        );
        // on the bottom rim (within 1e-3) or past the top: a tenth of at most 1 in from that rim
        assert_eq!(
            wall_point([0.0, 4.0, 0.0005], [0.0; 3], Z, 2.0, 0.0, 10.0),
            Some([0.0, 2.0, 0.1])
        );
        assert_eq!(
            wall_point([0.0, 4.0, 12.0], [0.0; 3], Z, 2.0, 0.0, 10.0),
            Some([0.0, 2.0, 9.9])
        );
        // a short wall of 0.5: 1% is 0.005, but at most 1e-3; the inset is 0.05
        assert_eq!(
            wall_point([1.0, 0.0, 0.0], [0.0; 3], Z, 1.0, 0.0, 0.5),
            Some([1.0, 0.0, 0.05])
        );
    }

    #[test]
    fn a_frame_turned_from_world_axes_turns_back_onto_them_exactly() {
        let u = 0.6131;
        let (s, c) = crate::det::sin_cos(u);
        // the plane's axes `a`, `b`, and the frame turned by `u` from them, as a cylinder's record
        // frame is built: y comes back with no rounding across it
        for (a, b) in [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ] {
            let x = add(scaled(a, c), scaled(b, s));
            let y = add(scaled(a, -s), scaled(b, c));
            let back = y_turned_back(x, y, u);
            for (got, want) in back.into_iter().zip(b) {
                if want == 0.0 {
                    assert_eq!(got, 0.0, "{a:?} {b:?}: {back:?}");
                } else {
                    assert!((got - want).abs() <= f64::EPSILON, "{a:?} {b:?}: {back:?}");
                }
            }
        }
        // a frame off the world axes turns back within a rounding of its plane's y
        let (a, b) = ([0.6, 0.8, 0.0], [0.0, 0.0, 1.0]);
        let back = y_turned_back(
            add(scaled(a, c), scaled(b, s)),
            add(scaled(a, -s), scaled(b, c)),
            u,
        );
        assert!(
            back.into_iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-15),
            "{back:?}"
        );
    }

    #[test]
    fn a_frame_on_the_axis_says_which_way_its_own_axis_points() {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let point = [2.0, 3.0, -7.0];
        // on the line through `point` along z: its axis x × y along z, y × x against it
        assert_eq!(
            frame_on_axis([2.0, 3.0, 5.0], x, y, point, Z, 1e-9),
            Some(false)
        );
        assert_eq!(
            frame_on_axis([2.0, 3.0, 5.0], y, x, point, Z, 1e-9),
            Some(true)
        );
        // beside the line, or its axis (z × y = -x) square to it
        assert_eq!(frame_on_axis([2.0, 3.1, 5.0], x, y, point, Z, 1e-9), None);
        assert_eq!(frame_on_axis([2.0, 3.0, 5.0], Z, y, point, Z, 1e-9), None);
        // within `off` of the line
        assert_eq!(
            frame_on_axis([2.0, 3.0 + 1e-7, 5.0], x, y, point, Z, 1e-6),
            Some(false)
        );
    }

    #[test]
    fn on_the_axis_or_with_no_wall_there_is_none() {
        assert_eq!(
            wall_point([0.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, 10.0),
            None
        );
        assert_eq!(
            wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 3.0, 3.0),
            None
        );
        assert_eq!(
            wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, f64::NAN, 3.0),
            None
        );
        assert_eq!(
            wall_point([5.0, 0.0, 4.0], [0.0; 3], Z, 2.0, 0.0, f64::INFINITY),
            None
        );
    }

    #[test]
    fn the_half_width_is_the_wider_side_along_the_reading_direction() {
        let (c, lo, hi) = ([1.0, 2.0], [-3.0, -1.0], [2.0, 9.0]);
        assert_eq!(region_half_width(c, lo, hi, false), 4.0);
        assert_eq!(region_half_width(c, lo, hi, true), 7.0);
    }

    #[test]
    fn profiles_stack_only_where_the_plane_is_square_to_the_axis() {
        // x runs round the wall: what differs in y is lost.
        let apart = [[0.0, 8.0], [0.0, -10.0]];
        let level = [[-5.0, 8.0], [5.0, 8.0]];
        let stacks =
            |rise, centres: &[[f64; 2]]| stacks_at_one_height(rise, [1.0, 0.0], centres, 1e-6);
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
        assert!(
            b[0].abs() < 1e-15 && (b[1] - quarter).abs() < 1e-15 && b[2] == 1.0 && b[3] == 3.0,
            "{b:?}"
        );
        // Taken on the turn about `near`: a whole turn on, the box is a turn on.
        let tau = std::f64::consts::TAU;
        let c = hull_round_axis(&pts, o, Z, x, y, tau).unwrap();
        assert!(
            (c[0] - tau).abs() < 1e-12 && (c[1] - tau - quarter).abs() < 1e-12,
            "{c:?}"
        );
        // Across the angle pi: one wedge about pi, not split there.
        let back = [[-1.0, 0.1, 0.0], [-1.0, -0.1, 0.0]];
        let d = hull_round_axis(&back, o, Z, x, y, std::f64::consts::PI).unwrap();
        assert!(
            d[0] < std::f64::consts::PI && d[1] > std::f64::consts::PI && d[1] - d[0] < 0.3,
            "{d:?}"
        );
        // A wedge of a half turn or more, a point on the axis, no points or a NaN: no box.
        assert!(hull_round_axis(&[[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[[1.0, 0.0, 0.0], [0.0, 0.0, 4.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&[[f64::NAN, 1.0, 0.0]], o, Z, x, y, 0.0).is_none());
        assert!(hull_round_axis(&pts, o, Z, x, y, f64::INFINITY).is_none());
    }

    const V: fn(f64, f64, f64) -> Vec3 = Vec3::new;

    /// A cone side leaning 45 degrees from a +Z axis, toward +X, has outward way +X; one along the axis none.
    #[test]
    fn a_line_on_the_surface_leans_outward_from_the_axis() {
        let z = V(0.0, 0.0, 1.0);
        assert_eq!(outward_way(V(2.0, 0.0, 2.0), z), Some(V(1.0, 0.0, 0.0)));
        assert_eq!(outward_way(V(0.0, 0.0, 3.0), z), None);
    }

    /// A direction along the axis faces no side; one across it, or leaning off it by more than the tie, does.
    #[test]
    fn a_direction_along_the_axis_faces_no_side() {
        let z = V(0.0, 0.0, 1.0);
        assert!(!faces_a_side(V(0.0, 0.0, 5.0), z, 1e-6));
        assert!(!faces_a_side(V(0.0, 0.0, -1.0), z, 1e-6));
        assert!(!faces_a_side(V(1e-9, 0.0, 1.0), z, 1e-6));
        assert!(!faces_a_side(V(0.0, 0.0, 0.0), z, 1e-6));
        assert!(faces_a_side(V(1.0, 0.0, 0.0), z, 1e-6));
        assert!(faces_a_side(V(1.0, 0.0, 1.0), z, 1e-6));
    }

    /// Lines facing +X and -X: a direction near +X means the first, near -X the second, square to both is a tie.
    #[test]
    fn a_direction_picks_the_outline_facing_nearer_it() {
        let ways = [V(1.0, 0.0, 0.0), V(-1.0, 0.0, 0.0)];
        assert_eq!(
            nearest_outline(ways, V(5.0, 1.0, 0.0), 1e-6),
            Some(NearestOutline::Side(0))
        );
        assert_eq!(
            nearest_outline(ways, V(-0.2, 1.0, 0.0), 1e-6),
            Some(NearestOutline::Side(1))
        );
        assert_eq!(
            nearest_outline(ways, V(0.0, 1.0, 0.0), 1e-6),
            Some(NearestOutline::Tie)
        );
        assert_eq!(nearest_outline(ways, V(0.0, 0.0, 0.0), 1e-6), None);
    }

    /// A rod along X on a view with x = X, y = Y: its left is +Y, so of lines facing +Y and -Y the first is
    /// on the left; turned over (axis -X) the pair reads the same way; upright (axis Y), the left is -X.
    #[test]
    fn the_left_and_right_outline_follow_the_way_the_pair_runs_on_the_view() {
        let (x, y) = (V(1.0, 0.0, 0.0), V(0.0, 1.0, 0.0));
        let ways = [V(0.0, 1.0, 0.0), V(0.0, -1.0, 0.0)];
        assert_eq!(outline_on_side(x, x, y, ways, true), 0);
        assert_eq!(outline_on_side(x, x, y, ways, false), 1);
        assert_eq!(outline_on_side(-x, x, y, ways, true), 0);
        let across = [V(1.0, 0.0, 0.0), V(-1.0, 0.0, 0.0)];
        assert_eq!(outline_on_side(y, x, y, across, true), 1);
        assert_eq!(outline_on_side(y, x, y, across, false), 0);
    }

    /// A cylinder's axis reads either way round; a cone's reversed taper is another shape; a turn is another.
    #[test]
    fn a_saved_axis_is_kept_only_while_the_shape_is_not_turned() {
        let z = V(0.0, 0.0, 1.0);
        assert_eq!(axis_kept(V(0.0, 0.0, 4.0), z, false, 1e-9), Some(true));
        assert_eq!(axis_kept(-z, z, true, 1e-9), Some(true));
        assert_eq!(axis_kept(-z, z, false, 1e-9), Some(false));
        assert_eq!(axis_kept(V(0.001, 0.0, 1.0), z, true, 1e-9), Some(false));
        assert_eq!(axis_kept(V(0.0, 0.0, 0.0), z, true, 1e-9), None);
    }
}
