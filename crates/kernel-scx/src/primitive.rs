//! The primitives scx makes, each face with the role solidcore's own construction gives it: a box
//! is its base rectangle extruded (its sides at -y, +x, +y and -x, in that order), a cylinder its
//! base circle extruded, a sphere a half disc's arc revolved and a torus a circle revolved.

use cad_geom::prelude::*;
use scx_brep::{Brep, Document, FaceId};
use scx_make::MakeError;
use scx_num::frame::Frame;
use scx_num::units::Length;
use scx_num::vector3d::{Point3, Vec3 as XVec3};
use solidcraft_kernel_api::history::FaceOrigin;
use solidcraft_kernel_api::op_values::SEAM_ANGLE;
use solidcraft_kernel_api::{BackendError, Plane, Primitive, Vec3};

use crate::body::ScxBody;
use crate::{failed, with_cx};

/// Primitive `p`, or `None` for one this adapter does not make.
///
/// # Errors
/// scx refuses the sizes, or the work was cancelled.
pub(crate) fn make(p: &Primitive) -> Option<Result<ScxBody, BackendError>> {
    Some(match *p {
        Primitive::Box { a, b } => block(a, b),
        Primitive::Cylinder { base, axis, radius, height } => cylinder(base, axis, radius, height),
        Primitive::Sphere { center, radius } => sphere(center, radius),
        Primitive::Torus { center, major, minor } => torus(center, major, minor),
        Primitive::Wedge { .. } => return None,
    })
}

/// A face swept from segment `segment` of the profile.
fn side(face: FaceId, segment: usize) -> (FaceId, FaceOrigin) {
    (face, FaceOrigin::Profile { segment })
}

/// The cap at the start of the sweep, or at its end.
fn cap(face: FaceId, end: bool) -> (FaceId, FaceOrigin) {
    (face, FaceOrigin::Cap { end })
}

fn block(a: Vec3, b: Vec3) -> Result<ScxBody, BackendError> {
    let (low, high) = (a.min(b), a.max(b));
    let size = high - low;
    let size = [size.x, size.y, size.z].map(Length::from_mm);
    let frame = upright(low)?;
    primitive("box", |cx| {
        scx_make::block(&frame, size, cx).map(|m| {
            let mut roles = vec![cap(m.faces.bottom, false), cap(m.faces.top, true)];
            roles.extend(m.faces.sides.into_iter().enumerate().map(|(segment, face)| side(face, segment)));
            (m.body, roles)
        })
    })
}

fn cylinder(base: Vec3, axis: Vec3, radius: f64, height: f64) -> Result<ScxBody, BackendError> {
    let plane = Plane::from_normal(base, axis).ok_or_else(|| BackendError::Invalid("cylinder axis".into()))?;
    // Where solidcore starts the circle: a wall's seam is off the frame's axes, where a pick at a
    // rim is likely, and a wall picked or named by its seam is the same one on both kernels.
    let start = plane.turned(SEAM_ANGLE).x;
    let normal = plane.normal();
    // A negative height runs down the axis from the base, whose cap is then the upper one.
    let down = height < 0.0;
    let foot = if down { base + normal * height } else { base };
    let frame = frame(foot, normal, start)?;
    primitive("cylinder", |cx| {
        scx_make::cylinder(&frame, Length::from_mm(radius), Length::from_mm(height.abs()), cx)
            .map(|m| (m.body, vec![side(m.faces.wall, 0), cap(m.faces.bottom, down), cap(m.faces.top, !down)]))
    })
}

fn sphere(center: Vec3, radius: f64) -> Result<ScxBody, BackendError> {
    let frame = upright(center)?;
    primitive("sphere", |cx| scx_make::sphere(&frame, Length::from_mm(radius), cx).map(|m| (m.body, vec![side(m.faces.face, 0)])))
}

fn torus(center: Vec3, major: f64, minor: f64) -> Result<ScxBody, BackendError> {
    // scx also makes the torus whose tube just meets its axis; a primitive's is a ring.
    let hole = major - minor;
    if hole <= Document::default().resolution().zone().mm() {
        return Err(BackendError::Invalid(format!("torus: a tube of radius {minor} closes the ring of radius {major}")));
    }
    let frame = upright(center)?;
    primitive("torus", |cx| {
        scx_make::torus(&frame, Length::from_mm(major), Length::from_mm(minor), cx).map(|m| (m.body, vec![side(m.faces.face, 0)]))
    })
}

/// What `make` builds, held with its faces' roles as its history.
fn primitive(
    what: &str,
    make: impl FnOnce(&mut scx_brep::op::Cx<'_>) -> Result<(Brep, Vec<(FaceId, FaceOrigin)>), MakeError>,
) -> Result<ScxBody, BackendError> {
    let (body, roles) = with_cx(what, &Document::default(), |cx| make(cx).map_err(|e| refused(what, &e)))?;
    ScxBody::from_nothing(body, &roles)
}

/// scx's refusal of a primitive as the interface sorts them.
fn refused(what: &str, e: &MakeError) -> BackendError {
    match e {
        MakeError::Refused(_) => BackendError::Invalid(format!("{what}: {e}")),
        MakeError::Stopped(_) => BackendError::Cancelled(what.to_owned()),
        e => failed(what, e),
    }
}

/// The frame at `origin` along the world's axes.
fn upright(origin: Vec3) -> Result<Frame, BackendError> {
    frame(origin, Vec3::Z, Vec3::X)
}

/// The frame at `origin` with z along `z` and x towards `x`.
fn frame(origin: Vec3, z: Vec3, x: Vec3) -> Result<Frame, BackendError> {
    let vector = |v: Vec3| XVec3::new(v.x, v.y, v.z);
    Frame::new(Point3::new(origin.x, origin.y, origin.z), vector(z), vector(x))
        .ok_or_else(|| BackendError::Invalid("a zero or non-finite position or axis".into()))
}
