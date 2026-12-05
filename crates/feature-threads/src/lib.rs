//! SolidCraft threads: conical thread and screw-point cutter geometry and round-face queries.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod cutters;
pub mod point_thread;
pub mod thread_face;

pub use cutters::grooves;
pub use point_thread::{ConicalThread, Shank, ShankEnd, ThreadHand};
pub use thread_face::{AxialFace, PointGeometryError, Profile, ThreadFace, has_thread_point, reverses_axis, thread_face_at, thread_point};

/// Why planning or building conical or screw-point thread geometry fails.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum ThreadError {
    /// The cone's slope is too steep for the limiting flank (permitted half-angle in degrees).
    #[error("the cone is too steep for this thread's flanks: its half-angle must be below {0:.2}°")]
    ConeTooSteep(f64),
    /// Invalid thread geometry or unsupported input.
    #[error("{0}")]
    Invalid(String),
    /// A kernel operation failed.
    #[error(transparent)]
    Kernel(#[from] solidcraft_kernel::KernelError),
}
