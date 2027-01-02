//! The router's rigor of a thread's kernel work ([`Rigor`]), as `solidcraft_kernel::rigor`: the
//! application's policy ([`follow_designs`], [`for_design`]), the rigor installed around a
//! design's work ([`with_rigor`], told to each kernel the router reaches), a fast run's retry
//! ([`CertifiedRetry`]), and a body's blend faces marked unchecked when its work ran fast
//! ([`with_fast_blend_faces`]). The thread's state is kernel-api's, so every build has it.

pub use solidcraft_kernel_api::rigor::{
    CertifiedRetry, SizesLeft, certified_for_fast, certified_retry_follows, follow_designs, following_designs, for_design, rigor, worded_by_rigor,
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

/// Sets whether this thread's extrusions and revolves from now on leave a profile's curve that
/// turns back on itself as it is, giving the setting before, for the caller to put back. Such a
/// curve is otherwise cut round the turn, for a body that passes the check by itself.
pub fn leave_sharp_turns(on: bool) -> bool {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::leave_sharp_turns(on),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => on,
    }
}

/// While it lives, this thread's sweeps leave such curves as they are, or not
/// ([`leave_sharp_turns`]).
pub struct LeavingTurns(bool);

impl LeavingTurns {
    /// Leaves them as they are where `on`.
    #[must_use]
    pub fn new(on: bool) -> Self {
        Self(leave_sharp_turns(on))
    }
}

impl Drop for LeavingTurns {
    fn drop(&mut self) {
        leave_sharp_turns(self.0);
    }
}

/// How many curves this thread has left as they are for [`leave_sharp_turns`], a count that only
/// grows: 0 in the stub build, which sweeps nothing.
#[must_use]
pub fn sharp_turns_left() -> u64 {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::rigor::sharp_turns_left(),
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
