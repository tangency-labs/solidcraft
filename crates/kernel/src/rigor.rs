//! The router's rigor of a thread's kernel work ([`Rigor`]), as `solidcraft_kernel::rigor`: the
//! application's policy ([`follow_designs`], [`for_design`]), the rigor installed around a
//! design's work ([`with_rigor`], told to each kernel the router reaches), a fast run's retry
//! ([`CertifiedRetry`]), and a body's blend faces marked unchecked when its work ran fast
//! ([`with_fast_blend_faces`]). The thread's state is kernel-api's, so every build has it.

pub use solidcraft_kernel_api::rigor::{
    CertifiedRetry, certified_for_fast, certified_retry_follows, follow_designs, following_designs, for_design, rigor, worded_by_rigor,
};
pub use solidcraft_kernel_api::{Certainty, Rigor};

use solidcraft_kernel_api::OpKind;

use crate::{Which, which};

/// Runs `f` with this thread's kernel work at `rigor`, restoring the thread's own afterwards, also
/// when `f` panics; each kernel the router reaches is told the rigor
/// ([`solidcraft_kernel_api::runtime::Runtime::set_thread_rigor`]).
pub fn with_rigor<R>(rigor: Rigor, f: impl FnOnce() -> R) -> R {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::with_rigor(rigor, f),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => solidcraft_kernel_api::rigor::with_rigor_told(rigor, |_| {}, f),
    }
}

/// Runs `f` with this thread's kernel work a second try of work whose result the body check refused,
/// where `on`: the kernel then answers with no result it knows to be less exact than the refused
/// one ([`solidcraft_kernel_api::runtime::Runtime::set_thread_second_try`]). The thread's own
/// setting is back afterwards, also when `f` panics.
pub fn second_try<R>(on: bool, f: impl FnOnce() -> R) -> R {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::second_try(on, f),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = on;
            f()
        }
    }
}

/// Runs `f` with the profile curves this thread sweeps cut near an end they turn too tightly at or
/// beside, where `on`, and swept whole where not. For work whose bodies the check refused with
/// [`end_bends_left_whole`] moved: the pieces are the same curve and pass the check whichever way
/// they lie (#15301). The thread's own setting is back afterwards, also when `f` panics.
pub fn cutting_end_bends<R>(on: bool, f: impl FnOnce() -> R) -> R {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::cutting_end_bends(on, f),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {
            let _ = on;
            f()
        }
    }
}

/// How many profile curves this thread has swept whole so far that [`cutting_end_bends`] cuts: a
/// count that only grows. The stub build sweeps none.
#[must_use]
pub fn end_bends_left_whole() -> u64 {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::end_bends_left_whole(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => 0,
    }
}

/// `body` with its blend faces unchecked when this thread is [`Rigor::Fast`] and the body does not
/// already name any; a certified thread, a mesh, and a body that already names unchecked faces are
/// unchanged. The stub build builds no faces, so its bodies are unchanged.
#[must_use]
pub fn with_fast_blend_faces(body: crate::Body) -> crate::Body {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::with_fast_blend_faces(body),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => body,
    }
}
