//! Shared planar geometry for tearing a bend end tight against a rip plane.

use cad_values::{Vec2, Vec3};

use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// Where a panel's bend tangent line `(tangent_origin, anchor_dir)` crosses a rip edge through
/// `edge_point` along `edge_way`, cut back into the panel's material by `back` along the edge's
/// left normal, reported as distance along `(anchor_origin, anchor_dir)`.
///
/// Returns `None` when `edge_way` has zero length or runs parallel to `anchor_dir`.
#[must_use]
pub fn rip_tangent_at(
    anchor_origin: Vec2,
    anchor_dir: Vec2,
    tangent_origin: Vec2,
    edge_point: Vec2,
    edge_way: Vec2,
    back: f64,
) -> Option<f64> {
    let way = edge_way.normalized()?;
    let cross = anchor_dir.cross(way);
    if cross.abs() <= 1e-12 {
        return None;
    }
    let shifted = edge_point + way.perp() * back;
    let q = tangent_origin + anchor_dir * ((shifted - tangent_origin).cross(way) / cross);
    Some((q - anchor_origin).dot(anchor_dir))
}

/// Checks whether a bend end running from `end_0` to `end_1` (at `end_1` when `at_end` is true,
/// else at `end_0`) has a rip direction `rip_way` running alongside it (`|w · into| > alongside`).
///
/// Returns `None` when the bend edge has zero length.
#[must_use]
pub fn bend_end_alongside(
    end_0: Vec3,
    end_1: Vec3,
    at_end: bool,
    rip_way: Option<Vec3>,
    alongside: f64,
) -> Option<bool> {
    let d = (end_1 - end_0).normalized()?;
    let into = if at_end { -d } else { d };
    Some(rip_way.is_some_and(|w| w.dot(into).abs() > alongside))
}

/// Intersects the plane `p · normal = offset` with the line running along `Vec3::X` at `(y, z)`
/// in a bend's anchor frame, returning its `x` coordinate.
///
/// Returns `None` when the plane runs parallel to the bend axis.
#[must_use]
pub fn plane_along_at(normal: Vec3, offset: f64, y: f64, z: f64) -> Option<f64> {
    (normal.x.abs() > 1e-9).then(|| (offset - y * normal.y - z * normal.z) / normal.x)
}

/// The plane in which two bends that stand on one panel at a corner meet, when they have the same
/// inside radius and thickness and turn the same way: square to the panel, through the crossing of
/// their tangent lines on it, at equal distances from both (the bends' axes lie the same height
/// over their tangent lines, so their metal meets on the plane halving the corner between them).
/// Each bend is given by its tangent line `(origin, dir)` and the unit normal `out` of that line
/// away from the panel's material, toward the bend. Returns the crossing and the plane's unit
/// normal in the panel, toward the first bend's side.
///
/// Returns `None` when the tangent lines are parallel or a normal has zero length.
#[must_use]
pub fn corner_halving_plane(
    first: (Vec2, Vec2),
    first_out: Vec2,
    second: (Vec2, Vec2),
    second_out: Vec2,
) -> Option<(Vec2, Vec2)> {
    let ((p, u), (q, w)) = (first, second);
    let cross = u.cross(w);
    if cross.abs() <= 1e-12 {
        return None;
    }
    let crossing = p + u * ((q - p).cross(w) / cross);
    let normal = (first_out.normalized()? - second_out.normalized()?).normalized()?;
    Some((crossing, normal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rip_tangent_at_cuts_back_and_crosses() {
        // Tangent line along y = 2 from x = 0 toward +X; rip runs along x = 10 toward +Y,
        // cut back by 1 into the left side (x = 9).
        let at = rip_tangent_at(
            Vec2::ZERO,
            Vec2::X,
            Vec2::new(0.0, 2.0),
            Vec2::new(10.0, 0.0),
            Vec2::Y,
            1.0,
        );
        assert_eq!(at, Some(9.0));
        // Parallel rip returns None.
        assert_eq!(
            rip_tangent_at(
                Vec2::ZERO,
                Vec2::X,
                Vec2::new(0.0, 2.0),
                Vec2::new(0.0, 5.0),
                Vec2::X,
                1.0
            ),
            None
        );
        // Zero-length rip returns None.
        assert_eq!(
            rip_tangent_at(
                Vec2::ZERO,
                Vec2::X,
                Vec2::new(0.0, 2.0),
                Vec2::new(10.0, 0.0),
                Vec2::ZERO,
                1.0
            ),
            None
        );
    }

    #[test]
    fn bend_end_alongside_distinguishes_across_from_along() {
        assert_eq!(
            bend_end_alongside(
                Vec3::ZERO,
                Vec3::new(10.0, 0.0, 0.0),
                false,
                Some(Vec3::Y),
                0.9
            ),
            Some(false)
        );
        assert_eq!(
            bend_end_alongside(
                Vec3::ZERO,
                Vec3::new(10.0, 0.0, 0.0),
                false,
                Some(Vec3::X),
                0.9
            ),
            Some(true)
        );
        assert_eq!(
            bend_end_alongside(Vec3::ZERO, Vec3::ZERO, false, Some(Vec3::Y), 0.9),
            None
        );
    }

    #[test]
    fn corner_halving_plane_passes_through_the_crossing_at_equal_distances() {
        // Two tangent lines of a 60 x 60 plate's corner: x = 58 (its bend out toward +X) and
        // y = 56 (out toward +Y). They cross at (58, 56); the plane halves the corner between
        // them, its normal toward the first bend along (1, -1) / √2.
        let (c, n) = corner_halving_plane(
            (Vec2::new(58.0, 0.0), Vec2::Y),
            Vec2::X,
            (Vec2::new(0.0, 56.0), Vec2::X),
            Vec2::Y,
        )
        .unwrap();
        assert!((c - Vec2::new(58.0, 56.0)).length() < 1e-12, "{c:?}");
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((n - Vec2::new(half, -half)).length() < 1e-12, "{n:?}");
        // A point on the plane lies as far from either line: (60, 58) is 2 from both.
        let p = c + n.perp() * (2.0 * std::f64::consts::SQRT_2);
        assert!(((p.x - 58.0) - (p.y - 56.0)).abs() < 1e-12, "{p:?}");
        // Parallel lines meet nowhere.
        assert_eq!(
            corner_halving_plane(
                (Vec2::ZERO, Vec2::X),
                Vec2::Y,
                (Vec2::new(0.0, 5.0), Vec2::X),
                -Vec2::Y
            ),
            None
        );
    }
}
