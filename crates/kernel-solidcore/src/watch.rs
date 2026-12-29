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

/// Whether someone asked the work on this thread to stop, by its watch or its stop token. Unlike
/// [`stopped`], no poll of a token that counts them ([`solidcraft_smlib::stop::within_polls`]): a
/// limit on kernel work stops the same operation whether or not a mesh is made on the way.
pub(crate) fn told_to_stop() -> bool {
    cancelled() || solidcraft_smlib::stop::token().is_some_and(|token| token.is_explicitly_cancelled())
}

/// Run `f`, whose meshes stop as soon as this thread's work is told to ([`told_to_stop`]): a face
/// with thousands of holes is planned for minutes where a loose corner tangles its boundary
/// (#43413). A mesh stopped is an error, never a part of one. The mesher asks on its own threads, so the
/// watch and the token of this one are handed to it. With what `f` returns, whether they stopped it.
pub(crate) fn stoppable_mesh<R>(f: impl FnOnce() -> R) -> (R, bool) {
    let (watch, token) = (current(), solidcraft_smlib::stop::token());
    if watch.is_none() && token.is_none() {
        return (f(), false);
    }
    let ask = move || watch.as_ref().is_some_and(|w| w.cancelled()) || token.as_ref().is_some_and(|t| t.is_explicitly_cancelled());
    solidcore_tess::stoppable(ask, f)
}

/// The error long work returns when its watch cancelled it.
pub fn cancelled_error(what: &str) -> crate::KernelError {
    crate::KernelError::Failed(format!("{what} cancelled"))
}
