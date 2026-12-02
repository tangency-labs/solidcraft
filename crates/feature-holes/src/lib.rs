//! SolidCraft holes: entry rise, spacing, bore copies, board drilling and hole stacks.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod board_drill;
pub mod bore_copies;
pub mod entry_rise;
pub mod hole_spacing;
pub mod hole_stacks;
pub mod ops;
pub mod hole_stacks_data;
pub mod hole_stacks_api;
pub mod hole_stacks_backend;
pub mod hole_stacks_route;
pub mod entry_rise_body;
