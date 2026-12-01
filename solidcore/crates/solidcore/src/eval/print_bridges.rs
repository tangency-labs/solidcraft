//! Print bridges: where a part, printed with its layers stacked along a direction, has a hole
//! whose first layer would hang in the air, so a one-layer floor there lets the slicer bridge it.
//!
//! Two shapes are found, both from the record's exact faces ([`query::Record`]) and never from a
//! mesh:
//!
//! - **A step**: a planar face whose outward normal points against the print direction (so
//!   the material lies above it, over empty space) and that has a circular inner loop whose
//!   other side is a hole wall (a cylinder whose material lies outside it) coaxial with the
//!   print direction and standing on that loop, rising above the plane. That is a counterbore
//!   printed upside down, or a hole that opens onto a ledge above: the wide opening is bridged
//!   by the ledge, and the narrow hole above it has nothing under its first layer. The floor
//!   is a disc of the narrow hole's radius at the step plane. A planar face at the lowest
//!   height of the body (the print bed) is never a step.
//! - **A roof**: a hole wall (a cylinder whose material lies outside it) whose axis is square to
//!   the print direction and whose surface covers the direction's top point, so the round roof
//!   of a horizontal hole overhangs. The floor is a strip across the hole where the wall has
//!   turned 45 degrees from the vertical, the width of the chord there and the length of the
//!   wall; it leaves `room` of the radius above it for the strip's layer.
//!
//! Each finding names its faces by their index in the record, and says where its floor goes as a
//! plane (normal along the print direction) and the outline to extrude in it: the caller extrudes
//! one layer from the plane. Nothing here meshes the body.
//!
//! Not upstream: SolidCraft's print bridges (tangency-labs/solidcraft#21070, MIT OR Apache-2.0).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::curve::CurveEval;
use super::geometry::Surface;
use super::hole_stacks::{frame_axis, frame_extent, material_outside};
use super::query::{Face, Loop, Record};
use super::vec::{v3, VecExt};
use crate::error::{Result, SolidError};
use crate::math::Vec3;

/// What [`find`] names in its refusals.
const OP: &str = "print_bridges";
/// Most faces one call reads.
const MAX_FACES: usize = 20_000;
/// Most edges one loop may have for the loop to be read as a circle.
const MAX_LOOP_EDGES: usize = 16;
/// How far from parallel (in the cosine) two directions may be to count as parallel.
const PARALLEL: f64 = 1.0 - 1e-6;
/// How far from square (in the cosine) a hole's axis may be to the print direction.
const SQUARE: f64 = 1e-4;
/// Heights closer than this, in mm, are one height.
const LEVEL: f64 = 1e-4;
/// How far a loop's points may sit from their circle, relative to `1 + radius`.
const ROUND: f64 = 1e-5;

/// What kind of overhang a finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A downward planar step with a smaller hole continuing upward from it.
    Step,
    /// The round roof of a horizontal hole.
    Roof,
}

/// One place that wants a floor.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// What it is.
    pub kind: Kind,
    /// The face that names it: the step plane's face, or the roof's wall.
    pub face: usize,
    /// The hole wall: the narrow hole's wall above a step, or the roof's wall again.
    pub wall: usize,
    /// The floor's plane origin: the disc's centre at the step plane, or the strip's centre.
    pub origin: Vec3,
    /// The plane's unit x axis: the print direction crossed into it, or the hole's axis.
    pub x: Vec3,
    /// The plane's unit y axis, so that `x` cross `y` is the print direction.
    pub y: Vec3,
    /// A step's disc radius, or the roof hole's radius.
    pub radius: f64,
    /// A strip's length along `x` (0 for a step).
    pub length: f64,
    /// A strip's width along `y` (0 for a step).
    pub width: f64,
    /// The thickest layer a roof's strip can have inside the hole; `None` for a step.
    pub room: Option<f64>,
}

