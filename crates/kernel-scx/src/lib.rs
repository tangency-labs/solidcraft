//! scx (<https://github.com/tangency-labs/scx>, Apache-2.0) behind the kernel interface: scx's
//! bodies held for SolidCraft, and scx's operations handed to the router.
//!
//! [`ScxKernel`] makes a box, a cylinder, a sphere and a torus, reads another kernel's body from the
//! neutral model, joins, cuts and intersects solids, and makes solid sweeps and lofts so far; the other operations come one
//! family at a time (<https://github.com/tangency-labs/solidcraft/issues/42580>), and what it does
//! not make it declines, so the router counts it or refuses it. A body stays scx's own
//! ([`ScxBody`]). Nothing here makes a record: solidcore reads one from the neutral model where
//! something still asks for it.
//!
//! What every family of operations needs is in a module of its own: a call with its budget and its
//! cancel (`call`), the sorting of scx's errors (`refusal`), the words for its warnings (`warned`),
//! a new body's history over its operands (`history`), the faces, edges and corners named by points
//! (`picks`), a sketch's region as a profile to sweep (`drawn`) and positions and axes in scx's types
//! (`frame`). A family's own errors, warnings and faces stay in its module, which hands them to these.
//!
//! Only a build with `solidcraft-cli`'s `kernel-scx` feature, off by default, holds it; there
//! `--kernel scx` or `SOLIDCRAFT_KERNEL=scx` chooses it. Without this crate's `scx` feature the
//! crate is empty and no scx crate is compiled.

#![cfg(feature = "scx")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod body;
mod boolean;
mod call;
mod drawn;
mod frame;
mod history;
mod loft;
mod picks;
mod primitive;
mod read;
mod refusal;
#[cfg(any(test, feature = "test-support"))]
pub mod samples;
mod store;
mod sweep;
#[cfg(test)]
mod tests;
mod warned;

use std::sync::Arc;

use solidcraft_kernel_api::op_values::LoftShape;
use solidcraft_kernel_api::{
    BackendError, BackendId, BoolOp, HandedOver, HeldBody, HeldKernel, Helix, Loop2, NeutralBody, PathSpan, Plane, PointPath, Primitive, RailFit,
    Region2, StoredBody, SweepOptions, Vec3,
};

pub use body::ScxBody;

/// The kernel's name: what `SOLIDCRAFT_KERNEL`, `--kernel` and `--kernel-route` call it.
pub const NAME: &str = "scx";

/// The scx release this is built with, which the workspace manifest pins (a test holds the two
/// together).
const RELEASE: &str = "0.10.0";

/// The scx kernel.
#[derive(Debug, Default)]
pub struct ScxKernel;

impl HeldKernel for ScxKernel {
    fn backend(&self) -> BackendId {
        BackendId(NAME)
    }

    fn version(&self) -> Option<String> {
        Some(store::version())
    }

    fn primitive(&self, p: &Primitive) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        primitive::make(p).map(held)
    }

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let made = ours(a).and_then(|a| boolean::make(a, ours(b)?, op));
        Some(made.map(|left| left.map(|body| Arc::new(body) as Arc<dyn HeldBody>)))
    }

    fn sweep(&self, plane: &Plane, region: &Region2, path: &[PathSpan], options: &SweepOptions) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(sweep::along(plane, region, path, options)))
    }

    fn sweep_points(
        &self,
        plane: &Plane,
        region: &Region2,
        path: &PointPath,
        options: &SweepOptions,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(sweep::along_points(plane, region, path, options)))
    }

    fn sweep_helix(&self, plane: &Plane, region: &Region2, helix: &Helix<'_>) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(sweep::along_helix(plane, region, helix)))
    }

    fn loft(&self, sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(loft::through(sections, rails, fit)))
    }

    fn loft_regions(&self, sections: &[(Plane, Region2)]) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(loft::through_regions(sections)))
    }

    fn loft_regions_shaped(
        &self,
        sections: &[(Plane, Region2)],
        joins: &[bool],
        shape: &LoftShape,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(loft::through_drawn(sections, joins, shape)))
    }

    fn loft_to_point(
        &self,
        plane: &Plane,
        section: &Loop2,
        apex: Vec3,
        rails: &[Vec<Vec3>],
        fit: RailFit,
    ) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(loft::to_point(plane, section, apex, rails, fit)))
    }

    fn loft_to_point_tangent(&self, plane: &Plane, section: &Loop2, apex: Vec3) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(loft::to_dome(plane, section, apex)))
    }

    fn from_neutral(&self, given: &NeutralBody) -> Option<Result<HandedOver, BackendError>> {
        Some(read::from_neutral(given).map(|read| read.map(|body| Arc::new(body) as Arc<dyn HeldBody>)))
    }

    fn restore(&self, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(store::read(stored)))
    }
}

/// An scx body as the router holds it.
fn held(made: Result<ScxBody, BackendError>) -> Result<Arc<dyn HeldBody>, BackendError> {
    made.map(|body| Arc::new(body) as Arc<dyn HeldBody>)
}

/// `body` as scx holds it.
fn ours(body: &dyn HeldBody) -> Result<&ScxBody, BackendError> {
    body.as_any().downcast_ref().ok_or_else(|| BackendError::Invalid(format!("a body {} holds, given to scx", body.backend().0)))
}
