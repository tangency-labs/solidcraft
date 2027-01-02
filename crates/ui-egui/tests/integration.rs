//! The integration tests of this crate that share one binary: each file in tests/ is a module
//! here, so they link once instead of once a file. A new file in tests/ goes here (or, when
//! something names its binary, gets a `[[test]]` of its own in Cargo.toml):
//! `every_test_file_is_built` fails until it does.

/// Fixtures the sketch tests share (tests/support/).
mod support;

/// Renders a harness frame to an image (tests/support/raster.rs, which takes `Harness` from here).
#[path = "support/raster.rs"]
mod raster;

use solidcraft_ui_egui::scenario::Harness;

// Links engine-app into this binary whatever its modules name, so that its `test-support` feature
// installs every command family when the binary loads, before any module's first command lookup.
use solidcraft_engine_app as _;

#[path = "assistant_render.rs"]
mod assistant_render;
#[path = "browser_search.rs"]
mod browser_search;
#[path = "coincident_circles.rs"]
mod coincident_circles;
#[path = "coincident_lines.rs"]
mod coincident_lines;
#[path = "constraint_preselection.rs"]
mod constraint_preselection;
#[path = "dialog_chip_hover.rs"]
mod dialog_chip_hover;
#[path = "disclosure_render.rs"]
mod disclosure_render;
#[path = "joint_move_render.rs"]
mod joint_move_render;
#[path = "orbit_empty_space_pivot.rs"]
mod orbit_empty_space_pivot;
#[path = "parameter_enter.rs"]
mod parameter_enter;
#[path = "parameter_order.rs"]
mod parameter_order;
#[path = "plane_resize.rs"]
mod plane_resize;
#[path = "plugin_dialog_layout_render.rs"]
mod plugin_dialog_layout_render;
#[path = "plugin_resource_preferences.rs"]
mod plugin_resource_preferences;
#[path = "point_alignment.rs"]
mod point_alignment;
#[path = "point_constraint_preselection.rs"]
mod point_constraint_preselection;
#[path = "popup_owner_capture.rs"]
mod popup_owner_capture;
#[path = "popup_regressions.rs"]
mod popup_regressions;
#[path = "projection_preselection.rs"]
mod projection_preselection;
#[path = "snap_cycling.rs"]
mod snap_cycling;
#[path = "stand_up_offer.rs"]
mod stand_up_offer;
#[path = "ui_layout.rs"]
mod ui_layout;
#[path = "undo_history_menu_render.rs"]
mod undo_history_menu_render;
#[path = "window_widths.rs"]
mod window_widths;
#[path = "woken_centre.rs"]
mod woken_centre;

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
