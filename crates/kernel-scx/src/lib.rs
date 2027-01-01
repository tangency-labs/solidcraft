//! scx (<https://github.com/tangency-labs/scx>, Apache-2.0) behind the kernel interface: scx's
//! bodies held for SolidCraft, and scx's operations handed to the router.
//!
//! [`ScxKernel`] makes a box, a cylinder, a sphere and a torus, reads another kernel's body from the
//! neutral model, joins, cuts, intersects and splits solids, and drafts faces so far; the other operations come one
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
mod draft;
mod drawn;
mod frame;
mod history;
mod picks;
mod primitive;
mod read;
mod refusal;
#[cfg(any(test, feature = "test-support"))]
pub mod samples;
mod split;
mod store;
#[cfg(test)]
mod tests;
mod warned;

use std::sync::Arc;

use solidcraft_kernel_api::{
    BackendError, BackendId, BoolOp, HandedOver, HeldBody, HeldKernel, HeldSplitTool, NeutralBody, Plane, Primitive, StoredBody, Vec3,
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

    fn draft(&self, body: &dyn HeldBody, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(ours(body).and_then(|body| draft::make(body, faces, neutral, pull, angle))))
    }

    fn split_body(&self, body: &dyn HeldBody, tool: &HeldSplitTool<'_>) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(ours(body).and_then(|body| split::by_tool(body, tool)).map(all_held))
    }

    fn split_body_by_faces(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
        faces: &[u64],
    ) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
        Some(ours(body).and_then(|body| split::by_faces(body, ours(sheet)?, face, faces)).map(all_held))
    }

    fn split_body_by_sheet_where_it_cuts(
        &self,
        body: &dyn HeldBody,
        sheet: &dyn HeldBody,
        face: u64,
    ) -> Option<Result<Option<Vec<Arc<dyn HeldBody>>>, BackendError>> {
        Some(ours(body).and_then(|body| split::where_it_cuts(body, ours(sheet)?, face)).map(|parts| parts.map(all_held)))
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

fn all_held(bodies: Vec<ScxBody>) -> Vec<Arc<dyn HeldBody>> {
    bodies.into_iter().map(|body| Arc::new(body) as Arc<dyn HeldBody>).collect()
}

/// `body` as scx holds it.
fn ours(body: &dyn HeldBody) -> Result<&ScxBody, BackendError> {
    body.as_any().downcast_ref().ok_or_else(|| BackendError::Invalid(format!("a body {} holds, given to scx", body.backend().0)))
}
