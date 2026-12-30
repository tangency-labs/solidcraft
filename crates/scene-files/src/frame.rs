//! The coordinate systems scenes are written in. A scene's own is SolidCraft's: millimetres,
//! right-handed, X to the right, Y away from the viewer, Z up.

use cad_geom::affine::{self, Matrix};
use cad_geom::vector;

/// A coordinate system: where SolidCraft's X, Y and Z axes point in it, and how long its unit is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    axes: [[f64; 3]; 3],
    /// Millimetres in one of its units.
    unit: f64,
}

impl Frame {
    /// Blender's: right-handed, Z up, the viewer in front of -Y, in metres.
    pub const BLENDER: Self = Self { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], unit: 1000.0 };
    /// FBX's usual one, and glTF's: right-handed, Y up, the viewer in front of Z, in metres.
    pub const Y_UP: Self = Self { axes: [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]], unit: 1000.0 };

    /// The change from a scene's frame to this one.
    pub fn from_scene(self) -> Matrix {
        affine::from_axes(self.axes.map(|row| vector::scaled(row, 1.0 / self.unit)), [0.0; 3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 m to the right, 2 m away and 3 m up, in each frame's own coordinates.
    #[test]
    fn a_point_is_where_each_frame_has_it() {
        for (frame, there) in [(Frame::BLENDER, [1.0, 2.0, 3.0]), (Frame::Y_UP, [1.0, 3.0, -2.0])] {
            assert_eq!(affine::apply_point(&frame.from_scene(), [1000.0, 2000.0, 3000.0]), there);
            assert!(affine::linear_determinant(&frame.from_scene()) > 0.0, "no mirror image");
        }
    }
}
