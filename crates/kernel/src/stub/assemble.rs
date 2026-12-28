//! The stub build's bodies built face by face, as `solidcraft_kernel::assemble` in the solidcore
//! build: the assembly and its plain edits are kernel-api's, and making its body is refused.

/// The assembly and its plain edits: kernel-api's, which every build has.
pub use solidcraft_kernel_api::assembly::{AEdge, AFace, AUse, Assembly, AssemblyError, Finished};
use solidcraft_kernel_api::record::brep::history::FaceProv;

use super::NO_KERNEL;
use crate::{Body, KernelError, Result};

/// The body `assembly` builds, with the history over `from`.
///
/// # Errors
/// Always, in the stub build.
pub fn body_with_history(_assembly: &Assembly, _from: &Body, _faces: Vec<FaceProv>) -> Result<Body> {
    Err(KernelError::Failed(format!("a body built face by face: {NO_KERNEL}")))
}

/// The body `assembly` builds, with no history.
///
/// # Errors
/// Always, in the stub build.
pub fn body(_assembly: &Assembly) -> Result<Body> {
    Err(KernelError::Failed(format!("a body built face by face: {NO_KERNEL}")))
}

/// The band raised by the kernel holding `body`, as `solidcraft_kernel::assemble::held_raise_band`
/// in the solidcore build: never, in the stub build (the lip is then refused where its body is
/// built).
pub fn held_raise_band(_body: &Body, _at: solidcraft_kernel_api::record::Vec3, _width: f64, _height: f64, _outside: bool) -> Option<Result<Body>> {
    None
}
