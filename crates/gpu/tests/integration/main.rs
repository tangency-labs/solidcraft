//! Consolidated integration test binary for `solidcraft-gpu` (#25666).

mod analysis_hooks;
mod capture;
mod depth;
#[cfg(not(target_arch = "wasm32"))]
mod ground_ao_measurement;
mod thin_lines;
