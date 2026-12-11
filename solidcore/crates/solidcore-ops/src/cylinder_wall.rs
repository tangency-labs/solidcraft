//! Where a plane touches a cylindrical wall, outside or a bore, and the frame a profile wraps
//! onto it in ([`solidcore::surface::cylinder_wall`]).

pub use solidcore::surface::cylinder_wall::WallFrame;
use solidcore_record::cell_grid_wall::CylinderWall;

/// The frame of the plane with unit `normal`, through the point `w` from a point of the axis
/// (unit direction `axis`), on the wall of radius `radius` ([`solidcore::surface::cylinder_wall::wall_frame`]);
/// `None` unless the plane is parallel to the axis and touches the wall. An exterior wall needs
/// the normal pointing away from the axis; a bore takes either side.
#[must_use]
pub fn wall_frame(
    normal: [f64; 3],
    w: [f64; 3],
    axis: [f64; 3],
    radius: f64,
    convex: bool,
    tol: f64,
) -> Option<WallFrame> {
    solidcore::surface::cylinder_wall::wall_frame(normal, w, axis, radius, convex, tol)
}

/// The height of `p` above `o` along the unit direction `axis` ([`solidcore::surface::cylinder_wall::height_along`]).
#[must_use]
pub fn height_along(p: [f64; 3], o: [f64; 3], axis: [f64; 3]) -> f64 {
    solidcore::surface::cylinder_wall::height_along(p, o, axis)
}

/// The angle of `p` about the axis through `o`, from `radial` towards `tangent`
/// ([`solidcore::surface::cylinder_wall::angle_about`]).
#[must_use]
pub fn angle_about(
    p: [f64; 3],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
) -> f64 {
    solidcore::surface::cylinder_wall::angle_about(p, o, axis, radial, tangent)
}

/// Whether the line from `a` to `b` runs along `axis`, refused for an `axis` that is no direction
/// ([`solidcore::surface::cylinder_wall::line_along_axis`]).
///
/// # Errors
/// When `axis` is zero or not finite.
pub fn line_along_axis(
    a: [f64; 3],
    b: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Result<bool, &'static str> {
    solidcore::surface::cylinder_wall::line_along_axis(a, b, axis, tol)
}

/// Whether the circle of `radius` with this frame is the wall's circle of radius `r` round the axis
/// ([`solidcore::surface::cylinder_wall::circle_round_axis`]).
#[must_use]
pub fn circle_round_axis(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radius: f64,
    o: [f64; 3],
    axis: [f64; 3],
    r: f64,
) -> bool {
    solidcore::surface::cylinder_wall::circle_round_axis(origin, x_axis, y_axis, radius, o, axis, r)
}

/// The cosine `[zc, p, q]` an ellipse across a wall unrolls to, `None` if it is not a plane's cut
/// across the wall ([`solidcore::surface::cylinder_wall::ellipse_on_wall`]).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn ellipse_on_wall(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radii: [f64; 2],
    o: [f64; 3],
    axis: [f64; 3],
    radial: [f64; 3],
    tangent: [f64; 3],
    r: f64,
) -> Option<[f64; 3]> {
    solidcore::surface::cylinder_wall::ellipse_on_wall(
        origin, x_axis, y_axis, radii, o, axis, radial, tangent, r,
    )
}

/// The box `[x_low, x_high, y_low, y_high]` round an unrolled cosine
/// ([`solidcore::surface::cylinder_wall::wave_bounds`]).
#[must_use]
pub fn wave_bounds(xa: f64, xb: f64, r: f64, zc: f64, p: f64, q: f64) -> [f64; 4] {
    solidcore::surface::cylinder_wall::wave_bounds(xa, xb, r, zc, p, q)
}

/// The whole-turn cylinder wall that is face `face` (record order, by `order`) of `body`, outside
/// or bore, measured to the length tolerance `tol`
/// ([`solidcore::query::cylinder_wall::cylinder_wall`]), as the record's wall. The inner `Err` is
/// the kernel's refusal in its words: the face is not a cylinder, is a part of a turn, has
/// openings or is split.
///
/// # Errors
/// [`crate::Error::Argument`] for a face index past the faces; those of the session.
pub fn wall_of_face(
    body: &crate::body::Body,
    order: &crate::order::Order,
    face: usize,
    tol: f64,
) -> crate::Result<Result<CylinderWall, String>> {
    let id = crate::order::face(order, face)?;
    let wall = crate::session::read_body("cylinder_wall", body, |k, b| {
        Ok(Some(solidcore::query::cylinder_wall::cylinder_wall(
            k, b, id, tol,
        )))
    })?;
    match wall {
        Some(Ok(w)) => Ok(Ok(CylinderWall {
            axis_point: w.axis_point,
            axis: w.axis,
            x_dir: w.x_dir,
            tangent: w.tangent,
            radius: w.radius,
            convex: w.convex,
            z_lo: w.z_lo,
            z_hi: w.z_hi,
            facing_radius: w.facing_radius,
            open_lo: w.open_lo,
            open_hi: w.open_hi,
            tol: w.tol,
        })),
        Some(Err(e)) => Ok(Err(e.0)),
        None => Err(crate::Error::Exception),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rod (radius 5, height 10) has one outside wall and no facing wall; its caps are refused
    /// in words, and a face index past the faces is an argument error.
    #[test]
    fn a_rod_reads_as_an_outside_wall_and_its_caps_are_refused() {
        let rod = crate::body::make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let (record, order) = rod.to_record().unwrap();
        let mut walls = 0;
        for face in 0..record.faces.len() {
            match wall_of_face(&rod, &order, face, 1e-6).unwrap() {
                Ok(w) => {
                    walls += 1;
                    assert!((w.radius - 5.0).abs() < 1e-9 && w.convex);
                    assert!(((w.z_hi - w.z_lo).abs() - 10.0).abs() < 1e-9);
                    assert_eq!(w.facing_radius, None);
                }
                Err(words) => assert!(!words.is_empty()),
            }
        }
        assert_eq!(walls, 1);
        assert!(wall_of_face(&rod, &order, record.faces.len(), 1e-6).is_err());
    }

    #[test]
    fn an_outside_wall_and_a_bore_wrap_the_same_way_about_their_own_normals() {
        let z = [0.0, 0.0, 1.0];
        let outside = wall_frame([0.0, 1.0, 0.0], [0.0, 10.0, 0.0], z, 10.0, true, 1e-8).unwrap();
        assert_eq!(outside.radial, [0.0, 1.0, 0.0]);
        assert_eq!(outside.tangent, [-1.0, 0.0, 0.0]);
        // A bore takes the normal either way; the contact line is the same.
        for n in [1.0, -1.0] {
            let bore = wall_frame([0.0, n, 0.0], [0.0, 8.0, 0.0], z, 8.0, false, 1e-8).unwrap();
            assert_eq!(bore.radial, [0.0, 1.0, 0.0]);
            assert_eq!(bore.tangent, [1.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn a_plane_that_does_not_touch_or_leans_has_no_frame() {
        let z = [0.0, 0.0, 1.0];
        // The wrong side of an outside wall, a plane clear of the wall, a plane across the axis.
        assert!(wall_frame([0.0, 1.0, 0.0], [0.0, -10.0, 0.0], z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame([0.0, 1.0, 0.0], [0.0, 9.0, 0.0], z, 10.0, true, 1e-8).is_none());
        assert!(wall_frame([0.0, 0.0, 1.0], [0.0, 0.0, 10.0], z, 10.0, false, 1e-8).is_none());
    }
}
