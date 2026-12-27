//! SolidCraft frames: members, gussets, trims and tube copes.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod gusset;
pub mod joint_plate;
pub mod ops;
pub mod plate_layout;
pub mod prism_member;
pub mod sweep_member;
pub mod touch;
pub mod tube_cope;

pub mod frame_data;
pub mod frames_api;
pub mod frames_route;
pub mod joint_plate_data;
#[cfg(test)]
mod prism_tests;
pub mod tube_cope_api;
pub mod tube_cope_data;
pub mod tube_cope_route;

/// Why a frame helper refuses its input: the helper and the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation}: {reason}")]
pub struct Refused {
    /// The helper that refuses.
    pub operation: &'static str,
    /// Why.
    pub reason: &'static str,
}

/// A frame helper's answer.
pub type Result<T> = std::result::Result<T, Refused>;
