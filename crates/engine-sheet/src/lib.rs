//! The sheet metal commands' tests. The commands are still the engine's (`cmd::sheet`); only their
//! tests are here so far, so that an edit to one compiles these files and not the engine with all
//! of its own tests. This crate's root stands in for `cmd::sheet`: `super` and `crate` in the test
//! files find through it what they found there.

// Named so that the linker keeps it: engine-app's `test-support` installs every command family
// when a test binary loads, and a binary that never names the crate drops that.
#[cfg(test)]
use solidcraft_engine_app as _;

#[cfg(test)]
use cad_values::Vec3;
#[cfg(test)]
use solidcraft_engine::cmd::family_support::sheet::{
    DxfOptions, body_paths, flat_loop_shapes, loop_circle, loop_shape, summary_outline_shape, surface_dxf,
};
#[cfg(test)]
use solidcraft_engine::{EngineError, ForeignCopy, Session, doc};

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sheet_convert_tests.rs"]
mod convert_tests;

#[cfg(test)]
#[path = "sheet_dxf_tests.rs"]
mod dxf_tests;
