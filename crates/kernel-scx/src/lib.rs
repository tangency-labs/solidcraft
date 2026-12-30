//! scx (<https://github.com/tangency-labs/scx>, Apache-2.0) behind the kernel interface: scx's
//! bodies held for SolidCraft, and scx's operations handed to the router.
//!
//! [`ScxKernel`] makes a box, a cylinder, a sphere and a torus so far; the operations come one
//! family at a time (<https://github.com/tangency-labs/solidcraft/issues/42580>), and what it does
//! not make it declines, so the router counts it or refuses it. A body stays scx's own
//! ([`ScxBody`]). Nothing here makes a record: solidcore reads one from the neutral model where
//! something still asks for it.
//!
//! Only a build with `solidcraft-cli`'s `kernel-scx` feature, off by default, holds it; there
//! `--kernel scx` or `SOLIDCRAFT_KERNEL=scx` chooses it. Without this crate's `scx` feature the
//! crate is empty and no scx crate is compiled.

#![cfg(feature = "scx")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod body;
mod primitive;
mod store;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use scx_brep::Document;
use scx_brep::op::{Cx, PlainCx};
use solidcraft_kernel_api::{BackendError, BackendId, HeldBody, HeldKernel, Primitive, StoredBody, watch};

pub use body::ScxBody;

/// The kernel's name: what `SOLIDCRAFT_KERNEL`, `--kernel` and `--kernel-route` call it.
pub const NAME: &str = "scx";

/// The scx release this is built with, which the workspace manifest pins (a test holds the two
/// together).
const RELEASE: &str = "0.5.0";

/// The most work one call of scx may do, in scx's units: a call that runs away ends in an error.
const WORK_BUDGET: u64 = 1 << 30;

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

    fn restore(&self, stored: &StoredBody) -> Option<Result<Arc<dyn HeldBody>, BackendError>> {
        Some(held(store::read(stored)))
    }
}

/// An scx body as the router holds it.
fn held(made: Result<ScxBody, BackendError>) -> Result<Arc<dyn HeldBody>, BackendError> {
    made.map(|body| Arc::new(body) as Arc<dyn HeldBody>)
}

/// `call` run with a context for one call of scx over `doc`, unless the work it is for was
/// cancelled.
fn with_cx<T>(what: &str, doc: &Document, call: impl FnOnce(&mut Cx<'_>) -> Result<T, BackendError>) -> Result<T, BackendError> {
    if watch::cancelled() {
        return Err(BackendError::Cancelled(what.to_owned()));
    }
    call(&mut PlainCx::with_budget(WORK_BUDGET).cx(doc))
}

/// scx's error `e` at `what`, for a reason that is neither the input nor a cancel.
fn failed(what: &str, e: impl std::fmt::Display) -> BackendError {
    BackendError::Failed(format!("scx {what}: {e}"))
}
