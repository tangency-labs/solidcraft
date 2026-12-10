//! The strokes of a 3D Brush shape (`sketch.brush_shape`): a line, an arrow, a rectangle or an
//! ellipse laid out on a flat plane. The 3D Brush's preview draws the same strokes as the command
//! adds, so both call [`strokes`].
//!
//! A brush stroke is a smooth curve through its points, so a corner needs a stroke to end there: a
//! rectangle is four straight strokes, an arrow its shaft and the two strokes of its head. An
//! ellipse is one closed stroke through [`ELLIPSE_POINTS`] points on it.
//!
//! The strokes meet the rules a sketch keeps for a drawn 3D curve: neighbouring points at least
//! [`LEAST_SPACING`] apart and every coordinate within [`MAX_COORD`]. A shape that cannot keep them
//! has no strokes, so a preview never shows a shape the command then refuses.

use std::f64::consts::TAU;

use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

/// A shape the 3D Brush draws with one drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Line,
    Arrow,
    Rectangle,
    Ellipse,
}

/// Points round an ellipse, the last one on the first, so the stroke closes smoothly.
pub const ELLIPSE_POINTS: usize = 32;

/// The least distance between neighbouring points of a stroke, in mm: what a sketch asks of the
/// points of a drawn 3D curve.
pub const LEAST_SPACING: f64 = 1e-9;

/// The largest coordinate a sketch keeps, in mm.
pub const MAX_COORD: f64 = 1e9;

/// Angle steps a constrained line or arrow keeps to: 24 directions, 15° apart.
const LINE_STEPS: usize = 24;

/// The plane a shape lies on: through the shape's first corner, along `x_axis` and `y_axis` (`y_axis`
/// made square to `x_axis`).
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

/// Why a shape has no strokes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeError {
    /// The plane's axes are not two directions: one has no length, or they are parallel, or a
    /// number is not finite.
    Plane,
    /// The shape collapses on its plane: a line or an arrow whose ends meet, a rectangle or an
    /// ellipse without a width or a height, or strokes whose points come closer than
    /// [`LEAST_SPACING`].
    NoSize,
    /// A point of the shape lies beyond [`MAX_COORD`], or a number is not finite.
    OutOfRange,
}

/// The strokes of `shape` from `from` to `to` on `plane`, each stroke its world points, for a
/// brush `diameter` mm wide (an arrow's head grows with it). `to` is moved onto the plane through
/// `from`.
pub fn strokes(shape: Shape, from: [f64; 3], to: [f64; 3], plane: ShapePlane, diameter: f64) -> Result<Vec<Vec<Vec3>>, ShapeError> {
    let frame = Frame::new(from, plane)?;
    let [s, t] = frame.coordinates(to).ok_or(ShapeError::OutOfRange)?;
    // A flat ellipse would still have distinct neighbouring points: ask for both sides.
    if matches!(shape, Shape::Rectangle | Shape::Ellipse) && !(s.abs() >= LEAST_SPACING && t.abs() >= LEAST_SPACING) {
        return Err(ShapeError::NoSize);
    }
    let strokes = match shape {
        Shape::Line => vec![vec![frame.at(0.0, 0.0), frame.at(s, t)]],
        Shape::Arrow => {
            let length = s.hypot(t);
            if !(length >= LEAST_SPACING) {
                return Err(ShapeError::NoSize);
            }
            let (along_s, along_t) = (s / length, t / length);
            let head = arrow_head(length, diameter);
            let (base_s, base_t) = (s - along_s * head, t - along_t * head);
            // The left of the shaft, a quarter turn from it on the plane.
            let wing = |sign: f64| frame.at(base_s - along_t * head * 0.5 * sign, base_t + along_s * head * 0.5 * sign);
            let tip = frame.at(s, t);
            vec![vec![frame.at(0.0, 0.0), tip], vec![wing(1.0), tip], vec![wing(-1.0), tip]]
        }
        Shape::Rectangle => {
            let corners = [frame.at(0.0, 0.0), frame.at(s, 0.0), frame.at(s, t), frame.at(0.0, t)];
            (0..4).map(|i| vec![corners[i], corners[(i + 1) % 4]]).collect()
        }
        Shape::Ellipse => {
            let (half_s, half_t) = (s * 0.5, t * 0.5);
            let mut points: Vec<Vec3> = (0..ELLIPSE_POINTS)
                .map(|i| {
                    let angle = TAU * i as f64 / ELLIPSE_POINTS as f64;
                    frame.at(half_s + half_s * angle.cos(), half_t + half_t * angle.sin())
                })
                .collect();
            if let Some(&first) = points.first() {
                points.push(first);
            }
            vec![points]
        }
    };
    check(&strokes)?;
    Ok(strokes)
}

