//! SolidCraft frames: members, gussets, trims and tube copes.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod convert;
pub mod gusset;
pub mod ops;
pub mod prism_member;
pub mod refusal;
pub mod sweep_member;
pub mod tube_cope;
pub mod vec;

#[cfg(test)]
mod prism_tests;
