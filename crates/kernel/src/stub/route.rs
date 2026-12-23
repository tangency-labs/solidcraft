//! A modelling operation of the stub build sent to the registered kernel the route asks first
//! for it (a kernel loaded from a library: the stub host, docs/design/kernel-layer.md §3). The
//! stub has no kernel of its own to fall back to: an operation no registered kernel makes is
//! refused, as the stub refuses every operation.

use std::sync::Arc;

use solidcraft_kernel_api::asked::{Outcome, active_for, counted, counted_with};
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel};

use super::body::refused;
use crate::{Body, KernelError, Result};

/// `ask` of the registered kernel for operation `what`, its answer as the router's: `None` when no
/// kernel is registered for it or the kernel does not take it (the caller refuses it then).
pub(crate) fn ask<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<std::result::Result<T, BackendError>>) -> Option<Result<T>> {
    let kernel = active_for(what)?;
    let name = kernel.backend().0;
    match ask(&*kernel) {
        Some(Ok(made)) => {
            counted(what, name, Outcome::Made);
            Some(Ok(made))
        }
        Some(Err(e)) => {
            counted_with(what, name, Outcome::Failed, Some(&format!("failed ({e})")));
            Some(Err(KernelError::from(e)))
        }
        None => {
            counted_with(what, name, Outcome::Declined, Some("does not take it"));
            None
        }
    }
}

/// [`ask`] making one body, held by the kernel that made it; refused when no kernel makes it.
pub(crate) fn one(what: &str, made: impl FnOnce(&dyn HeldKernel) -> Option<std::result::Result<Arc<dyn HeldBody>, BackendError>>) -> Result<Body> {
    ask(what, made).map_or_else(|| refused(what), |r| r.map(Body::held))
}

/// [`ask`] making bodies.
pub(crate) fn many(
    what: &str,
    made: impl FnOnce(&dyn HeldKernel) -> Option<std::result::Result<Vec<Arc<dyn HeldBody>>, BackendError>>,
) -> Result<Vec<Body>> {
    ask(what, made).map_or_else(|| refused(what), |r| r.map(|v| v.into_iter().map(Body::held).collect()))
}

/// The bodies as their kernel holds them: `None` when one is not a held body.
pub(crate) fn held<'a>(bodies: &[&'a Body]) -> Option<Vec<&'a dyn HeldBody>> {
    bodies.iter().map(|b| b.held_body()).collect()
}
