//! The integration tests of this crate that share one binary: each file in tests/ is a module
//! here, so they link once instead of once a file. A new file in tests/ goes here (or, when
//! something names its binary, gets a `[[test]]` of its own in Cargo.toml):
//! `every_test_file_is_built` fails until it does.

#[path = "chamfer_no_size_builds.rs"]
mod chamfer_no_size_builds;
#[path = "mesh_export_regressions.rs"]
mod mesh_export_regressions;
#[path = "pleat_regressions.rs"]
mod pleat_regressions;
#[path = "save_as_cache.rs"]
mod save_as_cache;
#[path = "script_api.rs"]
mod script_api;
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
