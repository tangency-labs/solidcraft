//! FreeCAD's rounded arcball: the sphere sheet the pointer is projected onto, and the rotation
//! between two points of that sheet. The camera keeps the state; this module is the maths.
//!
//! `FCSphereSheetProjector::project`: a unit sphere inside the fillet, a quarter-circle fillet at
//! its edge, and the flat plane outside. Coordinates are the viewport's normalised device
//! coordinates (x right, y up, both -1..1).

use cad_values::Vec3;

use crate::vec::Vec3Ops;

/// The sheet's border, in `FCSphereSheetProjector`: the sphere ends at `r_i`, the fillet at
/// `r_a = 1 + border`, and the quarter-circle's constant is `border * (1 + border / 2)`.
pub const BORDER: f64 = 0.5;
/// The radius the sheet's squished space is scaled by.
pub const RA: f64 = 1.0 + BORDER;
/// The radius at which the sphere meets the fillet.
pub const RI: f64 = 2.0 / (RA + 1.0 / RA);

/// The point at normalised device coordinates `(nx, ny)` projected onto the rounded sheet, about
/// the sheet's centre. Exactly `FCSphereSheetProjector::project`: the distance uses NDC units (no
/// division by a sphere radius), and the height is added directly (no multiplication by one).
pub fn sheet_point(nx: f64, ny: f64, centre: (f64, f64)) -> Vec3 {
    let distance = (nx - centre.0).hypot(ny - centre.1);
    let d_2 = distance * distance * RA * RA;
    let d = d_2.sqrt();
    let height = if d > RA {
        0.0 // on the plane
    } else if d < RI {
        (1.0 - d_2).max(0.0).sqrt() // on the sphere
    } else {
        // On the fillet. `a = border * (1 + border / 2) = 0.625`; a = 1 would move the
        // sphere/plane junction to the wrong radius.
        let d_r = RA - d;
        let a = BORDER * (1.0 + BORDER / 2.0);
        a - ((a + d_r) * (a - d_r)).max(0.0).sqrt()
    };
    Vec3::new(nx, ny, height)
}

/// `NavigationStyle::spinInternal` grows the rotation when the sphere centre sits off the view's
/// middle: its sensitivity is multiplied by `1 + |centre|`, and Coin's sphere radius is
/// `0.8 * that`. The sheet's formula works in NDC units, so only this factor is needed.
pub fn sphere_scale(centre: (f64, f64)) -> f64 {
    1.0 + centre.0.hypot(centre.1)
}

/// The rotation taking the sheet point at `from` to the one at `to`, as an axis and an angle.
/// Coin's `getRotation` is `SbRotation(point1 - planePoint, point2 - planePoint)`: both vectors
/// are relative to the sheet's centre, not the NDC origin. `None` when the points are the same or
/// their rotation is too small to have an axis.
pub fn rotation(from: (f64, f64), to: (f64, f64), centre: (f64, f64)) -> Option<(Vec3, f64)> {
    let plane_point = Vec3::new(centre.0, centre.1, 0.0);
    let from = sheet_point(from.0, from.1, centre) - plane_point;
    let to = sheet_point(to.0, to.1, centre) - plane_point;
    let cross = from.cross(to);
    let axis = cross.normalized()?;
    let angle = cross.len().atan2(from.dot(to));
    (angle.abs() >= 1e-9).then_some((axis, angle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_centre_is_the_sheets_pole_and_the_corner_lies_on_its_plane() {
        let pole = sheet_point(0.0, 0.0, (0.0, 0.0));
        assert!(pole.x.abs() < 1e-12 && pole.y.abs() < 1e-12);
        assert!((pole.z - 1.0).abs() < 1e-12, "the height is in NDC units, not scaled by a radius");
        let corner = sheet_point(-1.0, -1.0, (0.0, 0.0));
        assert!(corner.z.abs() < 1e-12, "outside the fillet the sheet is flat");
    }

    #[test]
    fn the_fillet_uses_the_625_constant_and_meets_the_sphere_at_r_i() {
        // The fillet joins the sphere at r_i and the plane at r_a; with border 0.5, a = 0.625.
        assert!((BORDER - 0.5).abs() < 1e-12);
        assert!((RA - 1.5).abs() < 1e-12);
        let a = BORDER * (1.0 + BORDER / 2.0);
        assert!((a - 0.625).abs() < 1e-12, "a is border*(1+border/2), not 1");
        let d_r = RA - RI;
        let fillet = a - ((a + d_r) * (a - d_r)).sqrt();
        let sphere = (1.0 - RI * RI).sqrt();
        assert!((fillet - sphere).abs() < 1e-9, "the fillet meets the sphere continuously at r_i");
        // A point at NDC radius r_i / r_a is exactly the sphere/fillet junction.
        let joined = sheet_point(RI / RA, 0.0, (0.0, 0.0));
        assert!((joined.z - sphere).abs() < 1e-12);
    }

    #[test]
    fn an_off_centre_sphere_turns_about_its_own_centre() {
        // (0.3, 0.1) and (0.1, -0.1) are ±(0.1, 0.1) about the centre (0.2, 0.0): their sheet
        // vectors relative to the centre have the same length, unlike ones about the NDC origin.
        let centre = (0.2, 0.0);
        let plane_point = Vec3::new(centre.0, centre.1, 0.0);
        let left = sheet_point(0.3, 0.1, centre) - plane_point;
        let right = sheet_point(0.1, -0.1, centre) - plane_point;
        assert!((left.len() - right.len()).abs() < 1e-12);
    }

    #[test]
    fn a_turn_from_the_pole_towards_plus_x_is_a_quarter_turn_about_plus_y() {
        let r = RI / RA;
        let h = (1.0 - RI * RI).sqrt();
        let (axis, angle) = rotation((0.0, 0.0), (r, 0.0), (0.0, 0.0)).expect("a turn");
        // Turning the pole (0,0,1) towards +x on the sheet is a positive turn about +y.
        assert!((axis.y - 1.0).abs() < 1e-9, "axis {axis:?}");
        assert!((angle - r.atan2(h)).abs() < 1e-9, "angle {angle}");
        assert!(rotation((0.0, 0.0), (0.0, 0.0), (0.0, 0.0)).is_none(), "no turn, no axis");
    }

    #[test]
    fn the_sensitivity_grows_with_the_centre_off_the_middle() {
        assert!((sphere_scale((0.0, 0.0)) - 1.0).abs() < 1e-12);
        assert!((sphere_scale((0.3, 0.4)) - 1.5).abs() < 1e-12);
    }
}
