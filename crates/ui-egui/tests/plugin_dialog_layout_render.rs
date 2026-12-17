//! A plugin dialog with section headings, a folding section, units that follow a choice and a help
//! link, rasterised from the actual egui meshes without a GPU (images in target/plugin-dialog-layout).
// The shared helper also has a fixed-size `paint` this test does not use.
#[allow(dead_code)]
use crate::raster;

use egui::{ColorImage, TextureId};
use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{self, Harness};
use std::collections::HashMap;

/// A cabinet entry's inputs, written as JSON text so the properties keep their declared order;
/// `layout` adds the dialog layout annotations.
fn schema(layout: bool, folded_defaults: &[&str]) -> String {
    let mut properties = vec![
        (
            "units",
            json!({"type":"string","title":"Units","default":"mm","oneOf":[{"const":"mm","title":"Millimetres"},{"const":"in","title":"Inches"}]}),
        ),
        ("width", json!({"type":"number","title":"Width","default":600,"exclusiveMinimum":0,"description":"Outside width (mm or in)"})),
        ("height", json!({"type":"number","title":"Height","default":720,"exclusiveMinimum":0,"description":"Outside height (mm or in)"})),
        (
            "joints",
            json!({"type":"string","title":"Joints","default":"dowels","oneOf":[{"const":"dowels","title":"Dowels"},{"const":"biscuits","title":"Biscuits"}]}),
        ),
        ("dowel_d", json!({"type":"number","title":"Dowel diameter","default":8,"exclusiveMinimum":0,"description":"(mm or in)"})),
        ("drawers", json!({"type":"integer","title":"Drawers","default":2,"minimum":0,"maximum":8})),
        ("drawer_height", json!({"type":"number","title":"Drawer height","default":140,"exclusiveMinimum":0,"description":"(mm or in)"})),
        ("labels", json!({"type":"boolean","title":"Part labels","default":true})),
    ];
    if layout {
        for (key, property) in &mut properties {
            let section = match *key {
                "units" => Some("Carcass"),
                "joints" => Some("Joinery"),
                "drawers" => Some("Drawers"),
                "labels" => Some(""),
                _ => None,
            };
            if let Some(section) = section {
                property["x-solidcraft-section"] = json!(section);
                if folded_defaults.contains(&section) {
                    property["x-solidcraft-section-open"] = json!(false);
                }
            }
            if property["type"] == "number" {
                property["x-solidcraft-unit-from"] = json!("units");
                property.as_object_mut().unwrap().remove("description");
            }
        }
        properties[1].1["x-solidcraft-help"] = json!("https://example.com/woodwork/width");
    }
    let properties: Vec<String> = properties.iter().map(|(key, property)| format!("{}:{property}", json!(key))).collect();
    let sections = if layout { r#","x-solidcraft-sections":"collapsible""# } else { "" };
    format!(r#"{{"type":"object","x-solidcraft-field-order":"declared"{sections},"properties":{{{}}}}}"#, properties.join(","))
}

fn open_cabinet(plugins: &std::path::Path, plugin: &str, values: Value, dark: bool) -> Harness {
    let mut h = Harness::new();
    // This session's plugins folder, not the process's: the process's is set once for the whole
    // test binary, and every later session would list this test's plugin, as the Plugins page of
    // `plugin_resource_preferences` then did, a row lower.
    h.use_plugins_dir(plugins.to_path_buf());
    h.app.home.open = false;
    h.call("ui.set", json!({"dark":dark}));
    // The session finds its plugins on a worker: the command is unavailable until it has, so this
    // waits as a scenario's `until` does.
    let start = json!({"command":"plugin.edit","params":{"plugin":plugin,"entry":"cabinet","params":values}});
    let mut opened = h.call("ui.start", start.clone());
    for _ in 0..600 {
        if opened["ok"] == true {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.frames(2);
        opened = h.call("ui.start", start.clone());
    }
    assert_eq!(opened["ok"], true, "{opened}");
    h.frames(4);
    h
}

fn shot(plugins: &std::path::Path, name: &str, layout: bool, folded_defaults: &[&str], values: Value, fold: Option<&str>) {
    let folder = plugins.join("layoutdemo");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = format!(
        r#"{{"id":"layoutdemo","name":"Layout demo","version":"1.0.0","capabilities":["commands@0.1"],"runtime":{{"module":"plugin.wasm","commands":["solid.box"],"entries":[{{"name":"cabinet","effect":"edit","input_schema":{}}}]}}}}"#,
        schema(layout, folded_defaults)
    );
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("../src/plugin_menu_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version);
    std::fs::write(folder.join("plugin.json"), manifest).unwrap();
    std::fs::write(folder.join("plugin.wasm"), wat::parse_str(&wat).unwrap()).unwrap();
    let mut h = open_cabinet(plugins, "layoutdemo", values, false);
    assert!(scenario::handle_at("plugin_dialog:field:width").is_some(), "the dialog is open");
    // A fresh context hands every texture, fonts included, to the software rasteriser.
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let size = egui::vec2(1280.0, 720.0);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    for _ in 0..8 {
        raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    }
    if folded_defaults.contains(&"Joinery") {
        assert!(scenario::handle_at("plugin_dialog:field:joints").is_none(), "section with x-solidcraft-section-open: false starts folded");
    }
    if folded_defaults.contains(&"Drawers") {
        assert!(scenario::handle_at("plugin_dialog:field:drawers").is_none(), "section with x-solidcraft-section-open: false starts folded");
    }
    if let Some(section) = fold {
        // Folding is per context, so it is clicked in the context that is rasterised.
        let pos = scenario::handle_at(&format!("dialog:section:{section}")).expect("collapsible heading");
        let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        raster::paint_at(&mut h, &mut textures, vec![egui::Event::PointerMoved(pos), click(true)], size);
        raster::paint_at(&mut h, &mut textures, vec![click(false)], size);
        for _ in 0..3 {
            raster::paint_at(&mut h, &mut textures, Vec::new(), size);
        }
        assert!(scenario::handle_at("plugin_dialog:field:joints").is_none(), "the folded section's field is hidden");
    }
    let output = raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    let drawn = !layout || (scenario::rect_of("dialog:section:Carcass").is_some() && scenario::handle_at("plugin_dialog:help:width").is_some());
    let image = raster::raster(&mut h, &textures, output);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-dialog-layout");
    std::fs::create_dir_all(&dir).unwrap();
    image.save(dir.join(format!("{name}.png"))).unwrap();
    assert!(drawn, "{name}: the heading and the help link are drawn");
}

/// Both tests mutate process-wide theme and scenario handle registries.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn plugin_dialog_layout_renders_headings_folds_units_and_help() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    // Only this test's plugin: never the plugins installed for the person running the tests.
    let plugins = std::env::temp_dir().join(format!("solidcraft-plugin-dialog-layout-{}", std::process::id()));
    std::fs::create_dir_all(&plugins).unwrap();
    let previous = solidcraft_theme::is_dark();
    solidcraft_theme::set_dark(false);
    shot(&plugins, "before", false, &[], json!({}), None);
    shot(&plugins, "after-mm", true, &[], json!({}), None);
    shot(&plugins, "after-in-joinery-folded", true, &[], json!({"units":"in"}), Some("Joinery"));
    shot(&plugins, "after-default-folded", true, &["Joinery", "Drawers"], json!({}), None);
    let _ = std::fs::remove_dir_all(&plugins);
    solidcraft_theme::set_dark(previous);
}

#[test]
fn plugin_dialog_presets_render_at_desktop_and_narrow_widths() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let plugins = std::env::temp_dir().join(format!("solidcraft-plugin-dialog-presets-{}", std::process::id()));
    let folder = plugins.join("presetdemo");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let schema = r#"{
        "type":"object",
        "x-solidcraft-field-order":"declared",
        "properties":{
            "width":{"type":"number","title":"Width","default":600,"exclusiveMinimum":0,"unit":"mm","x-solidcraft-presets":[300,450,600,900]},
            "finger_gap":{"type":"number","title":"Finger gap","default":15,"exclusiveMinimum":0,"unit":"mm","x-solidcraft-presets":[10,15,20,25,30]},
            "plinth_height":{"type":"number","title":"Plinth height","default":125,"exclusiveMinimum":0,"unit":"mm","x-solidcraft-presets":[100,125,150,180]},
            "door_gap":{"type":"integer","title":"Door gap","default":2,"minimum":1,"maximum":10,"unit":"mm","x-solidcraft-presets":[2,3,4]}
        }
    }"#;
    let manifest = format!(
        r#"{{"id":"presetdemo","name":"Cabinet presets","version":"1.0.0","capabilities":["commands@0.1"],"runtime":{{"module":"plugin.wasm","commands":["solid.box"],"entries":[{{"name":"cabinet","effect":"edit","input_schema":{schema}}}]}}}}"#
    );
    let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
    let wat = include_str!("../src/plugin_menu_fixture.wat").replace("PLUGIN_PACKAGE", package).replace("PLUGIN_VERSION", version);
    std::fs::write(folder.join("plugin.json"), manifest).unwrap();
    std::fs::write(folder.join("plugin.wasm"), wat::parse_str(&wat).unwrap()).unwrap();

    let previous = solidcraft_theme::is_dark();
    let evidence_dir = std::env::var_os("SOLIDCRAFT_PRESETS_EVIDENCE").map(std::path::PathBuf::from);
    for (name, dark, size, click_target) in [
        ("presets-light-1280x720", false, egui::vec2(1280.0, 720.0), None),
        ("presets-dark-1280x720-picked", true, egui::vec2(1280.0, 720.0), Some("plugin_dialog:preset:finger_gap:25")),
        ("presets-dark-narrow-720x560", true, egui::vec2(720.0, 560.0), None),
    ] {
        solidcraft_theme::set_dark(dark);
        let mut h = open_cabinet(&plugins, "presetdemo", json!({}), dark);
        assert!(scenario::handle_at("plugin_dialog:preset:finger_gap:15").is_some(), "{name}: preset chip drawn");
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
        for _ in 0..6 {
            raster::paint_at(&mut h, &mut textures, Vec::new(), size);
        }
        if let Some(target) = click_target {
            let pos = scenario::handle_at(target).expect("preset chip handle");
            let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            raster::paint_at(&mut h, &mut textures, vec![egui::Event::PointerMoved(pos), click(true)], size);
            raster::paint_at(&mut h, &mut textures, vec![click(false)], size);
            for _ in 0..3 {
                raster::paint_at(&mut h, &mut textures, Vec::new(), size);
            }
        }
        let output = raster::paint_at(&mut h, &mut textures, Vec::new(), size);
        assert!(scenario::rect_of("plugin_dialog:preset:width:600").is_some());
        assert!(scenario::rect_of("plugin_dialog:preset:door_gap:2").is_some());
        if let Some(dir) = &evidence_dir {
            let image = raster::raster(&mut h, &textures, output);
            std::fs::create_dir_all(dir).unwrap();
            image.save(dir.join(format!("{name}.png"))).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&plugins);
    solidcraft_theme::set_dark(previous);
}
