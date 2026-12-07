//! SolidCraft welds: weld symbol marks and their drawing, and the display bodies of spot, seam and projection welds.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod edge_place;
pub mod run;
pub mod symbol_drawing;
pub mod symbol_mark;
pub mod symbol_place;
pub mod up_to;
pub mod weld_projection;
pub mod weld_seam;
pub mod weld_spot;
pub mod weld_symbol;
