//! SolidCraft Pattern on Face: where copies stand on a face ([`face_pattern`]: grids, spaced rows,
//! spirals, even fills and geodesics, the margins and the attractors) and the recipe that runs it
//! on a real body through solidcore-ops ([`face_pattern_recipe`]). Moved out of solidcore with the
//! other feature maths (#25258); until stage B of that move it calls the kernel directly.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod face_pattern;
pub mod face_pattern_recipe;
