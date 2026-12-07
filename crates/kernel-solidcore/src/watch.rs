//! Progress and cooperative cancellation for long kernel work: kernel-api's watch, which the
//! application installs in every build, and the error solidcore's work returns when it stops.

pub use solidcraft_kernel_api::watch::*;

/// The error long work returns when its watch cancelled it.
pub(crate) fn cancelled_error(what: &str) -> crate::KernelError {
    crate::KernelError::Failed(format!("{what} cancelled"))
}
