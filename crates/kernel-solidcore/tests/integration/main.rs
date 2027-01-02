//! Consolidated integration test binary for `solidcraft-kernel-solidcore`.
//!
//! Combines 15 standalone integration test targets into a single binary to avoid linking
//! duplicate test executables on every `solidcraft-kernel-solidcore` rebuild (#25666).
//! `boolean_props` and `step_export_bytes` remain separate binaries because `.config/nextest.toml`
//! and CI workflows filter them by `binary(...)`; `kept_import_reads_in_place` remains separate
//! because it installs `#[global_allocator] static ALLOC: dhat::Alloc`, which serializes heap
//! allocations behind a global mutex and would penalize all other integration tests;
//! `measure_moved_part` and `first_sweep` remain separate because they turn on the process-wide
//! profiler and count exact calls across the process.

mod ball_on_a_rolls_face;
mod blend_definition_record;
mod boolean_after_measuring;
mod chamfer_curved_holder;
mod face_edits;
mod fillet_refusal_size;
mod hidden_lines;
mod measure_after_step_round_trip;
mod mesh_closed_bench;
mod revolve_on_axis;
#[cfg(not(feature = "backend-loopback"))]
mod shared_geometry;
mod shell_barrel;
mod shell_off_centre_reducer;
mod step_import_key_copy;
mod vertex_chamfer;
