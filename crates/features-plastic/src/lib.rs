//! SolidCraft plastic parts: emboss, lip and dome.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod dome;
pub mod dome_guard;
pub mod emboss;
pub mod emboss_direction;
pub mod lay_frame;
pub mod lip;
pub mod ops;

#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod lip_tests;
