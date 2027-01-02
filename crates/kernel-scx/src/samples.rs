//! Bodies with curved walls that nothing the adapter makes has yet, most of which the neutral model
//! holds only as nets: for the tests here and for those of solidcraft-cli, where solidcore reads what
//! scx writes. Compiled for this crate's tests and with the `test-support` feature, which only
//! `[dev-dependencies]` turn on.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::Arc;

use scx_brep::op::Cx;
use scx_brep::{Brep, Document, FaceId};
use scx_make::{MakeError, Path, PathFrame, Piece, Screw, ScrewAxis, Shape};
use scx_num::error::ErrorKind;
use scx_num::frame::{Frame, Sense};
use scx_num::vector2d::Point2;
use scx_num::vector3d::UnitVec3;
use scx_planar::{Region, Segment};
use solidcraft_kernel_api::{BackendError, HeldBody, Vec3};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::frame::{frame, point, upright};
use crate::refusal::sorted;

/// Two turns of a coil: a square stood on its corner, half a square millimetre round a middle 5.5
/// from the axis, which is the world's y axis, rising 2 a turn. Four walls and two flat ends.
///
/// # Errors
/// scx does not make it.
pub fn coil() -> Result<Arc<dyn HeldBody>, BackendError> {
    turned("coil", polygon(&[[5.0, 0.0], [5.5, -0.5], [6.0, 0.0], [5.5, 0.5]]), 2.0, 2.0)
}

/// Three turns of a spring of wire 2 thick, its middle 10 from the axis, which is the world's y axis,
/// rising 5 a turn. One wall and two flat ends.
///
/// # Errors
/// scx does not make it.
pub fn spring() -> Result<Arc<dyn HeldBody>, BackendError> {
    turned("spring", vec![wire(10.0)?], 5.0, 3.0)
}

/// The circle of radius 1 with its middle at `x`.
fn wire(x: f64) -> Result<Segment, BackendError> {
    let circle = Segment::circle_seamed_at(Point2::new(x, 0.0), 1.0, Point2::new(x + 1.0, 0.0), Sense::Forward);
    circle.ok_or_else(|| BackendError::Invalid("the wire's circle".into()))
}

/// The same wire along the helix its middle runs on, its section square to the helix and not in a plane
/// through the axis, which is the world's z axis here. scx makes its one wall as a spline surface.
///
/// # Errors
/// scx does not make it.
pub fn wire_along_a_helix() -> Result<Arc<dyn HeldBody>, BackendError> {
    let what = "wire along a helix";
    let (start, rise) = (Vec3::new(10.0, 0.0, 0.0), 5.0 / TAU);
    let helix = Piece::Helix { centre: point(Vec3::ZERO), axis: UnitVec3::Z, start: point(start), angle: 3.0 * TAU, rise };
    let path = Path::new(&[helix], Document::default().resolution()).map_err(|e| sorted(what, ErrorKind::Refused, e))?;
    let square = frame(start, Vec3::new(0.0, 10.0, rise), Vec3::X)?;
    sample(what, vec![wire(0.0)?], &square, |region, plane, cx| {
        scx_make::sweep(region, plane, &path, &PathFrame::Shaped(Shape::PLAIN), cx).map(|made| made.body)
    })
}

/// A square bar 10 by 10, 50 tall on the origin, turned a quarter about its middle on the way up.
/// Four walls and two flat ends.
///
/// # Errors
/// scx does not make it.
pub fn twisted_bar() -> Result<Arc<dyn HeldBody>, BackendError> {
    bar("twisted bar", Shape { twist: FRAC_PI_2, ..Shape::PLAIN })
}

/// A square bar 10 by 10 at the origin and 5 by 5 at its top, 50 up. Four walls and two flat ends.
///
/// # Errors
/// scx does not make it.
pub fn narrowing_bar() -> Result<Arc<dyn HeldBody>, BackendError> {
    bar("narrowing bar", Shape { end_scale: 0.5, ..Shape::PLAIN })
}

/// `sides` turned about the world's y axis, rising `pitch` a turn.
fn turned(what: &str, sides: Vec<Segment>, pitch: f64, turns: f64) -> Result<Arc<dyn HeldBody>, BackendError> {
    sample(what, sides, &upright(Vec3::ZERO)?, |region, plane, cx| {
        let motion = Screw { pitch, turns, law: Vec::new() };
        scx_make::screw(region, plane, ScrewAxis::of(plane), &motion, cx).map(|made| made.body)
    })
}

/// A square 10 by 10 about the origin carried 50 up, changed on the way as `shape` says.
fn bar(what: &str, shape: Shape) -> Result<Arc<dyn HeldBody>, BackendError> {
    let up = Piece::Line { from: point(Vec3::ZERO), to: point(Vec3::new(0.0, 0.0, 50.0)) };
    let path = Path::new(&[up], Document::default().resolution()).map_err(|e| sorted(what, ErrorKind::Refused, e))?;
    sample(what, polygon(&[[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]), &upright(Vec3::ZERO)?, |region, plane, cx| {
        scx_make::sweep(region, plane, &path, &PathFrame::Shaped(shape), cx).map(|made| made.body)
    })
}

fn polygon(corners: &[[f64; 2]]) -> Vec<Segment> {
    let at = |&[x, y]: &[f64; 2]| Point2::new(x, y);
    corners.iter().zip(corners.iter().cycle().skip(1)).map(|(a, b)| Segment::line(at(a), at(b))).collect()
}

/// What `make` makes of the region inside `sides` on `plane`.
fn sample(
    what: &str,
    sides: Vec<Segment>,
    plane: &Frame,
    make: impl FnOnce(&Region, &Frame, &mut Cx<'_>) -> Result<Brep, MakeError>,
) -> Result<Arc<dyn HeldBody>, BackendError> {
    let doc = Document::default();
    let region = Region::new(sides, Vec::new(), doc.resolution()).map_err(|e| sorted(what, e.kind(), e))?;
    let body = with_cx(what, &doc, |cx| make(&region, plane, cx).map_err(|e| sorted(what, e.kind(), e)))?;
    let faces: Vec<FaceId> = body.faces().map(|f| f.id()).collect();
    Ok(Arc::new(ScxBody::from_nothing_and(body, &[], &faces)?))
}
