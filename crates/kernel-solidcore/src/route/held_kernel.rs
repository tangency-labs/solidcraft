//! The adapter's side of a kernel the composition root registers (`crates/kernel`'s
//! `held_kernel`): its bodies are held in its own form ([`solidcraft_kernel_api::HeldBody`]) and
//! read through the kernel interface alone, so a kernel built outside this tree makes bodies with
//! no type the router names (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router chooses and registers the kernel; the choice and the fallback counts live in the
//! kernel interface ([`solidcraft_kernel_api::asked`]), because solidcore's operations ask the
//! kernel from inside (a body another kernel holds, met mid-operation) and this crate cannot depend
//! on the router. Each operation routed this way asks the kernel first; one the kernel does not
//! take (`None`), or answers with an error or a panic (logged), runs on solidcore as it would with
//! no kernel registered. Builds we ship register none.

#[cfg(feature = "backend-loopback")]
pub(crate) use solidcraft_kernel_api::asked::bypassed;
#[cfg(test)]
pub(crate) use solidcraft_kernel_api::asked::{fallbacks, with};
use solidcraft_kernel_api::{BackendError, HeldKernel};

/// The active kernel's name ([`solidcraft_kernel_api::asked::active`]).
pub(crate) fn active_backend() -> Option<solidcraft_kernel_api::BackendId> {
    solidcraft_kernel_api::asked::active().map(|k| k.backend())
}

/// The active kernel's answer to `ask`, `what` naming the operation, asked only where the
/// operation is the kernel's to make (its own bodies, or none). `None` when no kernel is active;
/// when it does not take the operation, or fails or panics (logged), solidcore runs it and the
/// fallback is counted ([`fell_back`]).
pub(crate) fn run<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>) -> Option<T> {
    let kernel = solidcraft_kernel_api::asked::active()?;
    match crate::guard(what, || ask(&*kernel).transpose().map_err(crate::KernelError::from)) {
        Ok(Some(made)) => Some(made),
        Ok(None) => {
            fell_back(&format!("{what}: {} does not take it", kernel.backend()));
            None
        }
        Err(e) => {
            log::warn!("{what}: the kernel {} failed ({e}); solidcore runs it", kernel.backend());
            fell_back(&format!("{what}: {} failed", kernel.backend()));
            None
        }
    }
}

/// Counts one fallback to solidcore, by what it was: an operation the active kernel did not
/// take, or solidcore's own operation reading the record of a body another kernel holds
/// ([`crate::Body`]'s op internals). The first of each kind is logged; the router's
/// `held_kernel::fallbacks` reports all.
pub(crate) fn fell_back(what: &str) {
    if solidcraft_kernel_api::asked::fell_back(what) {
        log::info!("fell back to solidcore: {what}");
    }
}
