//! Placing the points of a 3D wireframe read from a DXF: the object coordinate system of a
//! 2D polyline, the file's units, and a scale, turn and offset in the XY plane.

use cad_values::Vec3;

use crate::det::DetMath;

/// A point of an entity drawn in its object coordinate system (OCS), in world coordinates. `p` is
/// the point as the file gives it (x and y from the vertex, z the elevation) and `extrusion` the
/// entity's extrusion direction (DXF groups 210, 220, 230), with the arbitrary axis algorithm of
/// the DXF reference. The default direction (0, 0, 1) returns `p` unchanged. A zero or non-finite
/// direction is taken as the default.
#[must_use]
pub fn ocs_to_world(p: Vec3, extrusion: Vec3) -> Vec3 {
    let len =
        (extrusion.x * extrusion.x + extrusion.y * extrusion.y + extrusion.z * extrusion.z).sqrt();
    if !(len.is_finite() && len > 1e-12) {
        return p;
    }
    let az = Vec3::new(extrusion.x / len, extrusion.y / len, extrusion.z / len);
    if az.x == 0.0 && az.y == 0.0 && az.z > 0.0 {
        return p;
    }
    // X axis: world Y crossed with the normal when it points mostly along Z, else world Z.
    let up = if az.x.abs() < 1.0 / 64.0 && az.y.abs() < 1.0 / 64.0 {
        Vec3::new(0.0, 1.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, 1.0)
    };
    let ax = cross(up, az);
    let ax_len = (ax.x * ax.x + ax.y * ax.y + ax.z * ax.z).sqrt();
    let ax = Vec3::new(ax.x / ax_len, ax.y / ax_len, ax.z / ax_len);
    let ay = cross(az, ax);
    Vec3::new(
        p.x * ax.x + p.y * ay.x + p.z * az.x,
        p.x * ax.y + p.y * ay.y + p.z * az.y,
        p.x * ax.z + p.y * ay.z + p.z * az.z,
    )
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

/// The start, a middle point and the end of a DXF ARC, in world coordinates. `center` is in the
/// entity's object coordinate system (its z is the elevation), the angles are degrees counter-
/// clockwise from the OCS X axis, and an end angle at or below the start angle sweeps through 360.
#[must_use]
pub fn arc_three_points(
    center: Vec3,
    radius: f64,
    start_deg: f64,
    end_deg: f64,
    extrusion: Vec3,
) -> [Vec3; 3] {
    let sweep = if end_deg > start_deg {
        end_deg - start_deg
    } else {
        end_deg - start_deg + 360.0
    };
    let at = |deg: f64| {
        let (sin, cos) = deg.to_radians().det_sin_cos();
        ocs_to_world(
            Vec3::new(center.x + radius * cos, center.y + radius * sin, center.z),
            extrusion,
        )
    };
    [
        at(start_deg),
        at(start_deg + sweep * 0.5),
        at(start_deg + sweep),
    ]
}

/// The arcs of a DXF ARC or CIRCLE as three-point arcs: one arc, or two half arcs when the sweep is
/// a full turn (a circle, or an ARC from an angle to itself or 360 degrees on), because one arc
/// cannot start and end at the same point. A CIRCLE is the full turn: pass 0 and 0.
#[must_use]
pub fn dxf_arc_pieces(
    center: Vec3,
    radius: f64,
    start_deg: f64,
    end_deg: f64,
    extrusion: Vec3,
) -> Vec<[Vec3; 3]> {
    let sweep = if end_deg > start_deg {
        end_deg - start_deg
    } else {
        end_deg - start_deg + 360.0
    };
    if sweep >= 360.0 - 1e-9 {
        vec![
            arc_three_points(center, radius, start_deg, start_deg + 180.0, extrusion),
            arc_three_points(
                center,
                radius,
                start_deg + 180.0,
                start_deg + 360.0,
                extrusion,
            ),
        ]
    } else {
        vec![arc_three_points(
            center, radius, start_deg, end_deg, extrusion,
        )]
    }
}

/// The point halfway along the arc of a polyline segment with a bulge, in world coordinates. The
/// segment runs from `from` to `to` in the object coordinate system (same z). The bulge is the
/// tangent of a quarter of the arc's included angle: positive turns counter-clockwise, which bulges
/// to the right of the direction of travel. `None` when the segment has no length.
#[must_use]
pub fn bulge_midpoint(from: Vec3, to: Vec3, bulge: f64, extrusion: Vec3) -> Option<Vec3> {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let chord = (dx * dx + dy * dy).sqrt();
    if chord.is_nan() || chord <= 1e-12 {
        return None;
    }
    let sagitta = bulge * chord * 0.5;
    let mid = Vec3::new(
        (from.x + to.x) * 0.5 + sagitta * dy / chord,
        (from.y + to.y) * 0.5 - sagitta * dx / chord,
        from.z,
    );
    Some(ocs_to_world(mid, extrusion))
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// The circle through three points: its centre, its unit normal (the arc runs counter-clockwise
/// about it from the first point through the second to the third) and its radius. `None` when the
/// points coincide or are collinear, by the rule the 3D sketch applies to the points of an arc.
fn circle_of(start: Vec3, through: Vec3, end: Vec3) -> Option<(Vec3, Vec3, f64)> {
    let (b, c) = (sub(through, start), sub(end, start));
    let (bb, cc) = (dot(b, b), dot(c, c));
    if bb < 1e-18 || cc < 1e-18 {
        return None;
    }
    let n = cross(b, c);
    let nn = dot(n, n);
    if nn < 1e-18 * bb * cc || !nn.is_finite() {
        return None;
    }
    let (nb, cn) = (cross(n, b), cross(c, n));
    let k = 0.5 / nn;
    let center = Vec3::new(
        start.x + (nb.x * cc + cn.x * bb) * k,
        start.y + (nb.y * cc + cn.y * bb) * k,
        start.z + (nb.z * cc + cn.z * bb) * k,
    );
    let len = nn.sqrt();
    let normal = Vec3::new(n.x / len, n.y / len, n.z / len);
    let r = dot(sub(start, center), sub(start, center)).sqrt();
    // The radii a 3D sketch accepts for an arc: a nearly straight run has none, and is a chord.
    (center.x.is_finite() && center.y.is_finite() && center.z.is_finite() && r > 1e-9 && r < 1e9)
        .then_some((center, normal, r))
}

/// Whether three points define an arc a 3D sketch accepts: they differ, are not collinear, and the
/// circle through them has a radius above 1e-9 and below 1e9.
#[must_use]
pub fn is_arc(start: Vec3, through: Vec3, end: Vec3) -> bool {
    circle_of(start, through, end).is_some()
}

/// Points that bound the arc through three points: its two ends and the point of the arc where each
/// of X, Y and Z is largest or smallest, when that point lies on the arc. The three given points
/// alone do not enclose it: a 270 degree arc reaches farther than they do.
#[must_use]
pub fn arc_extremes(start: Vec3, through: Vec3, end: Vec3) -> Vec<Vec3> {
    let mut out = vec![start, end];
    let Some((c, n, _)) = circle_of(start, through, end) else {
        out.push(through);
        return out;
    };
    let u = sub(start, c);
    let v = cross(n, u);
    let w = sub(end, c);
    let tau = std::f64::consts::TAU;
    let sweep = {
        let a = dot(cross(u, w), n).det_atan2(dot(u, w));
        if a <= 0.0 { a + tau } else { a }
    };
    // A coordinate along the arc is `c + u cos t + v sin t`, so it turns where tan t = v / u.
    for (ux, vx) in [(u.x, v.x), (u.y, v.y), (u.z, v.z)] {
        let t0 = vx.det_atan2(ux);
        for half in [0.0, std::f64::consts::PI] {
            let mut t = t0 + half;
            while t < 0.0 {
                t += tau;
            }
            while t >= tau {
                t -= tau;
            }
            if t < sweep {
                let (sin, cos) = t.det_sin_cos();
                out.push(Vec3::new(
                    c.x + u.x * cos + v.x * sin,
                    c.y + u.y * cos + v.y * sin,
                    c.z + u.z * cos + v.z * sin,
                ));
            }
        }
    }
    out
}

/// Scale every point about the origin by `k`.
pub fn scale_points<'a>(points: impl IntoIterator<Item = &'a mut Vec3>, k: f64) {
    for p in points {
        *p = Vec3::new(p.x * k, p.y * k, p.z * k);
    }
}

/// The box of the points as `(min, max)`, each `[x, y, z]`, or `None` when there are none.
#[must_use]
pub fn bounds<'a>(points: impl IntoIterator<Item = &'a Vec3>) -> Option<([f64; 3], [f64; 3])> {
    points.into_iter().fold(None, |b, p| match b {
        None => Some(([p.x, p.y, p.z], [p.x, p.y, p.z])),
        Some((lo, hi)) => Some((
            [lo[0].min(p.x), lo[1].min(p.y), lo[2].min(p.z)],
            [hi[0].max(p.x), hi[1].max(p.y), hi[2].max(p.z)],
        )),
    })
}

