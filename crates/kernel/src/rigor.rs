//! The router's rigor of a thread's kernel work ([`Rigor`]), as `solidcraft_kernel::rigor`: the
//! application's policy ([`follow_designs`], [`for_design`]), the rigor installed around a
//! design's work ([`with_rigor`], told to each kernel the router reaches), a fast run's retry
//! ([`CertifiedRetry`]), and a body's blend faces marked unchecked when its work ran fast
//! ([`with_fast_blend_faces`]). The thread's state is kernel-api's, so every build has it.

pub use solidcraft_kernel_api::rigor::{
    CertifiedRetry, certified_retry_follows, follow_designs, following_designs, for_design, rigor, worded_by_rigor,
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

/// While it lives, this thread's kernel work is for one feature, asked for as often as its evaluation
/// does: a try at a variable round that failed and cannot come out the next time is not made again.
#[must_use = "the scope ends when the value is dropped"]
pub struct OneFeature {
    #[cfg(feature = "solidcore")]
    _tries: solidcraft_kernel_solidcore::rigor::StraightTries,
}

impl OneFeature {
    /// The feature this thread works on from now on.
    pub fn begins() -> Self {
        Self {
            #[cfg(feature = "solidcore")]
            _tries: solidcraft_kernel_solidcore::rigor::StraightTries::of_one_feature(),
        }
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
