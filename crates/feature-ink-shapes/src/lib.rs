//! The 3D Brush shapes (`sketch.brush_shape`): a line, an arrow, a rectangle or an ellipse drawn
//! with one drag. The 3D Brush's preview draws the same strokes as the command adds, so both call
//! [`strokes`].
//!
//! The layout is solidcore's open maths ([`cad_geom::ink_shape`]); this crate makes the 3D Brush's
//! choices for it: how big an arrow's head is for the brush's width, and the 15° steps Shift turns
//! a line or an arrow to.

use cad_geom::ink_shape;
use cad_values::Vec3;

pub use ink_shape::{ELLIPSE_POINTS, LEAST_SPACING, MAX_COORD, Shape, ShapeError, ShapePlane};

/// Angle steps a constrained line or arrow keeps to: 24 directions, 15° apart.
const LINE_STEPS: usize = 24;

/// The strokes of `shape` from `from` to `to` on `plane`, each stroke its world points, for a
/// brush `diameter` mm wide (an arrow's head grows with it). `to` is moved onto the plane through
/// `from`.
pub fn strokes(shape: Shape, from: [f64; 3], to: [f64; 3], plane: ShapePlane, diameter: f64) -> Result<Vec<Vec<Vec3>>, ShapeError> {
    ink_shape::strokes(shape, from, to, plane, |length| arrow_head(length, diameter))
}

/// `to` constrained, as Shift does while a shape is dragged: a rectangle becomes a square and an
/// ellipse a circle (the larger of the two sides, `to` kept on its side of `from`), and a line or
/// an arrow keeps its length but turns to the nearest 15° step from `plane`'s x axis. `to` comes
/// back on the plane through `from`.
pub fn constrained(shape: Shape, from: [f64; 3], to: [f64; 3], plane: ShapePlane) -> Result<[f64; 3], ShapeError> {
    ink_shape::constrained(shape, from, to, plane, LINE_STEPS)
}

/// How far an arrow's head reaches back from its tip, in mm: a quarter of the arrow, held from 3
/// to 12 brush widths, and never more than half the arrow. Its two strokes spread half as far to
/// each side.
fn arrow_head(length: f64, diameter: f64) -> f64 {
    (length * 0.25).max(diameter * 3.0).min(diameter * 12.0).min(length * 0.5)
}

#[cfg(test)]
mod tests;
