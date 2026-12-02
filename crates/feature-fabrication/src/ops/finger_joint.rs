//! The geometric measurements and kernel primitives a finger-joint recipe uses.
//!
//! Numeric geometry is computed by the kernel behind the router; this module only adapts the
//! application's coordinate arrays and exposes the resulting primitive API.

use crate::{Refused, Result};
use solidcraft_kernel::affine::{self, AffineRefused, Matrix};
use solidcraft_kernel::ops::{BoolOp, join_pieces, transform_matrix};
use solidcraft_kernel::{Body, KernelError, box_solid, boolean};
use solidcraft_math::Vec3;
use solidcraft_math::prelude::*;

const OP: &str = "finger_joint";

/// The stage of finger-joint generation that failed, with the original refusal.
#[derive(Debug)]
pub struct Failure {
    /// The operation being performed when the error occurred.
    pub stage: &'static str,
    /// The underlying refusal.
    pub source: Refused,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.stage, self.source)
    }
}

impl std::error::Error for Failure {}

impl From<Refused> for Failure {
    fn from(source: Refused) -> Self {
        Self { stage: "finger-joint recipe", source }
    }
}

fn at_stage<T>(stage: &'static str, result: Result<T>) -> std::result::Result<T, Failure> {
    result.map_err(|source| Failure { stage, source })
}

/// The router's error as this module's.
fn kernel<T>(result: std::result::Result<T, KernelError>) -> Result<T> {
    result.map_err(|e| Refused::from_kernel(OP, e))
}

/// A matrix refusal as this module's.
fn matrix<T>(result: std::result::Result<T, AffineRefused>) -> Result<T> {
    result.map_err(|AffineRefused(reason)| Refused { kind: crate::RefusedKind::InvalidInput, operation: OP, reason })
}

/// The exact box of `body`: its least corner then its greatest.
fn bounds(body: &Body) -> Result<([f64; 3], [f64; 3])> {
    let bx = kernel(body.exact_bounds())?;
    Ok((bx.min.into(), bx.max.into()))
}

/// The box from `lower` of side lengths `size`.
fn solid_box(lower: [f64; 3], size: [f64; 3]) -> Result<Body> {
    kernel(box_solid(Vec3::new(lower[0], lower[1], lower[2]), Vec3::new(lower[0] + size[0], lower[1] + size[1], lower[2] + size[2])))
}

/// `body` moved by `m`.
fn moved(body: &Body, m: Matrix) -> Result<Body> {
    kernel(transform_matrix(body, m))
}

pub use crate::finger_joint::{Interval, allowances, cutter_box, pattern};

/// Cutter bodies generated for the first and second plates of a pair.
pub type PairCutterTools = (Option<Body>, Option<Body>);

/// The dominant plate axis from outward planar face normals and areas.
#[must_use]
pub fn plate_axis(faces: &[([f64; 3], f64)]) -> Option<[f64; 3]> {
    let core_faces: Vec<_> = faces.iter().map(|(normal, area)| (Vec3::from(*normal), *area)).collect();
    crate::finger_joint::plate_axis(&core_faces).map(Into::into)
}

/// The unit direction where two plate planes cross, or `None` for parallel planes.
#[must_use]
pub fn joint_line(first: [f64; 3], second: [f64; 3]) -> Option<[f64; 3]> {
    crate::finger_joint::joint_line(Vec3::from(first), Vec3::from(second)).map(Into::into)
}

/// A right-handed finger-joint frame, rows as images of x, y and z and then translation.
#[must_use]
pub fn frame(line: [f64; 3], normal: [f64; 3], origin: [f64; 3]) -> Option<Matrix> {
    crate::finger_joint::frame(Vec3::from(line), Vec3::from(normal), Vec3::from(origin))
}

/// The midpoint of a finite ordered box, as measured by the kernel.
#[must_use]
pub fn bounds_center(lower: [f64; 3], upper: [f64; 3]) -> Option<[f64; 3]> {
    crate::finger_joint::bounds_center(lower, upper).map(Into::into)
}

/// The outward normals and areas of `body`'s planar faces, in face order.
fn planar_face_areas(body: &Body) -> Result<Vec<([f64; 3], f64)>> {
    let mut faces = Vec::new();
    for face in 0..body.face_count() {
        if let Some(plane) = body.planar_face(face) {
            let area = kernel(body.face_area(face))?.ok_or_else(|| Refused::argument(OP))?;
            faces.push((plane.x.cross(plane.y).into(), area));
        }
    }
    Ok(faces)
}

