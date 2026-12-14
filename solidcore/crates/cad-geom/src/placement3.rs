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

/// Scale every point about the origin by `k`.
pub fn scale_points<'a>(points: impl IntoIterator<Item = &'a mut Vec3>, k: f64) {
    for p in points {
        *p = Vec3::new(p.x * k, p.y * k, p.z * k);
    }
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
/// Z), scale by `k` (Z too), then move by `offset` in X and Y.
pub fn place_points<'a>(
    points: impl IntoIterator<Item = &'a mut Vec3>,
    pivot: [f64; 2],
    k: f64,
    angle: f64,
    offset: [f64; 2],
) {
    let (sin, cos) = angle.det_sin_cos();
    for p in points {
        let (x, y) = (p.x - pivot[0], p.y - pivot[1]);
        *p = Vec3::new(
            (x * cos - y * sin) * k + offset[0],
            (x * sin + y * cos) * k + offset[1],
            p.z * k,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        place_points(&mut pts, [105.0, 2.0], 2.0, 0.0, [0.0, 0.0]);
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
    }
}
