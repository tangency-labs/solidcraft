//! The world directions a joint's lateral offsets are shown along, and how offsets along them
//! become offsets along a joint frame's own x and y: SolidCraft's Joint dialog shows Offset X
//! and Offset Y along world axes, while a joint keeps them along its first attachment's frame
//! (#23822).
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`offset_axes`] | (none) |
//! | [`offset_map`]  | (none) |
//!
//! Deviations: no upstream counterpart.

use crate::error::{Result, SolidError};
use crate::math::Vec3;

const OP: &str = "query::joint_offset";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// The unit directions Offset X and Offset Y go along on a plane with normal `normal` (not
/// unit): world X and world Y laid onto the plane, with world Z in place of the one the normal
/// is closest to (ties prefer Z, then X). On a plane square to world Z they are exactly world X
/// and Y; on a tilted plane they lie in the plane.
///
/// # Errors
/// Invalid input for a normal that is not finite or is zero-length.
pub fn offset_axes(normal: Vec3) -> Result<[Vec3; 2]> {
    if ![normal.x, normal.y, normal.z].iter().all(|c| c.is_finite()) {
        return Err(invalid("normal is not finite"));
    }
    let n = normal
        .unitize()
        .map_err(|_| invalid("normal is zero-length"))?;
    let (ax, ay, az) = (n.x.abs(), n.y.abs(), n.z.abs());
    let (x, y, z) = (
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let [u, v] = if az >= ax && az >= ay {
        [x, y]
    } else if ax >= ay {
        [z, y]
    } else {
        [x, z]
    };
    // Each world axis is at least ~35 degrees off the normal here (the normal's largest
    // component is the one replaced), so its part in the plane is never zero.
    let on = |w: Vec3| {
        (w - n * w.dot(n))
            .unitize()
            .map_err(|_| invalid("axis along the normal"))
    };
    Ok([on(u)?, on(v)?])
}

/// How Offset X and Offset Y (where side A's origin sits from side B's, along [`offset_axes`] of
/// A's normal) become the joint's own offsets along A's frame x and y: `frame = m · shown`.
/// `a_frame` is A's frame in the world as rows (x, y, z, origin), the convention of
/// SolidCraft's joint matrices; only its axes are read. `sign` is -1 when side A is the
/// dialog's Component 2 (the offsets then go the other way), else 1.
///
/// A's picked point sits at B's origin less A's offsets, `P_A - P_B = -(ox x + oy y)`, so each
/// row is minus a frame axis dotted with the two shown directions.
///
/// # Errors
/// Invalid input for a frame whose axes are not finite or whose z is zero-length.
pub fn offset_map(a_frame: &[[f64; 4]; 4], sign: f64) -> Result<[[f64; 2]; 2]> {
    let [x, y, z, _] = a_frame.map(|[a, b, c, _]| Vec3::new(a, b, c));
    if ![x, y, z]
        .iter()
        .all(|w| w.x.is_finite() && w.y.is_finite() && w.z.is_finite())
        || !sign.is_finite()
    {
        return Err(invalid("frame is not finite"));
    }
    let [u, v] = offset_axes(z)?;
    Ok([
        [-sign * u.dot(x), -sign * v.dot(x)],
        [-sign * u.dot(y), -sign * v.dot(y)],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-12
    }

    #[test]
    fn a_plane_square_to_z_offsets_along_world_x_and_y() {
        for n in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -3.0)] {
            let [u, v] = offset_axes(n).unwrap();
            assert!(
                close(u, Vec3::new(1.0, 0.0, 0.0)) && close(v, Vec3::new(0.0, 1.0, 0.0)),
                "{u:?} {v:?}"
            );
        }
    }

    #[test]
    fn a_plane_facing_x_or_y_takes_world_z_for_that_axis() {
        let [u, v] = offset_axes(Vec3::new(1.0, 0.0, 0.0)).unwrap();
        assert!(close(u, Vec3::new(0.0, 0.0, 1.0)) && close(v, Vec3::new(0.0, 1.0, 0.0)));
        let [u, v] = offset_axes(Vec3::new(0.0, -1.0, 0.0)).unwrap();
        assert!(close(u, Vec3::new(1.0, 0.0, 0.0)) && close(v, Vec3::new(0.0, 0.0, 1.0)));
    }

    #[test]
    fn a_tilted_plane_offsets_along_unit_axes_in_the_plane() {
        let n = Vec3::new(0.3, -0.4, 0.8);
        let [u, v] = offset_axes(n).unwrap();
        let n = n.unitize().unwrap();
        for w in [u, v] {
            assert!(
                w.dot(n).abs() < 1e-12 && (w.length() - 1.0).abs() < 1e-12,
                "{w:?}"
            );
        }
        // World X and Y laid onto the plane: each keeps its own sense.
        assert!(u.x > 0.0 && v.y > 0.0);
    }

    #[test]
    fn a_normal_that_is_not_a_direction_is_refused() {
        assert!(offset_axes(Vec3::new(0.0, 0.0, 0.0)).is_err());
        assert!(offset_axes(Vec3::new(f64::NAN, 0.0, 1.0)).is_err());
    }

    #[test]
    fn the_map_takes_shown_offsets_onto_the_frame() {
        // A face pointing up whose frame x is world +Y (y is then -X): world X is the joint's y,
        // world Y is minus its x.
        let up = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [5.0, 6.0, 7.0, 1.0],
        ];
        assert_eq!(offset_map(&up, 1.0).unwrap(), [[-0.0, -1.0], [1.0, -0.0]]);
        // Side A as Component 2 goes the other way.
        assert_eq!(offset_map(&up, -1.0).unwrap(), [[0.0, 1.0], [-1.0, 0.0]]);
        // A frame turned 45 degrees about Z mixes the two.
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let turned = [
            [h, h, 0.0, 0.0],
            [-h, h, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let m = offset_map(&turned, 1.0).unwrap();
        for (got, want) in m.iter().flatten().zip([-h, -h, h, -h]) {
            assert!((got - want).abs() < 1e-12, "{m:?}");
        }
        assert!(offset_map(&[[f64::NAN; 4]; 4], 1.0).is_err());
    }
}
