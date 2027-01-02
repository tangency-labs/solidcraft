//! The router's blend sections ([`solidcraft_kernel_api::sections::Sections`]), as
//! `solidcraft_kernel::sections`: which open sections of a blend to turn round.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::sections::Sections;

pub use solidcraft_kernel_api::sections::TurnRefusal;

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// For each open section, given its first and last point in the blend's order, whether to turn
/// it round so that it runs the way the one before it does.
///
/// # Errors
/// [`TurnRefusal::Closed`] for a closed section; the kernel's other refusals.
pub fn open_section_turns(ends: &[[[f64; 3]; 2]]) -> Result<Vec<bool>, TurnRefusal> {
    match which(OpKind::Sections) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.open_section_turns(ends),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(TurnRefusal::Refused(NO_KERNEL.into())),
    }
}
