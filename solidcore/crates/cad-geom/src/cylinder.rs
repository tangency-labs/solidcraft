//! Points on a cylinder's wall, and the frame it was built on, on `[x, y, z]` points.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length_and_unit, length_squared, scaled, sub, unit};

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
        let a = dot(off, tangent).det_atan2(dot(off, radial)) - near;
        let a = near + (a - tau * (a / tau).round());
        b = [b[0].min(a), b[1].max(a), b[2].min(h), b[3].max(h)];
    }
    (b[1] - b[0] < std::f64::consts::PI && b.iter().all(|v| v.is_finite())).then_some(b)
}

/// The rays from a cylinder's axis, between a plane that touches the cylinder along a line and a
/// cylinder of another radius round the same axis, unrolled flat. The ray `φ` round the axis from
/// the touching line meets the plane `radius tan φ` past that line, and lands `unrolled φ` past it
/// on the other cylinder laid flat. Each way is the other's inverse: a point is carried across and
/// back along the same ray. A curve is carried across within the bounds on each way's derivatives
/// ([`TangentRays::unrolled_bounds`], [`TangentRays::on_plane_bounds`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TangentRays {
    radius: f64,
    unrolled: f64,
}

impl TangentRays {
    /// The rays of a cylinder of `radius`, and the coaxial one of radius `unrolled`. `None` unless
    /// both are positive and finite.
    #[must_use]
    pub fn new(radius: f64, unrolled: f64) -> Option<Self> {
        let fine = |r: f64| r > 0.0 && r.is_finite();
        (fine(radius) && fine(unrolled)).then_some(Self { radius, unrolled })
    }

    /// Where the ray that meets the plane `past` the touching line lands on the unrolled
    /// cylinder, past the same line: `unrolled atan(past / radius)`.
    #[must_use]
    pub fn unrolled(&self, past: f64) -> f64 {
        self.unrolled * (past / self.radius).det_atan()
    }

    /// How fast [`TangentRays::unrolled`] moves at `past`, a unit along the plane:
    /// `unrolled / (radius (1 + x²))`, `x = past / radius`.
    #[must_use]
    pub fn unrolled_rate(&self, past: f64) -> f64 {
        let x = past / self.radius;
        self.unrolled / self.radius / (1.0 + x * x)
    }

    /// Where the ray that lands `arc` past the touching line on the unrolled cylinder meets the
    /// plane, past the same line: `radius tan(arc / unrolled)`. `None` for a ray a quarter turn
    /// or more round, which never meets the plane.
    #[must_use]
    pub fn on_plane(&self, arc: f64) -> Option<f64> {
        let phi = arc / self.unrolled;
        (phi.abs() < std::f64::consts::FRAC_PI_2).then(|| self.radius * phi.det_tan())
    }

    /// How fast [`TangentRays::on_plane`] moves at `arc`, a unit along the unrolled cylinder:
    /// `radius (1 + s²) / unrolled`, `s` the tangent of the ray's angle. `None` where
    /// [`TangentRays::on_plane`] is.
    #[must_use]
    pub fn on_plane_rate(&self, arc: f64) -> Option<f64> {
        let s = self.on_plane(arc)? / self.radius;
        Some(self.radius / self.unrolled * (1.0 + s * s))
    }

    /// Bounds on the sizes of [`TangentRays::unrolled`]'s first four derivatives, anywhere: its
    /// `k`th is `unrolled / radius^k` times atan's, which is at most 1, 3√3/8, 2 and, the fourth,
    /// 24x(1 − x²)/(1 + x²)⁴ at x² = 1 − 2/√5. To the rounding of a few operations: a caller that
    /// must hold them for sure rounds them out.
    #[must_use]
    pub fn unrolled_bounds(&self) -> [f64; 4] {
        let (k, r) = (self.unrolled / self.radius, self.radius);
        let x2 = 1.0 - 2.0 / 5f64.sqrt();
        let fourth = 24.0 * x2.sqrt() * (1.0 - x2) / (1.0 + x2).det_powi(4);
        [
            k,
            k / r * 3.0 * 3f64.sqrt() / 8.0,
            k / (r * r) * 2.0,
            k / (r * r * r) * fourth,
        ]
    }