/// The middle of the points' box ([`bounds`]), or `None` when there are none.
#[must_use]
pub fn middle<'a>(points: impl IntoIterator<Item = &'a Vec3>) -> Option<Vec3> {
    let (lo, hi) = bounds(points)?;
    let [x, y, z] = std::array::from_fn(|i| (lo[i] + hi[i]) * 0.5);
    Some(Vec3::new(x, y, z))
}

/// The XY box of the points as `(min, max)`, or `None` when there are none.
#[must_use]
pub fn xy_bounds<'a>(points: impl IntoIterator<Item = &'a Vec3>) -> Option<([f64; 2], [f64; 2])> {
    points.into_iter().fold(None, |b, p| match b {
        None => Some(([p.x, p.y], [p.x, p.y])),
        Some((lo, hi)) => Some((
            [lo[0].min(p.x), lo[1].min(p.y)],
            [hi[0].max(p.x), hi[1].max(p.y)],
        )),
    })
}

/// Place points: move `pivot` to the origin, turn by `angle` (radians, counter-clockwise about
/// Z), scale by `k` (Z too), then move by `offset`. A pivot with Z 0 keeps the points'
/// own heights (scaled); one at their middle height brings that height to Z 0.
pub fn place_points<'a>(
    points: impl IntoIterator<Item = &'a mut Vec3>,
    pivot: [f64; 3],
    k: f64,
    angle: f64,
    offset: [f64; 3],
) {
    let (sin, cos) = angle.det_sin_cos();
    for p in points {
        let (x, y) = (p.x - pivot[0], p.y - pivot[1]);
        *p = Vec3::new(
            (x * cos - y * sin) * k + offset[0],
            (x * sin + y * cos) * k + offset[1],
            (p.z - pivot[2]) * k + offset[2],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arc_is_bounded_by_its_extent_not_by_its_three_points() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let [a, m, b] = arc_three_points(Vec3::new(0.0, 0.0, 5.0), 10.0, 0.0, 270.0, up);
        assert!(is_arc(a, m, b));
        let (lo, hi) = xy_bounds(&arc_extremes(a, m, b)).unwrap_or_default();
        for (got, want) in [(lo[0], -10.0), (lo[1], -10.0), (hi[0], 10.0), (hi[1], 10.0)] {
            assert!((got - want).abs() < 1e-9, "{lo:?} {hi:?}");
        }
        // The three points alone give a narrower box.
        let (plo, phi) = xy_bounds(&[a, m, b]).unwrap_or_default();
        assert!(phi[0] - plo[0] < 19.0);
        // A quarter arc has no extreme inside it beyond its ends.
        let [a, m, b] = arc_three_points(Vec3::new(0.0, 0.0, 0.0), 10.0, 10.0, 80.0, up);
        let (lo, hi) = xy_bounds(&arc_extremes(a, m, b)).unwrap_or_default();
        assert!(hi[1] < 10.0 && lo[0] > 0.0, "{lo:?} {hi:?}");
    }

    #[test]
    fn a_nearly_straight_run_is_not_an_arc_and_a_full_turn_is_two_halves() {
        // 100 mm with a bulge of 1e-8: a radius of about 2.5e9, outside what a sketch accepts.
        let up = Vec3::new(0.0, 0.0, 1.0);
        let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0));
        let m = bulge_midpoint(a, b, 1e-8, up).unwrap_or(a);
        assert!(!is_arc(a, m, b), "{m:?}");
        let m = bulge_midpoint(a, b, 0.5, up).unwrap_or(a);
        assert!(is_arc(a, m, b));
        // 0 to 360, equal angles and a CIRCLE (0, 0) are all full turns; 0 to 359 is one arc.
        let c = Vec3::new(1.0, 2.0, 3.0);
        for (from, to) in [(0.0, 360.0), (30.0, 30.0), (0.0, 0.0)] {
            let halves = dxf_arc_pieces(c, 5.0, from, to, up);
            assert_eq!(halves.len(), 2, "{from} {to}");
            assert!(halves.iter().all(|[s, m, e]| is_arc(*s, *m, *e)));
        }
        assert_eq!(dxf_arc_pieces(c, 5.0, 0.0, 359.0, up).len(), 1);
    }

    #[test]
    fn three_collinear_or_equal_points_are_not_an_arc() {
        let (a, b) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0));
        assert!(!is_arc(a, Vec3::new(1.0, 0.0, 0.0), b));
        assert!(!is_arc(a, a, b));
        assert!(is_arc(a, Vec3::new(1.0, 1.0, 0.0), b));
    }

    #[test]
    fn the_default_extrusion_leaves_a_point_and_a_flipped_one_mirrors_it() {
        let p = Vec3::new(1.0, 2.0, 5.0);
        assert_eq!(ocs_to_world(p, Vec3::new(0.0, 0.0, 1.0)), p);
        let w = ocs_to_world(p, Vec3::new(0.0, 0.0, -1.0));
        assert!(
            (w.x + 1.0).abs() < 1e-12 && (w.y - 2.0).abs() < 1e-12 && (w.z + 5.0).abs() < 1e-12,
            "{w:?}"
        );
        assert_eq!(
            ocs_to_world(p, Vec3::new(0.0, 0.0, 0.0)),
            p,
            "no direction is the default"
        );
    }

    #[test]
    fn a_sideways_extrusion_uses_world_z_for_the_x_axis() {
        // Normal along +X: the arbitrary axis algorithm gives Ax = Z x N = (0, 1, 0), Ay = N x Ax = (0, 0, 1).
        let w = ocs_to_world(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 0.0, 0.0));
        assert!(
            (w.x - 3.0).abs() < 1e-12 && (w.y - 1.0).abs() < 1e-12 && (w.z - 2.0).abs() < 1e-12,
            "{w:?}"
        );
    }

    #[test]
    fn an_arc_and_a_bulge_give_their_middle_points() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        // Quarter circle of radius 2 about (1, 1, 5), from 0 to 90 degrees.
        let [a, m, b] = arc_three_points(Vec3::new(1.0, 1.0, 5.0), 2.0, 0.0, 90.0, up);
        let r2 = 2.0f64.sqrt();
        assert!(
            (a.x - 3.0).abs() < 1e-9 && (a.y - 1.0).abs() < 1e-9 && (a.z - 5.0).abs() < 1e-12,
            "{a:?}"
        );
        assert!(
            (m.x - (1.0 + r2)).abs() < 1e-9 && (m.y - (1.0 + r2)).abs() < 1e-9,
            "{m:?}"
        );
        assert!(
            (b.x - 1.0).abs() < 1e-9 && (b.y - 3.0).abs() < 1e-9,
            "{b:?}"
        );
        // An end angle below the start sweeps through zero: 270 to 90 goes through 0.
        let [_, m, _] = arc_three_points(Vec3::new(0.0, 0.0, 0.0), 1.0, 270.0, 90.0, up);
        assert!((m.x - 1.0).abs() < 1e-9 && m.y.abs() < 1e-9, "{m:?}");
        // A semicircle (bulge 1) from (0,0) to (2,0) counter-clockwise passes below the chord.
        let m =
            bulge_midpoint(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), 1.0, up).unwrap();
        assert!(
            (m.x - 1.0).abs() < 1e-9 && (m.y + 1.0).abs() < 1e-9,
            "{m:?}"
        );
        assert!(
            bulge_midpoint(Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 0.0), 1.0, up).is_none()
        );
    }

    #[test]
    fn points_are_scaled_boxed_and_placed_about_a_pivot() {
        let mut pts = vec![Vec3::new(100.0, 0.0, 1.0), Vec3::new(110.0, 4.0, 3.0)];
        assert_eq!(xy_bounds(&pts), Some(([100.0, 0.0], [110.0, 4.0])));
        place_points(&mut pts, [105.0, 2.0, 0.0], 2.0, 0.0, [0.0, 0.0, 0.0]);
        assert_eq!(
            pts,
            vec![Vec3::new(-10.0, -4.0, 2.0), Vec3::new(10.0, 4.0, 6.0)]
        );
        scale_points(&mut pts, 0.5);
        assert_eq!(
            pts,
            vec![Vec3::new(-5.0, -2.0, 1.0), Vec3::new(5.0, 2.0, 3.0)]
        );
        assert_eq!(xy_bounds(&Vec::<Vec3>::new()), None);
        assert_eq!(bounds(&Vec::<Vec3>::new()), None);
    }
}
