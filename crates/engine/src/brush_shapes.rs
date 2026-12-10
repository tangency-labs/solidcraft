//! The strokes of a 3D Brush shape (`sketch.brush_shape`): a line, an arrow, a rectangle or an
//! ellipse laid out on a flat plane. The 3D Brush's preview draws the same strokes as the command
//! adds.
//!
//! A brush stroke is a smooth curve through its points, so a corner needs a stroke to end there: a
//! rectangle is four straight strokes, an arrow its shaft and the two strokes of its head. An
//! ellipse is one closed stroke through [`ELLIPSE_POINTS`] points on it.

use cad_values::Vec3;
use solidcraft_kernel::{affine, planar};

pub use crate::schema::sketch_3d::BrushShape;

/// Points round an ellipse, the last one on the first, so the stroke closes smoothly.
pub const ELLIPSE_POINTS: usize = 32;

/// The shortest side a shape may have, in mm.
const LEAST: f64 = 1e-9;

/// The plane a shape lies on: through `from`, along `x_axis` and `y_axis` (made square to it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapePlane {
    pub x_axis: [f64; 3],
    pub y_axis: [f64; 3],
}

impl Default for ShapePlane {
    fn default() -> Self {
        Self { x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }
    }
}

/// The strokes of `shape` from `from` to `to` on `plane`, each stroke its world points, for a
/// brush `diameter` mm wide (an arrow's head grows with it). `to` is moved onto the plane through
/// `from`. `None` when the shape has no size: a line or an arrow whose ends meet, or a rectangle
/// or an ellipse with a side shorter than 1e-9 mm.
pub fn shape_strokes(shape: BrushShape, from: [f64; 3], to: [f64; 3], plane: ShapePlane, diameter: f64) -> Option<Vec<Vec<Vec3>>> {
    let [x, y] = affine::orthonormal_axes(plane.x_axis, plane.y_axis).ok()?;
    let (s, t) = (affine::distance_along(from, x, to), affine::distance_along(from, y, to));
    if !(s.is_finite() && t.is_finite()) {
        return None;
    }
    let at = |[u, v]: [f64; 2]| Vec3::from(affine::parallelogram_point(from, x, y, u, v));
    let (start, end) = ([0.0, 0.0], [s, t]);
    match shape {
        BrushShape::Line => {
            (planar::distance(start, end) >= LEAST).then_some(())?;
            Some(vec![vec![at(start), at(end)]])
        }
        BrushShape::Arrow => {
            let length = planar::distance(start, end);
            let along = planar::unit_between(start, end)?;
            let side = planar::left_normal_between(start, end)?;
            let head = arrow_head(length, diameter);
            let base = [s - along[0] * head, t - along[1] * head];
            let wing = |sign: f64| [base[0] + side[0] * head * 0.5 * sign, base[1] + side[1] * head * 0.5 * sign];
            Some(vec![vec![at(start), at(end)], vec![at(wing(1.0)), at(end)], vec![at(wing(-1.0)), at(end)]])
        }
        BrushShape::Rectangle => {
            (s.abs() >= LEAST && t.abs() >= LEAST).then_some(())?;
            let corners = [[0.0, 0.0], [s, 0.0], [s, t], [0.0, t]].map(at);
            Some((0..4).map(|i| vec![corners[i], corners[(i + 1) % 4]]).collect())
        }
        BrushShape::Ellipse => {
            (s.abs() >= LEAST && t.abs() >= LEAST).then_some(())?;
            let (half_s, half_t) = (s * 0.5, t * 0.5);
            let mut points: Vec<Vec3> = (0..ELLIPSE_POINTS)
                .map(|i| {
                    let angle = std::f64::consts::TAU * i as f64 / ELLIPSE_POINTS as f64;
                    at([half_s + half_s * angle.cos(), half_t + half_t * angle.sin()])
                })
                .collect();
            points.push(*points.first()?);
            Some(vec![points])
        }
    }
}

/// Angle steps a constrained line or arrow keeps to: 24 directions, 15° apart.
const LINE_STEPS: usize = 24;

