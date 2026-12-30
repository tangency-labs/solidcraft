//! The router's blend sections ([`solidcraft_kernel_api::sections::Sections`]), as
//! `solidcraft_kernel::sections`: the frames of a cross-section given by its points, and which
//! open sections of a blend to turn round.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::sections::Sections;

pub use solidcraft_kernel_api::sections::{BlendFrame, FramesRefused, TurnRefusal};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The frames of a cross-section given by its points in order (the polyline through them), at
/// `stations` stations of even arc length on the part `between` two shares of its length (0 to 1
/// for all of it), leaving along `leave` with no bend.
///
/// # Errors
/// The kernel's refusal, in its words.
pub fn point_frames(points: &[[f64; 3]], leave: [f64; 3], stations: usize, between: [f64; 2]) -> Result<Vec<BlendFrame>, FramesRefused> {
    match which(OpKind::Sections) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.point_frames(points, leave, stations, between),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(FramesRefused(NO_KERNEL.into())),
    }
}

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
