//! Points on a cylinder's wall, and the frame it was built on, on `[x, y, z]` points.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length_squared, scaled, sub};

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

/// Prove that a box cannot come within `tol` of an infinite cylinder's surface.
/// Only a strict separation from the outward-rounded radius band rejects it.
#[must_use]
pub fn box_outside_radius_band(
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    lo: [f64; 3],
    hi: [f64; 3],
    tol: f64,
) -> bool {
    use crate::interval::Interval as I;
    if !radius.is_finite() || radius <= 0.0 || !tol.is_finite() || tol < 0.0 {
        return false;
    }
    let Some(d) = box_axis_distances(origin, axis, lo, hi) else {
        return false;
    };
    let band = I::point(radius).add(I { lo: -tol, hi: tol });
    d.hi < band.lo || d.lo > band.hi
}

/// Radial enclosure of a segment, using its perpendicular projection onto the
/// plane normal to the axis. The squared norm is a convex quadratic.
#[must_use]
pub fn segment_axis_distances(
    origin: [f64; 3],
    axis: [f64; 3],
    a: [f64; 3],
    b: [f64; 3],
) -> Option<crate::interval::Interval> {
    use crate::interval::Interval as I;
    let project = |p: [f64; 3]| -> Option<[I; 3]> {
        let v: [I; 3] = std::array::from_fn(|i| I::point(p[i]).sub(I::point(origin[i])));
        let a = axis.map(I::point);
        let n = a.into_iter().fold(I::ZERO, |sum, x| sum.add(x.square()));
        if !n.is_finite() || n.lo <= 0.0 {
            return None;
        }
        let along = v
            .into_iter()
            .zip(a)
            .fold(I::ZERO, |sum, (v, a)| sum.add(v.mul(a)))
            .div(n);
        Some(std::array::from_fn(|i| v[i].sub(a[i].mul(along))))
    };
    let (u, v) = (project(a)?, project(b)?);
    let delta: [I; 3] = std::array::from_fn(|i| v[i].sub(u[i]));
    let norm2 = |v: [I; 3]| v.into_iter().fold(I::ZERO, |sum, x| sum.add(x.square()));
    let q = norm2(delta);
    let numerator = u
        .into_iter()
        .zip(delta)
        .fold(I::ZERO, |sum, (u, d)| sum.sub(u.mul(d)));
    let t = if q.lo > 0.0 {
        let t = numerator.div(q);
        I {
            lo: t.lo.clamp(0.0, 1.0),
            hi: t.hi.clamp(0.0, 1.0),
        }
    } else {
        I::UNIT
    };
    let closest: [I; 3] = std::array::from_fn(|i| u[i].add(delta[i].mul(t)));
    let minimum = norm2(closest);
    let maximum = norm2(u).hi.max(norm2(v).hi);
    let d = I {
        lo: minimum.lo.max(0.0),
        hi: maximum,
    }
    .sqrt();
    d.is_finite().then_some(d)
}

/// Enclose every surface, edge and vertex witness of a labelled cylinder face.
/// Separate NURBS surfaces are not certified by their analytic label.
#[must_use]
pub fn trimmed_radius_band(
    record: &cad_values::brep::Brep,
    face_index: usize,
    origin: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    tol: f64,
) -> Option<crate::interval::Interval> {
    use crate::interval::Interval as I;
    use cad_values::brep::{Curve, Loop};
    if !radius.is_finite() || radius <= 0.0 || !tol.is_finite() || tol < 0.0 {
        return None;
    }
    let face = record.faces.get(face_index)?;
    if face.nurbs.is_some() {
        return None;
    }
    let mut band = I::point(radius);
    let point = |p| box_axis_distances(origin, axis, p, p);
    let mut include = |d: I, tolerance: f64| {
        // A certified on-cylinder boundary adds nothing. The record tolerance
        // defines that certificate, independently of the caller's contact tolerance.
        if d.lo < radius - tolerance || d.hi > radius + tolerance {
            band = band.hull(d);
        }
    };
    for boundary in &face.loops {
        match boundary {
            Loop::Vertex { vertex } => {
                let v = record.vertices.get(*vertex as usize)?;
                include(point(v.point)?, v.tolerance);
            }
            Loop::Edges { edges } => {
                for usage in edges {
                    let edge = record.edges.get(usage.edge as usize)?;
                    let curve = edge.parameters();
                    let d = match curve {
                        Curve::Line { start, end } => {
                            let delta = sub(*end, *start);
                            segment_axis_distances(
                                origin,
                                axis,
                                add(*start, scaled(delta, edge.interval[0])),
                                add(*start, scaled(delta, edge.interval[1])),
                            )?
                        }
                        Curve::Circle { frame, radius: r } => {
                            let centre = point(frame.origin)?;
                            let normal = cross(frame.x_axis, frame.y_axis);
                            let parallel = length_squared(cross(normal, axis)) == 0.0;
                            // For a circle normal to the line, the projected circle has
                            // distances |d-r| .. d+r. For other planes the reverse
                            // triangle inequality gives a conservative analytic enclosure.
                            let low = if parallel && centre.hi < *r {
                                I::point(*r).sub(centre).lo
                            } else {
                                centre.sub(I::point(*r)).lo
                            };
                            I {
                                lo: low.max(0.0),
                                hi: centre.add(I::point(*r)).hi,
                            }
                        }
                        _ => {
                            let (lo, hi) = curve_control_box(curve)?;
                            curve_box_axis_distances(origin, axis, lo, hi)?
                        }
                    };
                    include(d, edge.tolerance);
                    for id in edge.vertices {
                        let vertex = record.vertices.get(id as usize)?;
                        include(point(vertex.point)?, vertex.tolerance);
                    }
                }
            }
        }
    }
    Some(band.add(I { lo: -tol, hi: tol }))
}

