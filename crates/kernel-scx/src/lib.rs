//! scx (<https://github.com/tangency-labs/scx>, Apache-2.0) behind the kernel interface: scx's
//! bodies held for SolidCraft, and scx's operations handed to the router.
//!
//! [`ScxKernel`] makes a box, a cylinder, a sphere and a torus, reads another kernel's body from the
//! neutral model, and joins, cuts and intersects solids so far; the other operations come one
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
mod boolean;
mod history;
mod primitive;
mod read;
mod store;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use scx_brep::Document;
use scx_brep::op::{Cx, PlainCx};
use scx_num::budget::Stop;
use solidcraft_kernel_api::{BackendError, BackendId, BoolOp, HandedOver, HeldBody, HeldKernel, NeutralBody, Primitive, StoredBody, watch};

pub use body::ScxBody;

/// The kernel's name: what `SOLIDCRAFT_KERNEL`, `--kernel` and `--kernel-route` call it.
pub const NAME: &str = "scx";

/// The scx release this is built with, which the workspace manifest pins (a test holds the two
/// together).
const RELEASE: &str = "0.10.0";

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

    fn boolean(&self, a: &dyn HeldBody, b: &dyn HeldBody, op: BoolOp) -> Option<Result<Option<Arc<dyn HeldBody>>, BackendError>> {
        let made = ours(a).and_then(|a| boolean::make(a, ours(b)?, op));
        Some(made.map(|left| left.map(|body| Arc::new(body) as Arc<dyn HeldBody>)))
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

/// `call` run with a context for one call of scx over `doc`, unless the work it is for was
/// cancelled. A cancel while it runs sets the flag scx asks as it works, so the call ends at scx's
/// next look at it. Whatever a cancelled call still gives is not used: a read of the neutral model
/// comes back whole, with the stop as one body's error.
fn with_cx<T>(what: &str, doc: &Document, call: impl FnOnce(&mut Cx<'_>) -> Result<T, BackendError>) -> Result<T, BackendError> {
    let stop = Arc::new(Stop::new());
    // Kept to the end of the call: the watch holds the hook weakly.
    let _hook = watch::current().map(|watch| {
        let flag = stop.clone();
        let hook: Arc<dyn Fn() + Send + Sync> = Arc::new(move || flag.set());
        watch.on_cancel(&hook);
        hook
    });
    let cancelled = || stop.is_set() || watch::cancelled();
    if cancelled() {
        return Err(BackendError::Cancelled(what.to_owned()));
    }
    let made = call(&mut PlainCx::with_budget(WORK_BUDGET).cx_stopping(doc, &stop));
    if cancelled() { Err(BackendError::Cancelled(what.to_owned())) } else { made }
}

/// scx's error `e` at `what`, for a reason that is neither the input nor a cancel.
fn failed(what: &str, e: impl std::fmt::Display) -> BackendError {
    BackendError::Failed(format!("scx {what}: {e}"))
}