    /// Bounds on the sizes of [`TangentRays::on_plane`]'s first four derivatives over the arcs
    /// within `reach` of the touching line. Its `k`th is `radius / unrolled^k` times tan's, which
    /// with `s = tan φ` is `1 + s²`, `2s(1 + s²)`, `2(1 + s²)(1 + 3s²)` and `8s(1 + s²)(2 + 3s²)`:
    /// each grows with `|φ|`, so it is largest at the reach. To the rounding of a few operations,
    /// as [`TangentRays::unrolled_bounds`]. `None` for a reach of a quarter turn or more.
    #[must_use]
    pub fn on_plane_bounds(&self, reach: f64) -> Option<[f64; 4]> {
        let s = self.on_plane(reach.abs())? / self.radius;
        let c = 1.0 + s * s;
        let (k, n) = (self.radius / self.unrolled, self.unrolled);
        Some([
            k * c,
            k / n * 2.0 * s * c,
            k / (n * n) * 2.0 * c * (1.0 + 3.0 * s * s),
            k / (n * n * n) * 8.0 * s * c * (2.0 + 3.0 * s * s),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::length;

    /// A bend's rays: the plate's surface on the outside of a 90° bend of radius 2 in 2 mm sheet
    /// (radius 4), and the neutral surface at K 0.44 (radius 2.88).
    fn bend() -> TangentRays {
        TangentRays::new(4.0, 2.88).unwrap()
    }

    #[test]
    fn a_ray_meets_the_plane_at_the_tangent_of_its_angle_and_the_unrolled_cylinder_at_its_arc() {
        let rays = bend();
        let eighth = std::f64::consts::FRAC_PI_4;
        // The ray 45° round meets the plane one radius past the touching line.
        assert!((rays.unrolled(4.0) - 2.88 * eighth).abs() <= 1e-15);
        assert!((rays.on_plane(2.88 * eighth).unwrap() - 4.0).abs() <= 1e-14);
        // 3 past it: the ray atan(3/4) = 36.87° round.
        assert!((rays.unrolled(3.0) - 2.88 * 0.75f64.det_atan()).abs() <= 1e-15);
        assert_eq!(rays.unrolled(0.0), 0.0);
        assert_eq!(rays.on_plane(0.0), Some(0.0));
    }

    #[test]
    fn each_way_is_the_others_inverse_and_their_rates_are_reciprocal() {
        let rays = bend();
        for k in -40..=40 {
            let past = f64::from(k) * 0.25;
            let arc = rays.unrolled(past);
            let back = rays.on_plane(arc).unwrap();
            assert!(
                (back - past).abs() <= 1e-13 * past.abs().max(1.0),
                "{past} -> {arc} -> {back}"
            );
            let product = rays.unrolled_rate(past) * rays.on_plane_rate(arc).unwrap();
            assert!((product - 1.0).abs() <= 1e-13, "{past}: {product}");
        }
    }

    #[test]
    fn the_bounds_hold_the_rates_and_the_inverses_are_reached_at_the_reach() {
        let rays = bend();
        let [first, ..] = rays.unrolled_bounds();
        assert!((first - 2.88 / 4.0).abs() <= 1e-15);
        for k in -40..=40 {
            assert!(rays.unrolled_rate(f64::from(k) * 0.5) <= first);
        }
        // Half the zone of a 90° bend: the ray 45° round, where tan's rates are 2, 4, 16, 80.
        let reach = 2.88 * std::f64::consts::FRAC_PI_4;
        let b = rays.on_plane_bounds(reach).unwrap();
        let (k, n) = (4.0 / 2.88, 2.88);
        let want = [
            k * 2.0,
            k / n * 4.0,
            k / (n * n) * 16.0,
            k / (n * n * n) * 80.0,
        ];
        for (got, want) in b.iter().zip(want) {
            assert!((got - want).abs() <= 1e-12 * want, "{got} vs {want}");
        }
        assert!((b[0] - rays.on_plane_rate(reach).unwrap()).abs() <= 1e-14);
        // The second derivative there, by the rates on either side of it.
        let h = 1e-6;
        let second = (rays.on_plane_rate(reach + h).unwrap()
            - rays.on_plane_rate(reach - h).unwrap())
            / (2.0 * h);
        assert!((second - b[1]).abs() <= 1e-6 * b[1], "{second} vs {}", b[1]);
        // Nearer the touching line, every bound is smaller; any arc within the reach is held.
        let near = rays.on_plane_bounds(reach / 2.0).unwrap();
        assert!(near.iter().zip(&b).all(|(n, f)| n < f));
        for k in -20..=20 {
            assert!(
                rays.on_plane_rate(reach * f64::from(k) / 20.0).unwrap() <= b[0] * (1.0 + 1e-15)
            );
        }
    }

    #[test]
    fn no_rays_without_two_radii_and_none_reach_the_plane_a_quarter_turn_round() {
        assert_eq!(TangentRays::new(0.0, 1.0), None);
        assert_eq!(TangentRays::new(1.0, f64::INFINITY), None);
        assert_eq!(TangentRays::new(-1.0, 1.0), None);
        let rays = bend();
        let quarter = 2.88 * std::f64::consts::FRAC_PI_2;
        assert_eq!(rays.on_plane(quarter), None);
        assert_eq!(rays.on_plane(-quarter * 1.5), None);
        assert_eq!(rays.on_plane_rate(quarter), None);
        assert_eq!(rays.on_plane_bounds(quarter), None);
        assert!(rays.on_plane_bounds(quarter * 0.999).is_some());
    }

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
}
