//! The record's read-only evaluation (kernel-api's [`eval`](solidcraft_kernel_api::eval)
//! traits): the compiled-in kernel's, or in the stub build
//! [`Unavailable`](solidcraft_kernel_api::eval::Unavailable), which refuses every request as
//! `EvalRefused::Unavailable`.
use solidcraft_kernel_api::eval::RecordEval;

/// What evaluates record curves and surfaces in this build.
#[cfg(feature = "solidcore")]
#[must_use]
pub fn record_eval() -> impl RecordEval {
    solidcraft_kernel_solidcore::services::brep::eval::RecordGeometry
}

/// What evaluates record curves and surfaces in this build: nothing, in the stub build.
#[cfg(not(feature = "solidcore"))]
#[must_use]
pub fn record_eval() -> impl RecordEval {
    solidcraft_kernel_api::eval::Unavailable
}
