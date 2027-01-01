//! Progress and cooperative cancellation for long kernel work: kernel-api's watch, which the
//! application installs in every build, and the error solidcore's work returns when it stops.

pub use solidcraft_kernel_api::watch::*;

pub(crate) fn stopped() -> bool {
    cancelled() || solidcraft_smlib::stop::token().is_some_and(|token| token.is_cancelled())
}

/// Run `f`, which calls solidcore-ops directly rather than through SMLib, under the stop token
/// of the work on this thread (`solidcraft_smlib::stop`): a stopped job then stops its ops calls
/// at the kernel's next check, as SMLib's own calls do (#10577). With no token, `f` just runs.
pub(crate) fn under_stop<R>(f: impl FnOnce() -> R) -> R {
    match solidcraft_smlib::stop::token() {
        Some(token) => solidcore_ops::cancel::within(&token, f),
        None => f(),
    }
}

/// The error long work returns when its watch cancelled it.
pub fn cancelled_error(what: &str) -> crate::KernelError {
    crate::KernelError::Failed(format!("{what} cancelled"))
}
