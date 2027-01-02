//! Points on a cylinder's wall, and the frame it was built on, on `[x, y, z]` points.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length, length_and_unit, length_squared, scaled, sub, unit};

mod fit;
pub mod pivot;

pub use fit::{CylinderFit, fit_along};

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
    let least = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let beside = add(
        add(axis_point, scaled(axis, along)),
        unit(cross(axis, least))?,
    );
    let wall = wall_point(beside, axis_point, axis, radius, start, end)?;
    Some(((along - start).abs().min((end - along).abs()), wall))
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

/// The turn about a wall's axis that brings the middle of `angles`, the wall's first and last, to
/// the middle of `sides`, two places round the wall given as lengths along it at `radius`.
#[must_use]
pub fn turn_to_middle([from, to]: [f64; 2], radius: f64, [first, last]: [f64; 2]) -> f64 {
    0.5 * (from + to) / radius - 0.5 * (first + last)
}

/// The ends of two strokes that cross in `p`, one round the wall and one along it, each reaching
/// `arm` to both sides.
#[must_use]
pub fn cross_at([x, y]: [f64; 2], arm: f64) -> [[[f64; 2]; 2]; 2] {
    [[[x - arm, y], [x + arm, y]], [[x, y - arm], [x, y + arm]]]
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

/// Whether the plane through `point` with normal `normal` is made, where it cuts a cylinder's
/// wall, of lines that run square through that wall: the plane is square to the axis (its normal
/// runs along `axis`), or it holds the axis (its normal is square to `axis`, and `origin`, a
/// point of the axis, lies within `near` of it). Directions are read within `angle` radians.
/// False for a normal or an axis of no length, and for numbers that are not finite.
#[must_use]
pub fn plane_square_through_wall(
    point: [f64; 3],
    normal: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    near: f64,
) -> bool {
    let (Some((_, n)), Some((_, a))) = (length_and_unit(normal), length_and_unit(axis)) else {
        return false;
    };
    // A plane square to the axis is told by its normal alone: a point that is no number would pass.
    let numbers = [angle, near];
    if !point
        .iter()
        .chain(&origin)
        .chain(&numbers)
        .all(|v| v.is_finite())
    {
        return false;
    }
    // The cosine and the sine of the angle between the normal and the axis.
    let (along, off) = (
        dot(n, a).abs(),
        length_and_unit(cross(n, a)).map_or(0.0, |x| x.0),
    );
    let slack = angle.det_sin();
    off <= slack || (along <= slack && dot(sub(origin, point), n).abs() <= near)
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

    const PIN: pivot::PinInBore = pivot::PinInBore {
        pin_radius: 4.9,
        pin_half_length: 15.0,
        bore_radius: 5.0,
        plate_half_thickness: 5.0,
    };

    #[test]
    fn pivot_first_contact_between_clear_samples() {
        use crate::interval::{Ivl, sin_cos_certified};
        use pivot::Contact;

        let path = Ivl::new(0.0, 1.0);
        let pi = std::f64::consts::PI;
        let pi = Ivl::checked(pi, pi);
        let swing = |t: Ivl| {
            let (sine, _) = sin_cos_certified(pi * t);
            // On [0, pi] this also bounds a span too wide for quadrant reduction.
            Ivl::new(sine.lo.max(0.0), sine.hi.min(1.0)) * (pi / Ivl::from(150.0))
        };
        for t in [0.0, 1.0] {
            let gap = PIN.rim_margin(swing(Ivl::from(t))).unwrap().margin;
            assert!(gap.lo > 0.09999999 && gap.hi < 0.10000001);
        }
        let middle = PIN.rim_margin(swing(Ivl::from(0.5))).unwrap().margin;
        assert!(middle.lo > -0.005809 && middle.hi < -0.005808);
        let samples = |t: Ivl| (t.lo == t.hi).then(|| swing(t));
        assert!(matches!(
            PIN.first_contact(path, 1e-7, 256, samples),
            Ok(Contact::Unverified(t)) if t == path
        ));

        let Contact::First { travel, bounds } = PIN
            .first_contact(path, 1e-7, 256, |t| Some(swing(t)))
            .unwrap()
        else {
            panic!("the outward swing must reach the rim");
        };
        // Solve sqrt(50) cos(theta + pi/4) = 4.9, then invert the rising sine.
        let angle = crate::det::acos(4.9 / 50.0_f64.sqrt()) - std::f64::consts::FRAC_PI_4;
        let first = crate::det::asin(angle / 1.2_f64.to_radians()) / std::f64::consts::PI;
        assert!(travel.lo <= first && first <= travel.hi && travel.hi - travel.lo <= 1e-7);
        assert!(bounds.tilt.lo <= angle && angle <= bounds.tilt.hi);
        assert!(bounds.margin.lo <= 0.0 && bounds.margin.hi >= 0.0);
        for ((rim, pin), point) in bounds.rim.into_iter().zip(bounds.pin).zip([5.0, 0.0, 5.0]) {
            assert_eq!(rim, Ivl::from(point));
            assert!(pin.lo <= point && point <= pin.hi);
        }
        assert!(matches!(
            PIN.first_contact(path, 1e-7, 256, |t| Some(swing(t).mul_f64(0.5))),
            Ok(Contact::Clear)
        ));
    }

    #[test]
    fn pivot_signed_turns_and_finite_witnesses() {
        use crate::interval::Ivl;
        use pivot::Contact;

        // A different aspect ratio, a non-unit range and a turn towards -X.
        let pin = pivot::PinInBore {
            pin_radius: 2.0,
            pin_half_length: 8.0,
            bore_radius: 2.5,
            plate_half_thickness: 3.0,
        };
        let path = Ivl::new(2.0, 4.0);
        let turn = |t: Ivl| Some((t - Ivl::from(2.0)).mul_f64(-0.1));
        let Contact::First { travel, bounds } = pin.first_contact(path, 1e-8, 200, turn).unwrap()
        else {
            panic!("the turn must reach the negative rim");
        };
        let angle = crate::det::acos(2.0 / 15.25_f64.sqrt()) - crate::det::atan2(3.0, 2.5);
        let first = 2.0 + angle * 10.0;
        assert!(travel.lo <= first && first <= travel.hi && travel.hi - travel.lo <= 1e-8);
        assert_eq!(bounds.rim, [-2.5, 0.0, 3.0].map(Ivl::from));
        let [x, _, z] = pin.rim_margin(Ivl::from(-0.1)).unwrap().pin.map(Ivl::mid);
        let (s, c) = crate::det::sin_cos(-0.1);
        assert!(((x * c - z * s).abs() - 2.0).abs() < 1e-12);
        assert!((x * s + z * c).abs() < 8.0);
        assert!(((x + 2.5) * s + (z - 3.0) * c).abs() < 1e-12);
        assert!(matches!(
            pin.first_contact(path, 1e-8, 2, turn),
            Ok(Contact::Unverified(t)) if t == path
        ));
        assert!(matches!(
            pin.first_contact(Ivl::new(3.9, 4.0), 1e-8, 2, turn),
            Ok(Contact::Initial(at)) if at.margin.hi < 0.0
        ));
    }

    #[test]
    fn pivot_keeps_the_clear_prefix_when_the_endpoint_bound_is_wider() {
        use crate::interval::Ivl;
        use pivot::{Contact, Refusal};

        // At t/16 radians the first quarter is clear, and the pin overlaps at t = 1/2.
        // Only the point query there gives a coarser enclosure than the span does.
        let path = Ivl::new(0.0, 1.0);
        let tilt = |t: Ivl| t.mul_f64(1.0 / 16.0);
        let end = Ivl::from(0.5);
        let wide = Ivl::new(0.0, 0.9);
        assert!(PIN.rim_margin(tilt(Ivl::new(0.0, 0.25))).unwrap().margin.lo > 0.0);
        assert!(PIN.rim_margin(tilt(end)).unwrap().margin.hi < 0.0);
        assert_eq!(PIN.rim_margin(wide).unwrap_err(), Refusal::OutsideRimModel);

        let search = |last| {
            PIN.first_contact(path, 0.3, 32, |t| {
                Some(if t == end { last } else { tilt(t) })
            })
        };
        assert!(matches!(
            search(wide).unwrap(),
            Contact::Unverified(rest) if rest == Ivl::new(0.25, 1.0)
        ));
        assert_eq!(search(Ivl::whole()).unwrap_err(), Refusal::Tilt);
        assert_eq!(
            PIN.first_contact(path, 0.3, 32, |_| Some(wide))
                .unwrap_err(),
            Refusal::OutsideRimModel
        );
    }

    #[test]
    fn pivot_refuses_invalid_or_unproved_geometry() {
        use crate::interval::Ivl;
        use pivot::{Contact, PinInBore, Refusal};

        let zero = Ivl::from(0.0);
        let path = Ivl::new(0.0, 1.0);
        let flush = PinInBore {
            pin_radius: 5.0,
            ..PIN
        };
        assert!(matches!(
            flush.first_contact(path, 0.01, 1, |_| Some(zero)),
            Ok(Contact::Initial(at)) if at.margin == zero
        ));
        for value in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            let bad = PinInBore {
                pin_radius: value,
                ..PIN
            };
            assert_eq!(bad.rim_margin(zero).unwrap_err(), Refusal::Dimensions);
            assert_eq!(
                PIN.first_contact(path, value, 2, |_| Some(zero))
                    .unwrap_err(),
                Refusal::Travel
            );
        }
        for tilt in [Ivl::whole(), Ivl::new(1.0, 0.0), Ivl::from(f64::NAN)] {
            assert_eq!(PIN.rim_margin(tilt).unwrap_err(), Refusal::Tilt);
        }
        let short = PinInBore {
            pin_half_length: 5.05,
            ..PIN
        };
        assert!(short.rim_margin(zero).is_ok());
        assert_eq!(
            short.rim_margin(Ivl::from(0.02)).unwrap_err(),
            Refusal::OutsideRimModel
        );
        assert_eq!(
            PIN.rim_margin(Ivl::from(0.9)).unwrap_err(),
            Refusal::OutsideRimModel
        );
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
            assert!(
                (r - 4.2).abs() < 1e-12 && (w[2] - wall_z).abs() < 1e-12,
                "{w:?} at {z}"
            );
        }
        for p in [
            [12.01, 12.0, 0.0],
            [12.0, 12.0, -0.01],
            [12.0, 12.0, 12.01],
            [f64::NAN, 12.0, 0.0],
        ] {
            assert!(near(p).is_none(), "{p:?}");
        }
        // along X the wall's point is taken square to the other axis
        let (_, w) = rim_centred_near(
            [3.0, 0.0, 0.0],
            [0.0; 3],
            [1.0, 0.0, 0.0],
            2.0,
            [0.0, 3.0],
            1e-3,
        )
        .unwrap();
        assert!((length([0.0, w[1], w[2]]) - 2.0).abs() < 1e-12, "{w:?}");
    }

    fn section(radius: f64, height: f64, step: f64) -> Vec<[f64; 3]> {
        (0..24)
            .map(|i| {
                let (s, c) = crate::det::sin_cos(f64::from(i) * step);
                [12.0 + radius * c, 12.0 + radius * s, height]
            })
            .collect()
    }

    #[test]
    fn two_rings_keep_the_error_of_a_single_radius() {
        let pitch = std::f64::consts::TAU / 24.0;
        let mut points = section(3.02, 2.0, pitch);
        points.extend(section(3.04, 8.0, pitch));
        let fit = fit_along(&points, Z).unwrap();
        assert_eq!(fit.count, 48);
        assert!(length(sub(fit.origin, [12.0, 12.0, 2.0])) < 1e-11);
        assert!((fit.radius - 3.03).abs() < 1e-11);
        assert!((fit.rms - 0.01).abs() < 1e-11);
        let [lo, hi] = fit.residual_range;
        assert!((lo + 0.01).abs() < 1e-11 && (hi - 0.01).abs() < 1e-11);
        assert!((fit.span - 23.0 * pitch).abs() < 1e-11);
        assert!((fit.radius_noise_factor - 1.0 / 48.0_f64.sqrt()).abs() < 1e-11);
    }

    #[test]
    fn a_short_arc_amplifies_noise_even_on_an_exact_circle() {
        let span = std::f64::consts::FRAC_PI_6;
        let points = section(3.04, 8.0, span / 23.0);
        let fit = fit_along(&points, Z).unwrap();
        assert!((fit.radius - 3.04).abs() < 1e-10);
        assert!(fit.rms < 1e-11);
        assert!((fit.span - span).abs() < 1e-10);
        // For a symmetric arc, eliminating the centre leaves the constant
        // column minus its projection on the cosine column (sine is odd).
        let cosines = (0..24).map(|i| crate::det::cos(span * (f64::from(i) / 23.0 - 0.5)));
        let sum = cosines.clone().sum::<f64>();
        let squares = cosines.map(|c| c * c).sum::<f64>();
        let expected = 1.0 / (24.0 - sum * sum / squares).sqrt();
        assert!(fit.radius_noise_factor > 18.0);
        assert!((fit.radius_noise_factor - expected).abs() < 1e-8);
    }

    #[test]
    fn fit_uses_the_supplied_direction_in_a_translated_frame() {
        let base = [1e6, -2e6, 3e6];
        let axis = [0.6, 0.0, 0.8];
        let mut points = Vec::new();
        for height in [-2.0, 2.0] {
            for radial in [
                [4.0, 0.0, -3.0],
                [-4.0, 0.0, 3.0],
                [0.0, 5.0, 0.0],
                [0.0, -5.0, 0.0],
            ] {
                points.push(add(base, add(scaled(axis, height), radial)));
            }
        }
        let fit = fit_along(&points, [3.0, 0.0, 4.0]).unwrap();
        assert!(length(sub(fit.axis, axis)) < 1e-12);
        assert!(length(sub(fit.origin, add(base, scaled(axis, -2.0)))) < 1e-8);
        assert!((fit.radius - 5.0).abs() < 1e-8 && fit.rms < 1e-8);
    }

    #[test]
    fn fit_refuses_a_missing_direction_or_singular_projection() {
        let points = section(2.0, 0.0, 0.1);
        assert!(fit_along(&points, [0.0; 3]).is_none());
        assert!(fit_along(&points, [1.0, f64::INFINITY, 0.0]).is_none());
        assert!(fit_along(&[], Z).is_none());
        assert!(fit_along(&points[..2], Z).is_none());
        assert!(fit_along(&[[1.0; 3]; 4], Z).is_none());
        let line = [[0.0; 3], [1.0, 0.0, 2.0], [2.0, 0.0, 7.0]];
        assert!(fit_along(&line, Z).is_none());
        let mut invalid = points;
        invalid[0][2] = f64::NAN;
        assert!(fit_along(&invalid, Z).is_none());
    }

    #[test]
    fn asymmetric_noise_moves_the_algebraic_seed_but_not_the_radial_fit() {
        // Only the two +X distances vary. Their errors cancel at the true
        // centre, whereas their squared distances have a positive bias.
        let points = [
            [4.5, 0.0, 0.0],
            [5.5, 0.0, 1.0],
            [-5.0, 0.0, 0.0],
            [0.0, 5.0, 0.0],
            [0.0, -5.0, 0.0],
        ];
        let fit = fit_along(&points, Z).unwrap();
        assert!(length(fit.origin) < 1e-10);
        assert!((fit.radius - 5.0).abs() < 1e-10);
        assert!((fit.rms - 0.1_f64.sqrt()).abs() < 1e-10);
    }

    #[test]
    fn a_fit_is_a_minimum_of_the_radial_error_not_a_saddle() {
        // By hand, for (±1, 0) and (0, ±b): the centre of symmetry has no first derivative,
        // the radius (1 + b) / 2 and the errors ±(b - 1) / 2. Along y, half the second
        // derivative of the squared error is 2 - (b - 1) = 3 - b: a minimum below b = 3 and
        // a saddle above it.
        let pairs = |b: f64| {
            [
                [1.0, 0.0, 0.0],
                [-1.0, 0.0, 1.0],
                [0.0, b, 0.0],
                [0.0, -b, 1.0],
            ]
        };
        for b in [1.0, 2.5, 2.9] {
            let fit = fit_along(&pairs(b), Z).unwrap();
            assert!(length(fit.origin) < 1e-12, "{b}: {:?}", fit.origin);
            assert!((fit.radius - 0.5 * (1.0 + b)).abs() < 1e-12, "{b}");
            assert!((fit.rms - 0.5 * (b - 1.0)).abs() < 1e-12, "{b}");
        }
        for b in [3.1, 5.0] {
            assert!(fit_along(&pairs(b), Z).is_none(), "{b}");
        }
        // Two short arcs across from each other: the errors are small, 0.0156 at a radius of 1.
        let (x, y) = (0.984375, 0.0009765625);
        let arcs = [
            [1.015625, 0.0, 0.0],
            [-1.015625, 0.0, 0.0],
            [x, y, 0.0],
            [-x, -y, 0.0],
        ];
        assert!(fit_along(&arcs, Z).is_none());
    }

    #[test]
    fn a_fit_far_from_the_origin_is_told_for_the_axis_it_returns_or_refused() {
        let square = |at: f64, side: f64| {
            [
                [at, at, 0.0],
                [at + side, at, 0.0],
                [at, at + side, 0.0],
                [at + side, at + side, 0.0],
            ]
        };
        for at in [0.0, 1e6] {
            let fit = fit_along(&square(at, 2.0), Z).unwrap();
            assert!(length(sub(fit.origin, [at + 1.0, at + 1.0, 0.0])) < 1e-9);
            assert!((fit.radius - 2.0_f64.sqrt()).abs() < 1e-9 && fit.rms < 1e-9);
        }
        // Coordinates at 2^53 are 2 apart: the centre would be rounded onto the first corner.
        assert!(fit_along(&square(9007199254740992.0, 2.0), Z).is_none());
        // At 2^20 they are 2^-32 apart, and a side of 1 + 2^-32 has its middle halfway between
        // two of them. Each coordinate of the centre is 2^-33 off, along one diagonal: two
        // corners are 2^-33 √2 nearer or farther, the others as far, and the RMS is 2^-33.
        let grid = 1.0 / 4294967296.0;
        let fit = fit_along(&square(1048576.0, 1.0 + grid), Z).unwrap();
        assert!((fit.rms - 0.5 * grid).abs() < 1e-14, "{}", fit.rms);
        assert!((fit.radius - 0.5_f64.sqrt()).abs() < 1e-9);
    }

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
    fn a_plane_square_to_the_axis_or_holding_it_runs_square_through_the_wall() {
        let square = |point, normal| {
            plane_square_through_wall(point, normal, [1.0, 2.0, 3.0], Z, 1e-4, 1e-6)
        };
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
        let level =
            |origin, angle, near| plane_square_through_wall([0.0; 3], Z, origin, Z, angle, near);
        assert!(level([0.0; 3], 1e-4, 1e-6));
        assert!(!level([f64::NAN; 3], 1e-4, 1e-6));
        assert!(!level([0.0; 3], f64::NAN, 1e-6));
        assert!(!level([0.0; 3], 1e-4, f64::NAN));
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
    fn a_wall_is_turned_to_the_middle_of_what_lies_on_it() {
        // From 20 to 40 round a wall of radius 10 is from 2 to 4 radians; its own middle is at 0.5.
        assert!((turn_to_middle([20.0, 40.0], 10.0, [0.0, 1.0]) - 2.5).abs() < 1e-15);
        assert!((turn_to_middle([-5.0, 5.0], 10.0, [-1.0, 3.0]) + 1.0).abs() < 1e-15);
    }

    #[test]
    fn the_strokes_of_a_cross_meet_in_its_middle() {
        let [round, along] = cross_at([3.0, -2.0], 0.5);
        assert_eq!(round, [[2.5, -2.0], [3.5, -2.0]]);
        assert_eq!(along, [[3.0, -2.5], [3.0, -1.5]]);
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
