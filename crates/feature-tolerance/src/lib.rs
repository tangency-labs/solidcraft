//! Tolerance analysis: what the tolerances of single dimensions add up to.
//!
//! [`stack`] is the calculation behind `inspect.tolerance_stack`. The engine reads the request,
//! resolves parameters and drawing dimensions and writes the reply; this crate checks the numbers
//! and calculates. It knows no document, no command and no JSON. The statistics are plain maths
//! and live in [`cad_geom::scatter`] and [`cad_geom::process_spread`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod stack;
