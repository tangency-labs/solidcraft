//! A morph's checks the router answers before a morph is built, as `solidcraft_kernel::morph`:
//! whether a direction is one a morph projects along ([`direction_valid`]), in every build.
//!
//! The router asks the kernel that runs the call ([`crate::which`]). solidcore's check is the one
//! implementation: the solidcore build asks it through its adapter. The stub build has no kernel to
//! ask, so it refuses ("this build has no geometry kernel") rather than guess an answer. A morph
//! another kernel holds still checks the direction it is given as it builds (`HeldKernel::morph`).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;

#[cfg(not(feature = "solidcore"))]
use crate::KernelError;
#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Result, Which, which};

/// Whether `dir` is a direction a morph projects along (finite and not zero, at any scale), as the
/// kernel that runs the call says.
///
/// # Errors
/// [`crate::KernelError::Failed`]: no kernel answers it; always in the stub build.
pub fn direction_valid(dir: [f64; 3]) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(solidcraft_kernel_solidcore::services::morph::is_valid_direction(dir)),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(KernelError::Failed(format!("checking a morph direction: {NO_KERNEL}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// solidcore's check answers: any finite direction that is not zero, however short or long;
    /// zero and non-finite ones are not.
    #[cfg(feature = "solidcore")]
    #[test]
    fn the_shipped_kernel_answers_a_morph_direction() {
        assert_eq!(direction_valid([0.0, 0.0, 1.0]), Ok(true));
        assert_eq!(direction_valid([0.0, 0.0, 1e-13]), Ok(true), "a short direction is still one");
        assert_eq!(direction_valid([1e200, 0.0, 0.0]), Ok(true), "a long direction is still one");
        assert_eq!(direction_valid([0.0, 0.0, 0.0]), Ok(false));
        assert_eq!(direction_valid([f64::NAN, 0.0, 1.0]), Ok(false));
        assert_eq!(direction_valid([0.0, f64::INFINITY, 0.0]), Ok(false));
    }

    /// The stub build has no kernel to ask, so it refuses rather than answer.
    #[cfg(not(feature = "solidcore"))]
    #[test]
    fn the_stub_refuses_a_morph_direction() {
        let refused = direction_valid([0.0, 0.0, 1.0]).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused.contains("morph direction") && refused.contains(NO_KERNEL), "{refused}");
    }
}
