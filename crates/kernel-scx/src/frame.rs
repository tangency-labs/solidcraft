//! SolidCraft's positions, directions and axes in scx's types, in millimetres on both sides.

use scx_num::frame::Frame;
use scx_num::vector3d::{Point3, UnitVec3, Vec3 as Direction};
use solidcraft_kernel_api::{BackendError, Vec3};

pub(crate) fn point(p: Vec3) -> Point3 {
    Point3::new(p.x, p.y, p.z)
}

pub(crate) fn vector(v: Vec3) -> Direction {
    Direction::new(v.x, v.y, v.z)
}

/// The direction of `v`; `None` for no length, or one that is not finite.
pub(crate) fn direction(v: Vec3) -> Option<UnitVec3> {
    vector(v).length_and_unit().map(|(_, unit)| unit)
}

/// The frame at `origin` along the world's axes.
pub(crate) fn upright(origin: Vec3) -> Result<Frame, BackendError> {
    frame(origin, Vec3::Z, Vec3::X)
}

/// The frame at `origin` with z along `z` and x towards `x`.
pub(crate) fn frame(origin: Vec3, z: Vec3, x: Vec3) -> Result<Frame, BackendError> {
    Frame::new(point(origin), vector(z), vector(x)).ok_or_else(|| BackendError::Invalid("a zero or non-finite position or axis".into()))
}