/// The step and roof findings of one record for printing along `direction`, in face order.
///
/// # Errors
/// [`SolidError::InvalidInput`] with `operation` [`OP`] when `direction` is not a finite non-zero
/// vector, or the record holds more than [`MAX_FACES`] faces.
pub fn find(record: &Record, direction: Vec3) -> Result<Vec<Finding>, SolidError> {
    let Some(d) = direction.normalized() else {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "the print direction must be a finite, non-zero vector",
        });
    };
    if record.faces.len() > MAX_FACES {
        return Err(SolidError::InvalidInput {
            operation: OP,
            reason: "a body of more than 20000 faces",
        });
    }
    let low = lowest(record, d);
    let mut out = Vec::new();
    for (index, face) in record.faces.iter().enumerate() {
        match face.surface.as_ref() {
            Some(Surface::Plane { .. } | Surface::PlaneThrough { .. }) => {
                step(record, index, face, d, low, &mut out);
            }
            Some(Surface::Cylinder { frame, radius }) if material_outside(face.forward) => {
                if let Some(f) = roof(index, face, frame, *radius, d) {
                    out.push(f);
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The lowest height along `d` of any edge's ends and middle (the print bed), or infinity for a
/// body with no readable edge.
fn lowest(record: &Record, d: Vec3) -> f64 {
    let mut low = f64::INFINITY;
    for e in &record.edges {
        let Some(eval) = e.curve.as_ref().and_then(|c| CurveEval::new(c).ok()) else {
            continue;
        };
        for t in [
            e.interval[0],
            e.interval[0] / 2.0 + e.interval[1] / 2.0,
            e.interval[1],
        ] {
            if let Some(p) = eval.point(t) {
                if p.is_finite() {
                    low = low.min(p.dot(d));
                }
            }
        }
    }
    low
}

/// A planar face's point and outward unit normal; `None` for a face no shell lists or a
/// degenerate plane.
fn outward(face: &Face) -> Option<(Vec3, Vec3)> {
    let (origin, u, v) = match face.surface.as_ref()? {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => (v3(*origin), v3(*u_axis), v3(*v_axis)),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = v3(*origin);
            (o, v3(*u_point) - o, v3(*v_point) - o)
        }
        _ => return None,
    };
    let n = u.cross(v).normalized()?;
    let n = if face.forward? { n } else { n * -1.0 };
    origin.is_finite().then_some((origin, n))
}

/// The circle a loop is: its centre, radius and first edge; `None` for a vertex loop, a loop
/// of more than [`MAX_LOOP_EDGES`] edges, or points that are not round.
fn circle_of(record: &Record, l: &Loop) -> Option<(Vec3, f64, usize)> {
    let Loop::Edges(uses) = l else { return None };
    if uses.is_empty() || uses.len() > MAX_LOOP_EDGES {
        return None;
    }
    let first = uses.first()?.edge;
    let mut pts: Vec<Vec3> = Vec::new();
    for u in uses {
        let e = record.edges.get(u.edge)?;
        let eval = CurveEval::new(e.curve.as_ref()?).ok()?;
        for k in 0..=4u8 {
            let t = e.interval[0] + (e.interval[1] - e.interval[0]) * f64::from(k) / 4.0;
            let p = eval.point(t)?;
            if !p.is_finite() {
                return None;
            }
            pts.push(p);
        }
    }
    let n = pts.len();
    let a = *pts.get(1)?;
    let b = *pts.get(n / 2)?;
    let c = *pts.get(n.checked_sub(2)?)?;
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    let w2 = w.len2();
    if w2.is_nan() || w2 <= 1e-18 {
        return None;
    }
    let centre = a + (v * u.len2() - u * v.len2()).cross(w) / (2.0 * w2);
    let radius = a.dist(centre);
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let tol = ROUND * (1.0 + radius);
    pts.iter()
        .all(|p| (p.dist(centre) - radius).abs() <= tol)
        .then_some((centre, radius, first))
}

/// A unit pair `(x, y)` square to `d` with `x` cross `y` equal to `d`.
fn basis(d: Vec3) -> Option<(Vec3, Vec3)> {
    let helper = if d.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let x = d.cross(helper).normalized()?;
    let y = d.cross(x).normalized()?;
    Some((x, y))
}

/// The step findings of planar face `index`.
fn step(record: &Record, index: usize, face: &Face, d: Vec3, low: f64, out: &mut Vec<Finding>) {
    let Some((origin, n)) = outward(face) else {
        return;
    };
    if n.dot(d) > -PARALLEL {
        return;
    }
    let h = origin.dot(d);
    if h <= low + LEVEL {
        return; // on the bed
    }
    let Some((x, y)) = basis(d) else { return };
    for l in &face.loops {
        let Some((centre, radius, edge)) = circle_of(record, l) else {
            continue;
        };
        let Some(e) = record.edges.get(edge) else {
            continue;
        };
        for &g in &e.faces {
            if g == index {
                continue;
            }
            let Some(wall) = record.faces.get(g) else {
                continue;
            };
            let Some(Surface::Cylinder { frame, radius: wr }) = wall.surface.as_ref() else {
                continue;
            };
            if !material_outside(wall.forward) || (*wr - radius).abs() > ROUND * (1.0 + radius) {
                continue;
            }
            let Some((point, axis)) = frame_axis(frame) else {
                continue;
            };
            if axis.dot(d).abs() < PARALLEL {
                continue;
            }
            let Some(t) = frame_extent(wall) else {
                continue;
            };
            let (h0, h1) = ((point + axis * t[0]).dot(d), (point + axis * t[1]).dot(d));
            let (lo, hi) = (h0.min(h1), h0.max(h1));
            if (lo - h).abs() <= LEVEL && hi > h + LEVEL {
                out.push(Finding {
                    kind: Kind::Step,
                    face: index,
                    wall: g,
                    origin: centre,
                    x,
                    y,
                    radius,
                    length: 0.0,
                    width: 0.0,
                    room: None,
                });
                break;
            }
        }
    }
}

/// The roof finding of hole wall `index`, when its axis is square to `d` and the wall covers the
/// top of the hole.
fn roof(
    index: usize,
    face: &Face,
    frame: &super::geometry::Frame,
    radius: f64,
    d: Vec3,
) -> Option<Finding> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let (point, axis) = frame_axis(frame)?;
    if axis.dot(d).abs() > SQUARE {
        return None;
    }
    let (fx, fy) = (v3(frame.x_axis), v3(frame.y_axis));
    let top = d.dot(fy).atan2(d.dot(fx));
    let [u0, u1] = face.domain[0];
    if !(u0.is_finite() && u1.is_finite() && u0 < u1) {
        return None;
    }
    let turn = std::f64::consts::TAU;
    let covers = u1 - u0 >= turn - 1e-6 || (top - u0).rem_euclid(turn) <= u1 - u0 + 1e-9;
    if !covers {
        return None;
    }
    let t = frame_extent(face)?;
    let length = t[1] - t[0];
    if !(length.is_finite() && length > 0.0) {
        return None;
    }
    let level = radius * std::f64::consts::FRAC_1_SQRT_2;
    let mid = point + axis * (t[0] / 2.0 + t[1] / 2.0);
    let x = axis;
    let y = d.cross(x).normalized()?;
    Some(Finding {
        kind: Kind::Roof,
        face: index,
        wall: index,
        origin: mid + d * level,
        x,
        y,
        radius,
        length,
        width: 2.0 * (radius * radius - level * level).sqrt(),
        room: Some(radius - level),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_direction_with_no_length_is_refused() {
        let record = Record::default();
        assert!(find(&record, Vec3::new(0.0, 0.0, 0.0)).is_err());
        assert!(find(&record, Vec3::new(f64::NAN, 0.0, 1.0)).is_err());
        assert!(find(&record, Vec3::new(0.0, 0.0, 1.0)).is_ok_and(|f| f.is_empty()));
    }
}
