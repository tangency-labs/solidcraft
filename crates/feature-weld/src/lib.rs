//! SolidCraft welds: weld beads and weld symbol marks.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod ops;
pub mod symbol_mark;
pub mod weld_bead;
pub mod weld_symbol;
pub mod symbol_drawing;
#[cfg(test)]
mod symbol_drawing_tests;
