//! The router's failure codes ([`solidcraft_kernel_api::runtime::Runtime`]), as
//! `solidcraft_kernel::failure`: the stable code of the last kernel call that failed on this
//! thread, kept with the error it became (RFC 0016). The build without solidcore makes no kernel
//! call, so no call has failed there.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::runtime::Runtime;

pub use solidcraft_kernel_api::ErrorCode;
/// solidcore's own failure code as an [`ErrorCode`], for tools that read solidcore's call log.
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::failure::error_code;

use crate::{KernelError, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// Forgets the last failed call on this thread: before the work whose failure [`code_in`] is
/// asked about.
pub fn clear() {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.clear_failures(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => {}
    }
}

/// The code of the last kernel call that failed on this thread since [`clear`]: for work that
/// failed in the kernel, the call it failed with.
#[must_use]
pub fn last() -> Option<ErrorCode> {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.last_failure(),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The code of the last kernel call that failed on this thread, when `error` (an error's text,
/// as the application words it) carries that call's error.
#[must_use]
pub fn code_in(error: &str) -> Option<ErrorCode> {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.failure_code_in(error),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The code associated with this error, including an adapter's translated refusal.
#[must_use]
pub fn code_for(error: &KernelError) -> Option<ErrorCode> {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.failure_code_for(error),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// A fillet or chamfer whose corner's edges the kernel could not compute, told by its code's kind.
#[must_use]
pub fn corner_edges_not_computed(code: &ErrorCode) -> bool {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.corner_edges_not_computed(code),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => false,
    }
}

/// A fillet of rims that touch a wall's foot, and of that foot, refused at the foot after the rims
/// were built, told by its code's call.
#[must_use]
pub fn foot_refused_after_rims(code: &ErrorCode) -> bool {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.foot_refused_after_rims(code),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => false,
    }
}

/// `error` kept with `code` ([`code_for`] gives it for `error`), a code read before the error was
/// reworded and before other kernel calls failed after it: the code of the failure `error` tells
/// of, in the application's words. With no code, no error keeps one by association (its text may
/// still carry the last failed call's, [`code_in`]). The build without a kernel keeps no codes.
#[must_use]
pub fn with_code(error: KernelError, code: Option<ErrorCode>) -> KernelError {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::failure::with_code(error, code),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => error,
    }
}

/// `error` with `words` said after its own ([`KernelError::failed_and`]; a refusal of the input or
/// the size, and a fold, say them after their own words). It keeps its kind and, in a build with a
/// kernel, its code ([`code_for`]).
#[must_use]
pub fn and_said(error: KernelError, words: &str) -> KernelError {
    match which(OpKind::Runtime) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => solidcraft_kernel_solidcore::failure::and_said(error, words),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => match error {
            KernelError::Invalid(m) => KernelError::Invalid(m + words),
            KernelError::TooLarge(m) => KernelError::TooLarge(m + words),
            KernelError::WallFolds { op, largest, at } => KernelError::WallFolds { op: op + words, largest, at },
            e => e.failed_and(words),
        },
    }
}
