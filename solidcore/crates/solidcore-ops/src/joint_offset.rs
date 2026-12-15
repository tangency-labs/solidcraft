//! The world directions a joint dialog shows lateral offsets along, and how offsets along them
//! become offsets along the joint frame's own x and y (#23822). Solidcore computes them
//! ([`solidcore::query::joint_offset`]); ops only adapts the application's plain numbers and
//! its refusal.

use solidcore::Vec3;

use crate::{Error, Result};

/// The unit directions Offset X and Offset Y go along on a plane with normal `normal` (not
/// unit): world X and Y laid onto the plane, with world Z in place of the one the normal is
/// closest to. A plane square to world Z gives exactly world X and Y.
///
/// # Errors
/// [`Error::Argument`] for a normal that is not finite or is zero-length.
pub fn joint_offset_axes(normal: [f64; 3]) -> Result<[[f64; 3]; 2]> {
    let [u, v] =
        solidcore::query::joint_offset::offset_axes(Vec3::new(normal[0], normal[1], normal[2]))
            .map_err(|_| Error::Argument)?;
    Ok([[u.x, u.y, u.z], [v.x, v.y, v.z]])
}

/// How Offset X and Offset Y (side A's origin from side B's, along [`joint_offset_axes`] of A's
/// normal) become the joint's own offsets along A's frame: `frame = m · shown`. `a_frame` is
/// A's frame in the world as rows (x, y, z, origin); `sign` is -1 when side A is the dialog's
/// Component 2, else 1.
///
/// # Errors
/// [`Error::Argument`] for a frame that is not finite or whose z is zero-length.
pub fn joint_offset_map(a_frame: &[[f64; 4]; 4], sign: f64) -> Result<[[f64; 2]; 2]> {
    solidcore::query::joint_offset::offset_map(a_frame, sign).map_err(|_| Error::Argument)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joint_offset_axes_on_a_top_face_are_world_x_and_y() {
        assert_eq!(
            joint_offset_axes([0.0, 0.0, 1.0]).unwrap(),
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
        );
    }

    #[test]
    fn joint_offset_axes_on_a_tilted_face_lie_in_its_plane() {
        let n = [0.0, 0.6, 0.8];
        for w in joint_offset_axes(n).unwrap() {
            let along = w[0] * n[0] + w[1] * n[1] + w[2] * n[2];
            assert!(along.abs() < 1e-12, "{w:?}");
        }
        assert_eq!(joint_offset_axes([0.0; 3]), Err(Error::Argument));
    }

    #[test]
    fn joint_offset_map_turns_world_x_into_the_frame() {
        let up = [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let m = joint_offset_map(&up, 1.0).unwrap();
        // Offset X = 10 is the joint's y = 10 (and x = 0).
        assert_eq!([m[0][0] * 10.0, m[1][0] * 10.0], [-0.0, 10.0]);
        assert_eq!(
            joint_offset_map(&[[f64::INFINITY; 4]; 4], 1.0),
            Err(Error::Argument)
        );
    }
}