/// Build the rectangular through-cut tools for two intersecting plates in their shared frame.
///
/// Each connected overlap region gets its own pattern. The returned bodies are disconnected
/// compounds of the box cutters for the first and second plates, respectively. `None` means the
/// plates have no positive-volume overlap or their axes are parallel. A body without a unique
/// dominant plate axis is refused with an error.
///
/// # Errors
/// The kernel's errors measuring, intersecting, transforming or constructing cutter bodies;
/// `Refused` when no positive segment width remains after applying offsets and clearance.
pub fn pair_tools(
    first: &Body,
    second: &Body,
    first_world: Matrix,
    second_world: Matrix,
    feature_world: Matrix,
    count: usize,
    clearance: f64,
    edge_offset: f64,
    inverted: bool,
) -> std::result::Result<Option<PairCutterTools>, Failure> {
    if count == 0 || count > 64 || !clearance.is_finite() || clearance < 0.0 || !edge_offset.is_finite() || edge_offset < 0.0 {
        return Err(Refused::argument(OP).into());
    }
    let inverse_feature = matrix(affine::inverse(&feature_world))?;
    let first_to_feature = matrix(affine::then(&inverse_feature, &first_world))?;
    let second_to_feature = matrix(affine::then(&inverse_feature, &second_world))?;
    let first_feature = at_stage("transforming the first plate into feature coordinates", moved(first, first_to_feature))?;
    let second_feature = at_stage("transforming the second plate into feature coordinates", moved(second, second_to_feature))?;
    let first_faces = at_stage("measuring the first plate's planar faces", planar_face_areas(&first_feature))?;
    let second_faces = at_stage("measuring the second plate's planar faces", planar_face_areas(&second_feature))?;
    let Some(first_normal) = plate_axis(&first_faces) else {
        return Err(Refused::invalid("plate axis inference", "the first plate has no unique dominant axis").into());
    };
    let Some(second_normal) = plate_axis(&second_faces) else {
        return Err(Refused::invalid("plate axis inference", "the second plate has no unique dominant axis").into());
    };
    // Rectangular cutters are exact for rectangular footprints, but a zero-clearance cutter
    // must not extend across a notch in an orthogonal overlap. Keep angled and clearance-expanded
    // joints on the established through-cut path.
    let normal_dot = crate::finger_joint::normal_dot(Vec3::from(first_normal), Vec3::from(second_normal));
    let clip_stepped_footprint = clearance == 0.0 && normal_dot.abs() <= 1e-6;
    let Some(line) = joint_line(first_normal, second_normal) else {
        return Ok(None);
    };
    let Some(overlap) = at_stage("intersecting the two plates", kernel(boolean(&first_feature, &second_feature, BoolOp::Intersect)))? else {
        return Ok(None);
    };
    let mut first_tools = Vec::new();
    let mut second_tools = Vec::new();
    for region in at_stage("reading the plate intersection's regions", kernel(overlap.lumps()))? {
        let (lower, upper) = at_stage("measuring an intersection region", bounds(&region))?;
        let Some(origin) = bounds_center(lower, upper) else {
            return Err(Refused::argument(OP).into());
        };
        let first_frame = frame(line, first_normal, origin).ok_or_else(|| Refused::argument(OP))?;
        let second_frame = frame(line, second_normal, origin).ok_or_else(|| Refused::argument(OP))?;
        let first_pattern =
            at_stage("measuring the first plate's finger pattern", pattern_in_frame(&region, first_frame, count, edge_offset, clearance))?;
        let second_pattern =
            at_stage("measuring the second plate's finger pattern", pattern_in_frame(&region, second_frame, count, edge_offset, clearance))?;
        first_tools.extend(at_stage(
            "building cutters for the first plate",
            cutters_in_frame(&region, &first_feature, first_frame, &first_pattern, !inverted, clearance, clip_stepped_footprint),
        )?);
        second_tools.extend(at_stage(
            "building cutters for the second plate",
            cutters_in_frame(&region, &second_feature, second_frame, &second_pattern, inverted, clearance, clip_stepped_footprint),
        )?);
    }
    let first_tools = at_stage("combining the first plate's cutters", compound_tools(first_tools))?;
    let second_tools = at_stage("combining the second plate's cutters", compound_tools(second_tools))?;
    let first_to_body = matrix(affine::then(&matrix(affine::inverse(&first_world))?, &feature_world))?;
    let second_to_body = matrix(affine::then(&matrix(affine::inverse(&second_world))?, &feature_world))?;
    let first_tools = match first_tools {
        Some(tools) => Some(at_stage("placing the first plate's cutters in body coordinates", moved(&tools, first_to_body))?),
        None => None,
    };
    let second_tools = match second_tools {
        Some(tools) => Some(at_stage("placing the second plate's cutters in body coordinates", moved(&tools, second_to_body))?),
        None => None,
    };
    Ok(Some((first_tools, second_tools)))
}

