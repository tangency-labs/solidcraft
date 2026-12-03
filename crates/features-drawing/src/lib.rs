//! SolidCraft drawing paper maths: section reach, paper gaps, stroke runs and the centre mark.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod drawing_centre_mark;
pub mod ops;
pub mod paper_gaps;
pub mod section_reach;
pub mod stroke_runs;
mod vec;
