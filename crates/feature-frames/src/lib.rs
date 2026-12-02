//! SolidCraft frames: members, gussets, trims and tube copes.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod convert;
pub mod gusset;
pub mod ops;
pub mod prism_member;
pub mod sweep_member;
pub mod tube_cope;

#[cfg(test)]
mod prism_tests;
pub mod frame_data;
pub mod tube_cope_data;
pub mod frames_api;
pub mod tube_cope_api;
pub mod frames_backend;
pub mod tube_cope_backend;
pub mod frames_route;
pub mod tube_cope_route;
