//! The integration tests of this crate that share one binary: each file in tests/ is a module
//! here, so they link once instead of once a file. A new file in tests/ goes here (or, when
//! something names its binary, gets a `[[test]]` of its own in Cargo.toml):
//! `every_test_file_is_built` fails until it does.

#[path = "bracket_example.rs"]
mod bracket_example;
#[path = "bundle_launcher.rs"]
mod bundle_launcher;
#[path = "check_drawing.rs"]
mod check_drawing;
#[path = "cli_ergonomics.rs"]
mod cli_ergonomics;
#[path = "support/cli.rs"]
mod cli_support;
#[path = "commands_output.rs"]
mod commands_output;
#[path = "compare_designs.rs"]
mod compare_designs;
#[path = "design_corpus.rs"]
mod design_corpus;
#[path = "designs_in_git.rs"]
mod designs_in_git;
#[path = "export_snapshot.rs"]
mod export_snapshot;
#[path = "fuzz_range.rs"]
mod fuzz_range;
#[path = "help_output.rs"]
mod help_output;
#[path = "json_out.rs"]
mod json_out;
#[path = "kernel_switch.rs"]
mod kernel_switch;
#[path = "kill_mid_save.rs"]
mod kill_mid_save;
#[path = "main_stack.rs"]
mod main_stack;
#[path = "mcp_compact.rs"]
mod mcp_compact;
#[path = "mcp_connect.rs"]
mod mcp_connect;
#[path = "mcp_http.rs"]
mod mcp_http;
#[path = "mcp_param_check.rs"]
mod mcp_param_check;
#[path = "mcp_render_host.rs"]
mod mcp_render_host;
#[path = "model_cache.rs"]
mod model_cache;
#[path = "oracle_cases.rs"]
mod oracle_cases;
#[path = "plugin_tools.rs"]
mod plugin_tools;
#[path = "rebuild_topology.rs"]
mod rebuild_topology;
#[path = "run_results.rs"]
mod run_results;
#[path = "run_strict.rs"]
mod run_strict;
#[path = "script_roundtrip.rs"]
mod script_roundtrip;
#[path = "snapshot_appearance.rs"]
mod snapshot_appearance;
#[path = "snapshot_camera.rs"]
mod snapshot_camera;
#[path = "straight_edges_after_cuts.rs"]
mod straight_edges_after_cuts;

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
