//! Tolerance analysis: what the tolerances of single dimensions add up to.
//!
//! [`stack`] is the calculation behind `inspect.tolerance_stack`. The engine reads the request,
//! resolves parameters and drawing dimensions and writes the reply. [`study`] is behind
//! `tolerance.study.evaluate`: named dimensions, the closing dimensions they add up to and the
//! requirements those must meet.
//!
//! This crate checks the numbers and calculates. It knows no document, no command and no JSON. The
//! plain maths lives in [`cad_geom::scatter`], [`cad_geom::process_spread`] and
//! [`cad_geom::linear_range`].
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod stack;
pub mod study;