/// `to` constrained, as Shift does while a shape is dragged: a rectangle becomes a square and an
/// ellipse a circle (the larger of the two sides, `to` kept on its side of `from`), and a line or
/// an arrow keeps its length but turns to the nearest 15° step from `plane`'s x axis. `to` comes
/// back on the plane through `from`.
pub fn constrained(shape: Shape, from: [f64; 3], to: [f64; 3], plane: ShapePlane) -> Result<[f64; 3], ShapeError> {
    let frame = Frame::new(from, plane)?;
    let [s, t] = frame.coordinates(to).ok_or(ShapeError::OutOfRange)?;
    let (u, v) = match shape {
        Shape::Rectangle | Shape::Ellipse => {
            let side = s.abs().max(t.abs());
            (side.copysign(s), side.copysign(t))
        }
        Shape::Line | Shape::Arrow => {
            let length = s.hypot(t);
            // The step whose direction leans most towards `to`.
            let step = (0..LINE_STEPS)
                .map(|k| TAU * k as f64 / LINE_STEPS as f64)
                .max_by(|a, b| (s * a.cos() + t * a.sin()).total_cmp(&(s * b.cos() + t * b.sin())))
                .unwrap_or(0.0);
            (length * step.cos(), length * step.sin())
        }
    };
    let point = frame.at(u, v);
    in_range(point).then_some([point.x, point.y, point.z]).ok_or(ShapeError::OutOfRange)
}

/// How far an arrow's head reaches back from its tip, in mm: a quarter of the arrow, held from 3
/// to 12 brush widths, and never more than half the arrow. Its two strokes spread half as far to
/// each side.
fn arrow_head(length: f64, diameter: f64) -> f64 {
    (length * 0.25).max(diameter * 3.0).min(diameter * 12.0).min(length * 0.5)
}

/// A shape's plane as a point and two unit axes square to each other.
struct Frame {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
}

impl Frame {
    fn new(origin: [f64; 3], plane: ShapePlane) -> Result<Self, ShapeError> {
        let origin = Vec3::from(origin);
        if !in_range(origin) {
            return Err(ShapeError::OutOfRange);
        }
        let x = Vec3::from(plane.x_axis).normalized().ok_or(ShapeError::Plane)?;
        let y_axis = Vec3::from(plane.y_axis);
        let y = (y_axis - x * y_axis.dot(x)).normalized().ok_or(ShapeError::Plane)?;
        Ok(Self { origin, x, y })
    }

    /// Where `point` lies along the two axes from the origin; `None` for a number that is not finite.
    fn coordinates(&self, point: [f64; 3]) -> Option<[f64; 2]> {
        let d = Vec3::from(point) - self.origin;
        let (s, t) = (d.dot(self.x), d.dot(self.y));
        (s.is_finite() && t.is_finite()).then_some([s, t])
    }

    fn at(&self, s: f64, t: f64) -> Vec3 {
        self.origin + self.x * s + self.y * t
    }
}

fn in_range(p: Vec3) -> bool {
    [p.x, p.y, p.z].iter().all(|c| c.is_finite() && c.abs() < MAX_COORD)
}

/// The sketch's rules for a drawn 3D curve, on every stroke.
fn check(strokes: &[Vec<Vec3>]) -> Result<(), ShapeError> {
    for stroke in strokes {
        if !stroke.iter().all(|p| in_range(*p)) {
            return Err(ShapeError::OutOfRange);
        }
        if stroke.len() < 2 || stroke.windows(2).any(|w| !(w[0].dist(w[1]) >= LEAST_SPACING)) {
            return Err(ShapeError::NoSize);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
