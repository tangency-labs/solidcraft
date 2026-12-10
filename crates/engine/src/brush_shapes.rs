//! The 3D Brush shapes (`sketch.brush_shape`) as the command and the brush's preview name them.
//! Their strokes are laid out by `solidcraft-feature-ink-shapes`; this maps the command's shape
//! names onto it, so the preview and the command call the same layout.

use cad_values::Vec3;
use solidcraft_feature_ink_shapes as ink;

pub use crate::schema::sketch_3d::BrushShape;
pub use ink::{ELLIPSE_POINTS, ShapeError, ShapePlane};

/// The strokes of `shape` from `from` to `to` on `plane`, each stroke its world points, for a
/// brush `diameter` mm wide ([`ink::strokes`]).
pub fn shape_strokes(shape: BrushShape, from: [f64; 3], to: [f64; 3], plane: ShapePlane, diameter: f64) -> Result<Vec<Vec<Vec3>>, ShapeError> {
    ink::strokes(kind(shape), from, to, plane, diameter)
}

/// `to` constrained as Shift does while `shape` is dragged ([`ink::constrained`]).
pub fn constrained(shape: BrushShape, from: [f64; 3], to: [f64; 3], plane: ShapePlane) -> Result<[f64; 3], ShapeError> {
    ink::constrained(kind(shape), from, to, plane)
}

fn kind(shape: BrushShape) -> ink::Shape {
    match shape {
        BrushShape::Line => ink::Shape::Line,
        BrushShape::Arrow => ink::Shape::Arrow,
        BrushShape::Rectangle => ink::Shape::Rectangle,
        BrushShape::Ellipse => ink::Shape::Ellipse,
    }
}