/// `to` constrained, as Shift does while a shape is dragged: a rectangle becomes a square and an
/// ellipse a circle (the larger of the two sides, `to` kept on its side of `from`), and a line or
/// an arrow keeps its length but turns to the nearest 15° step from `plane`'s x axis. `to` comes
/// back on the plane through `from`. `None` for axes or numbers the plane cannot take.
pub fn constrained(shape: BrushShape, from: [f64; 3], to: [f64; 3], plane: ShapePlane) -> Option<[f64; 3]> {
    let [x, y] = affine::orthonormal_axes(plane.x_axis, plane.y_axis).ok()?;
    let (s, t) = (affine::distance_along(from, x, to), affine::distance_along(from, y, to));
    let [u, v] = match shape {
        BrushShape::Rectangle | BrushShape::Ellipse => affine::rectangle_corner([0.0, 0.0], [s, t], false, true, None, None)?,
        BrushShape::Line | BrushShape::Arrow => {
            let length = planar::distance([0.0, 0.0], [s, t]);
            // The step whose direction leans most towards `to`.
            let step = (0..LINE_STEPS)
                .map(|k| std::f64::consts::TAU * k as f64 / LINE_STEPS as f64)
                .max_by(|a, b| (s * a.cos() + t * a.sin()).total_cmp(&(s * b.cos() + t * b.sin())))?;
            [length * step.cos(), length * step.sin()]
        }
    };
    let point = affine::parallelogram_point(from, x, y, u, v);
    point.iter().all(|c| c.is_finite()).then_some(point)
}

