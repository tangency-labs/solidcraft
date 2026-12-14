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