/// Pattern and allowances for one overlap region, measured in its plate frame.
fn pattern_in_frame(region: &Body, frame: Matrix, count: usize, edge_offset: f64, clearance: f64) -> Result<Vec<Interval>> {
    let inverse = matrix(affine::inverse(&frame))?;
    let (lower, upper) = bounds(&moved(region, inverse)?)?;
    let span = [lower[0], upper[0]];
    let mut intervals = pattern(span, count)?;
    allowances(&mut intervals, span, edge_offset, clearance)?;
    Ok(intervals)
}

/// Whether two placed bodies still have a positive-volume intersection in feature coordinates.
///
/// # Errors
/// The errors transforming or intersecting the bodies.
pub fn pair_intersects(
    first: &Body,
    second: &Body,
    first_world: Matrix,
    second_world: Matrix,
    feature_world: Matrix,
) -> std::result::Result<bool, Failure> {
    let inverse_feature = matrix(affine::inverse(&feature_world))?;
    let first_to_feature = matrix(affine::then(&inverse_feature, &first_world))?;
    let second_to_feature = matrix(affine::then(&inverse_feature, &second_world))?;
    let first = at_stage("transforming the first plate for the post-cut intersection check", moved(first, first_to_feature))?;
    let second = at_stage("transforming the second plate for the post-cut intersection check", moved(second, second_to_feature))?;
    Ok(at_stage("checking the post-cut intersection", kernel(boolean(&first, &second, BoolOp::Intersect)))?.is_some())
}

/// Build one plate's cutter boxes in the shared feature frame.
fn cutters_in_frame(
    overlap: &Body,
    plate: &Body,
    frame: Matrix,
    intervals: &[Interval],
    retain_first: bool,
    clearance: f64,
    clip_stepped_footprint: bool,
) -> Result<Vec<Body>> {
    let inverse = matrix(affine::inverse(&frame))?;
    let local_overlap = moved(overlap, inverse)?;
    let local_plate = moved(plate, inverse)?;
    let (overlap_lower, overlap_upper) = bounds(&local_overlap)?;
    let (plate_lower, plate_upper) = bounds(&local_plate)?;
    let clip_to_overlap = if clip_stepped_footprint {
        let size = crate::finger_joint::bounds_size(overlap_lower, overlap_upper).ok_or_else(|| Refused::argument(OP))?;
        let bounds_box = solid_box(overlap_lower, size)?;
        kernel(boolean(&bounds_box, &local_overlap, BoolOp::Cut))?.is_some()
    } else {
        false
    };
    let mut tools = Vec::new();
    for interval in intervals {
        if interval.retained_by_first == retain_first {
            continue;
        }
        let (origin, size) = cutter_box(*interval, plate_lower, plate_upper, overlap_lower, overlap_upper, clearance)?;
        let tool = solid_box(origin, size)?;
        let tool = if clip_to_overlap {
            let Some(clipped) = kernel(boolean(&tool, &local_overlap, BoolOp::Intersect))? else {
                continue;
            };
            clipped
        } else {
            tool
        };
        tools.push(moved(&tool, frame)?);
    }
    Ok(tools)
}

/// The cutters gathered without sewing, or `None` when a side has no slots to cut.
fn compound_tools(tools: Vec<Body>) -> Result<Option<Body>> {
    match tools.len() {
        0 => Ok(None),
        1 => Ok(tools.into_iter().next()),
        _ => kernel(join_pieces(tools))?.map(Some).ok_or_else(|| Refused::empty(OP)),
    }
}
