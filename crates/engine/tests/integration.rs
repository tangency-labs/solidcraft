//! The integration tests of this crate that share one binary: each file in tests/ is a module
//! here, so they link once instead of once a file. A new file in tests/ goes here (or, when
//! something names its binary, gets a `[[test]]` of its own in Cargo.toml):
//! `every_test_file_is_built` fails until it does.

#[path = "chamfer_no_size_builds.rs"]
mod chamfer_no_size_builds;
#[path = "draft_regressions.rs"]
mod draft_regressions;
#[path = "mesh_export_regressions.rs"]
mod mesh_export_regressions;
#[path = "pleat_regressions.rs"]
mod pleat_regressions;
#[path = "save_as_cache.rs"]
mod save_as_cache;
#[path = "scan_mesh.rs"]
mod scan_mesh;
#[path = "sheet_3d_first.rs"]
mod sheet_3d_first;
#[path = "sheetmetal_documented_examples.rs"]
mod sheetmetal_documented_examples;
#[path = "shell_opening_regressions.rs"]
mod shell_opening_regressions;
#[path = "shell_regressions.rs"]
mod shell_regressions;
#[path = "sketch3d_profiles.rs"]
mod sketch3d_profiles;
#[path = "sketch_analysis.rs"]
mod sketch_analysis;
#[path = "sketch_drag_target.rs"]
mod sketch_drag_target;
#[path = "step_merge_regressions.rs"]
mod step_merge_regressions;

// Sessions with every command family installed: `crate::session()` and the like.
include!("support/session.rs");

/// Runs `0..count` across a bounded worker pool and returns results in index order.
pub(crate) fn run_parallel<T: Send>(count: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    if count == 0 {
        return Vec::new();
    }
    let workers = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8).min(count);
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let i = next.fetch_add(1, Ordering::Relaxed);
                            if i >= count {
                                break;
                            }
                            *slots[i].lock().unwrap() = Some(f(i));
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
    slots.into_iter().map(|s| s.into_inner().unwrap().unwrap()).collect()
}

// The engine's tests moved out of src/ (tests/unit/mod.rs). The library's public items and
// these modules are in scope at the root, so `crate::Session` and `crate::cmd::...` still resolve.
mod unit;
#[allow(unused_imports)]
use solidcraft_engine::*;

/// The helpers the engine's tests share (src/test_helpers.rs), at the paths the tests in src/ use
/// them by (`crate::tests::...`).
#[path = "."]
mod tests {
    #[path = "../src/test_helpers.rs"]
    mod helpers;
    #[allow(unused_imports)]
    pub(crate) use helpers::*;
    pub(crate) mod mesh_convert {
        #[allow(unused_imports)]
        pub(crate) use super::helpers::{imported_box, subdivided_box};
    }
}
#[allow(unused_imports)]
use unit::{
    boolean_regression_tests, cmd, construct_tests, delete_face_tests, derived_units_tests, display_mesh_tests, drawing_dimension_tests,
    exact_tool_tests, face_name_tests, generator, hole_face_tests, hole_matrix_tests, hole_reference_tests, large_assembly_tests, loft_sheet_tests,
    measure_surface_tests, midsurface_samples_tests, naming_history_tests, old_area_picks_tests, openscad_tests, panels, pattern_suppress_tests,
    profile_curves_tests, profile_fallback_tests, profile_refs_tests, schema, sketch_edit_removed_tests, split_face_tests, view_bounds_tests,
};

/// Cargo builds only the test targets Cargo.toml lists (`autotests = false`), so a file in tests/
/// that neither this binary nor a `[[test]]` of its own takes would never run.
#[test]
fn every_test_file_is_built() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let here = include_str!("integration.rs");
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).expect("Cargo.toml");
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(dir.join("tests")).expect("tests/") {
        let name = entry.expect("tests/ entry").file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".rs") else { continue };
        if stem == "integration" {
            continue;
        }
        let module = format!("#[path = \"{name}\"]\nmod {stem};");
        let target = format!("path = \"tests/{name}\"");
        if !here.contains(&module) && !manifest.contains(&target) {
            missing.push(name);
        }
    }
    assert!(missing.is_empty(), "add these to tests/integration.rs (or a [[test]] in Cargo.toml): {missing:?}");
}
