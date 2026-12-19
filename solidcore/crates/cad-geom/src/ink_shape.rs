//! The strokes of a brush shape drawn with one drag: a line, an arrow, a rectangle or an ellipse
//! laid out on a flat plane, as ink strokes (each a smooth curve through its points). A corner
//! needs a stroke to end there, so a rectangle is four straight strokes and an arrow its shaft
//! and the two strokes of its head. An ellipse is one closed stroke through [`ELLIPSE_POINTS`]
//! points on it.
//!
//! The strokes meet the rules a sketch keeps for a drawn 3D curve: neighbouring points at least
//! [`LEAST_SPACING`] apart and every coordinate within [`MAX_COORD`]. A shape that cannot keep them
//! has no strokes. An application's 3D Brush chooses the shape, the arrow head's size and the
//! steps a constrained line keeps to, and calls these.

use std::f64::consts::TAU;

use cad_values::Vec3;

use crate::det;
use crate::vec_geom::Vec3Geom;

/// A shape drawn with one drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// One straight stroke between the two points.
    Line,
    /// A line with a two-stroke head at its far end.
    Arrow,
    /// Four straight strokes round the rectangle with the two points as opposite corners.
    Rectangle,
    /// One closed stroke round the ellipse inside that rectangle.
    Ellipse,
}

/// Points round an ellipse, the last one on the first, so the stroke closes smoothly.
pub const ELLIPSE_POINTS: usize = 32;

/// The least distance between neighbouring points of a stroke, in mm: what a sketch asks of the
/// points of a drawn 3D curve.
pub const LEAST_SPACING: f64 = 1e-9;

/// The largest coordinate a sketch keeps, in mm.
pub const MAX_COORD: f64 = 1e9;

/// The plane a shape lies on: through the shape's first corner, along `x_axis` and `y_axis` (`y_axis`
/// made square to `x_axis`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapePlane {
    /// The plane's first direction.
    pub x_axis: [f64; 3],
    /// A second direction on the plane, not parallel to `x_axis`.
    pub y_axis: [f64; 3],
}

impl Default for ShapePlane {
    fn default() -> Self {
        Self {
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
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

/// The strokes of `shape` from `from` to `to` on `plane`, each stroke its world points. An
/// arrow's head reaches back `arrow_head(length)` from its tip, for an arrow `length` long, and
/// its two strokes spread half as far to each side. `to` is moved onto the plane through `from`.
pub fn strokes(
    shape: Shape,
    from: [f64; 3],
    to: [f64; 3],
    plane: ShapePlane,
    arrow_head: impl Fn(f64) -> f64,
) -> Result<Vec<Vec<Vec3>>, ShapeError> {
    let frame = Frame::new(from, plane)?;
    let [s, t] = frame.coordinates(to).ok_or(ShapeError::OutOfRange)?;
    // A flat ellipse would still have distinct neighbouring points: ask for both sides.
    if matches!(shape, Shape::Rectangle | Shape::Ellipse)
        && !(s.abs() >= LEAST_SPACING && t.abs() >= LEAST_SPACING)
    {
        return Err(ShapeError::NoSize);
    }
    let strokes = match shape {
        Shape::Line => vec![vec![frame.at(0.0, 0.0), frame.at(s, t)]],
        Shape::Arrow => {
            let length = det::hypot(s, t);
            if too_short(length) {
                return Err(ShapeError::NoSize);
            }
            let (along_s, along_t) = (s / length, t / length);
            let head = arrow_head(length);
            let (base_s, base_t) = (s - along_s * head, t - along_t * head);
            // The left of the shaft, a quarter turn from it on the plane.
            let wing = |sign: f64| {
                frame.at(
                    base_s - along_t * head * 0.5 * sign,
                    base_t + along_s * head * 0.5 * sign,
                )
            };
            let tip = frame.at(s, t);
            vec![
                vec![frame.at(0.0, 0.0), tip],
                vec![wing(1.0), tip],
                vec![wing(-1.0), tip],
            ]
        }
        Shape::Rectangle => {
            let corners = [
                frame.at(0.0, 0.0),
                frame.at(s, 0.0),
                frame.at(s, t),
                frame.at(0.0, t),
            ];
            let [a, b, c, d] = corners;
            vec![vec![a, b], vec![b, c], vec![c, d], vec![d, a]]
        }
        Shape::Ellipse => {
            let (half_s, half_t) = (s * 0.5, t * 0.5);
            let mut points: Vec<Vec3> = (0..ELLIPSE_POINTS)
                .map(|i| {
                    let angle = TAU * i as f64 / ELLIPSE_POINTS as f64;
                    frame.at(
                        half_s + half_s * det::cos(angle),
                        half_t + half_t * det::sin(angle),
                    )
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
/// an arrow keeps its length but turns to the nearest of `steps` directions evenly spread round
/// the plane from its x axis. `to` comes back on the plane through `from`.
pub fn constrained(
    shape: Shape,
    from: [f64; 3],
    to: [f64; 3],
    plane: ShapePlane,
    steps: usize,
) -> Result<[f64; 3], ShapeError> {
    let frame = Frame::new(from, plane)?;
    let [s, t] = frame.coordinates(to).ok_or(ShapeError::OutOfRange)?;
    let (u, v) = match shape {
        Shape::Rectangle | Shape::Ellipse => {
            let side = s.abs().max(t.abs());
            (side.copysign(s), side.copysign(t))
        }
        Shape::Line | Shape::Arrow => {
            let length = det::hypot(s, t);
            // The step whose direction leans most towards `to`.
            let step = (0..steps.max(1))
                .map(|k| TAU * k as f64 / steps.max(1) as f64)
                .max_by(|a, b| {
                    (s * det::cos(*a) + t * det::sin(*a))
                        .total_cmp(&(s * det::cos(*b) + t * det::sin(*b)))
                })
                .unwrap_or(0.0);
            (length * det::cos(step), length * det::sin(step))
        }
    };
    let point = frame.at(u, v);
    in_range(point)
        .then_some([point.x, point.y, point.z])
        .ok_or(ShapeError::OutOfRange)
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
        let x = Vec3::from(plane.x_axis)
            .normalized()
            .ok_or(ShapeError::Plane)?;
        let y_axis = Vec3::from(plane.y_axis);
        let y = (y_axis - x * y_axis.dot(x))
            .normalized()
            .ok_or(ShapeError::Plane)?;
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
    [p.x, p.y, p.z]
        .iter()
        .all(|c| c.is_finite() && c.abs() < MAX_COORD)
}

/// Whether a length is under [`LEAST_SPACING`]; a NaN length is too short as well.
fn too_short(length: f64) -> bool {
    length.is_nan() || length < LEAST_SPACING
}

/// The sketch's rules for a drawn 3D curve, on every stroke.
fn check(strokes: &[Vec<Vec3>]) -> Result<(), ShapeError> {
    for stroke in strokes {
        if !stroke.iter().all(|p| in_range(*p)) {
            return Err(ShapeError::OutOfRange);
        }
        if stroke.len() < 2
            || stroke.windows(2).any(|w| match w {
                [a, b] => too_short(a.dist(*b)),
                _ => true,
            })
        {
            return Err(ShapeError::NoSize);
        }
    }
    Ok(())
}