/// How far an arrow's head reaches back from its tip, in mm: a quarter of the arrow, held from 3
/// to 12 brush widths, and never more than half the arrow. Its two strokes spread half as far to
/// each side.
fn arrow_head(length: f64, diameter: f64) -> f64 {
    (length * 0.25).max(diameter * 3.0).min(diameter * 12.0).min(length * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: [f64; 3]) {
        let a = [a.x, a.y, a.z];
        assert!(a.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-9), "{a:?} != {b:?}");
    }

    #[test]
    fn a_rectangle_is_four_straight_strokes_round_its_corners() {
        let strokes = shape_strokes(BrushShape::Rectangle, [1.0, 2.0, 3.0], [11.0, -4.0, 3.0], ShapePlane::default(), 1.0).unwrap();
        assert_eq!(strokes.len(), 4);
        let corners = [[1.0, 2.0, 3.0], [11.0, 2.0, 3.0], [11.0, -4.0, 3.0], [1.0, -4.0, 3.0]];
        for (i, stroke) in strokes.iter().enumerate() {
            assert_eq!(stroke.len(), 2);
            near(stroke[0], corners[i]);
            near(stroke[1], corners[(i + 1) % 4]);
        }
    }

    #[test]
    fn the_far_corner_is_moved_onto_the_plane_through_the_first() {
        let plane = ShapePlane { x_axis: [0.0, 1.0, 0.0], y_axis: [0.0, 0.0, 1.0] };
        let strokes = shape_strokes(BrushShape::Line, [5.0, 0.0, 0.0], [9.0, 4.0, 6.0], plane, 1.0).unwrap();
        near(strokes[0][1], [5.0, 4.0, 6.0]);
    }

    #[test]
    fn an_ellipse_closes_on_itself_and_lies_on_the_ellipse_in_its_box() {
        let strokes = shape_strokes(BrushShape::Ellipse, [0.0, 0.0, 0.0], [20.0, 10.0, 0.0], ShapePlane::default(), 1.0).unwrap();
        let [points] = strokes.as_slice() else { panic!("one stroke") };
        assert_eq!(points.len(), ELLIPSE_POINTS + 1);
        assert_eq!(points.first(), points.last());
        // ((x - 10) / 10)² + ((y - 5) / 5)² = 1 for every point.
        assert!(points.iter().all(|p| (((p.x - 10.0) / 10.0).powi(2) + ((p.y - 5.0) / 5.0).powi(2) - 1.0).abs() < 1e-9));
        near(points[0], [20.0, 5.0, 0.0]);
        near(points[ELLIPSE_POINTS / 4], [10.0, 10.0, 0.0]);
    }

    #[test]
    fn an_arrow_has_a_head_of_two_strokes_at_its_tip() {
        // 40 mm long with a 1 mm brush: the head reaches back 10 mm and spreads 5 mm each side.
        let strokes = shape_strokes(BrushShape::Arrow, [0.0, 0.0, 0.0], [40.0, 0.0, 0.0], ShapePlane::default(), 1.0).unwrap();
        assert_eq!(strokes.len(), 3);
        near(strokes[0][0], [0.0, 0.0, 0.0]);
        near(strokes[0][1], [40.0, 0.0, 0.0]);
        near(strokes[1][0], [30.0, 5.0, 0.0]);
        near(strokes[2][0], [30.0, -5.0, 0.0]);
        assert!(strokes[1..].iter().all(|wing| wing[1] == strokes[0][1]), "both head strokes end on the tip");
    }

    #[test]
    fn an_arrow_head_keeps_to_its_brush_widths_and_to_half_the_arrow() {
        assert_eq!(arrow_head(400.0, 1.0), 12.0, "a long arrow: 12 brush widths");
        assert_eq!(arrow_head(20.0, 1.0), 5.0, "a quarter of the arrow");
        assert_eq!(arrow_head(8.0, 1.0), 3.0, "3 brush widths");
        assert_eq!(arrow_head(4.0, 1.0), 2.0, "never more than half the arrow");
    }

    #[test]
    fn shift_makes_a_square_or_a_circle_from_the_larger_side() {
        let plane = ShapePlane::default();
        for shape in [BrushShape::Rectangle, BrushShape::Ellipse] {
            let to = constrained(shape, [1.0, 1.0, 0.0], [5.0, -9.0, 0.0], plane).unwrap();
            near(Vec3::from(to), [11.0, -9.0, 0.0]);
        }
    }

    #[test]
    fn shift_turns_a_line_to_the_nearest_15_degree_step_and_keeps_its_length() {
        let plane = ShapePlane::default();
        // 20° from the x axis, 10 mm long: turned to 15°.
        let (sin, cos) = 20f64.to_radians().sin_cos();
        let to = constrained(BrushShape::Arrow, [0.0; 3], [10.0 * cos, 10.0 * sin, 0.0], plane).unwrap();
        let (sin, cos) = 15f64.to_radians().sin_cos();
        near(Vec3::from(to), [10.0 * cos, 10.0 * sin, 0.0]);
        // Straight down stays straight down.
        near(Vec3::from(constrained(BrushShape::Line, [2.0, 2.0, 0.0], [2.1, -6.0, 0.0], plane).unwrap()), [2.0, -6.000_624_975_587_844, 0.0]);
    }

    #[test]
    fn a_shape_with_no_size_has_no_strokes() {
        let plane = ShapePlane::default();
        for shape in [BrushShape::Line, BrushShape::Arrow] {
            assert!(shape_strokes(shape, [1.0, 1.0, 0.0], [1.0, 1.0, 7.0], plane, 1.0).is_none(), "{shape:?}: its ends meet on the plane");
        }
        for shape in [BrushShape::Rectangle, BrushShape::Ellipse] {
            assert!(shape_strokes(shape, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], plane, 1.0).is_none(), "{shape:?}: no height");
        }
        // Hostile numbers give no strokes or some strokes, never a panic.
        for shape in [BrushShape::Line, BrushShape::Arrow, BrushShape::Rectangle, BrushShape::Ellipse] {
            let _ = shape_strokes(shape, [0.0; 3], [f64::MAX, f64::MIN, 0.0], plane, 1.0);
            let _ = shape_strokes(shape, [0.0; 3], [5.0, 5.0, 0.0], ShapePlane { x_axis: [0.0; 3], y_axis: [0.0; 3] }, 1.0);
        }
    }
}
