//! SolidCraft holes: entry rise, spacing, bore copies, board drilling and hole stacks.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod board_drill;
pub mod bore_copies;
pub mod entry_rise;
pub mod entry_rise_body;
pub mod hole_ligament;
pub mod hole_ligament_body;
pub mod hole_spacing;
pub mod hole_stacks;
pub mod hole_stacks_api;
pub mod hole_stacks_data;
pub mod hole_stacks_route;
pub mod ops;

/// Why a hole helper refuses its input: the helper and the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation}: {reason}")]
pub struct Refused {
    /// The helper that refuses.
    pub operation: &'static str,
    /// Why.
    pub reason: &'static str,
}

/// A hole helper's answer.
pub type Result<T> = std::result::Result<T, Refused>;