/// A radial enclosure of a curve box. Convexity puts the maximum at a corner;
/// the centre distance minus the half diagonal bounds the minimum.
#[must_use]
pub fn curve_box_axis_distances(
    origin: [f64; 3],
    axis: [f64; 3],
    lo: [f64; 3],
    hi: [f64; 3],
) -> Option<crate::interval::Interval> {
    use crate::interval::Interval as I;
    let mut maximum: f64 = 0.0;
    for mask in 0..8 {
        let p = std::array::from_fn(|i| if mask & (1 << i) == 0 { lo[i] } else { hi[i] });
        maximum = maximum.max(box_axis_distances(origin, axis, p, p)?.hi);
    }
    let centre: [I; 3] = std::array::from_fn(|i| I::point(lo[i]).add(I::point(hi[i])).scale(0.5));
    let centre_lo = centre.map(|x| x.lo);
    let centre_hi = centre.map(|x| x.hi);
    let distance = box_axis_distances(origin, axis, centre_lo, centre_hi)?;
    let half_diagonal = lo
        .into_iter()
        .zip(hi)
        .fold(I::ZERO, |sum, (lo, hi)| {
            sum.add(I::point(hi).sub(I::point(lo)).scale(0.5).square())
        })
        .sqrt();
    Some(I {
        lo: distance.sub(half_diagonal).lo.max(0.0),
        hi: maximum,
    })
}

// Positive rational weights put the curve in the convex hull of its Euclidean
// control points. Uncertified procedural curves give no bound (and never cull).
fn curve_control_box(curve: &cad_values::brep::Curve) -> Option<([f64; 3], [f64; 3])> {
    use crate::interval::Interval as I;
    use cad_values::brep::Curve;
    let points = match curve {
        Curve::Polyline { points } | Curve::Spline { points, .. } => points.clone(),
        Curve::RationalSpline { homogeneous, .. } => {
            let mut points = Vec::new();
            for &[x, y, z, w] in homogeneous {
                if w <= 0.0 || !w.is_finite() {
                    return None;
                }
                let p = [x, y, z].map(|x| I::point(x).div(I::point(w)));
                points.push(p.map(|x| x.lo));
                points.push(p.map(|x| x.hi));
            }
            points
        }
        Curve::Ellipse { frame, radii } => {
            let reach: [I; 3] = std::array::from_fn(|i| {
                I::point(radii[0].abs())
                    .mul(I::point(frame.x_axis[i].abs()))
                    .add(I::point(radii[1].abs()).mul(I::point(frame.y_axis[i].abs())))
            });
            vec![
                std::array::from_fn(|i| I::point(frame.origin[i]).sub(reach[i]).lo),
                std::array::from_fn(|i| I::point(frame.origin[i]).add(reach[i]).hi),
            ]
        }
        _ => return None,
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for ((l, h), x) in lo.iter_mut().zip(&mut hi).zip(p) {
            if !x.is_finite() {
                return None;
            }
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    Some((lo, hi))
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

#[cfg(test)]
mod tests {
    use super::*;

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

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
            assert_eq!(
                box_outside_radius_band([0.0; 3], Z, 3.5, lo, hi, 0.1),
                rejected
            );
        }
        // Equality at either edge of the tolerance band must survive.
        for x in [3.0, 4.0] {
            assert!(!box_outside_radius_band(
                [0.0; 3],
                Z,
                3.5,
                [x, 0.0, 0.0],
                [x, 0.0, 0.0],
                0.5
            ));
        }
    }

    #[test]
    fn tilted_axis_box_distance_encloses_hand_derived_range() {
        // The line (t,t,0); points (x,0,0), 2 <= x <= 4, have distance x/sqrt(2).
        let d = box_axis_distances([0.0; 3], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0], [4.0, 0.0, 0.0])
            .unwrap();
        assert!(d.lo <= 2.0_f64.sqrt() && d.lo > 2.0_f64.sqrt() - 1e-12);
        assert!(d.hi >= 8.0_f64.sqrt() && d.hi < 8.0_f64.sqrt() + 1e-12);
        assert!(box_outside_radius_band(
            [0.0; 3],
            [1.0, 1.0, 0.0],
            4.0,
            [2.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            0.1
        ));
    }

    #[test]
    fn radius_band_uncertain_inputs_never_reject() {
        for axis in [[0.0; 3], [f64::NAN; 3], [f64::MAX; 3]] {
            assert!(!box_outside_radius_band(
                [0.0; 3], axis, 4.0, [0.0; 3], [1.0; 3], 0.1
            ));
        }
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
