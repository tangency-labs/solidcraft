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
}
