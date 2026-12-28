//! Plugin panels and the Plugins page, rasterised from their actual egui meshes.
use crate::raster;

use egui::{ColorImage, TextureId};
use serde_json::json;
use solidcraft_ui_egui::scenario::{self, Harness};
use std::collections::HashMap;

type Textures = HashMap<TextureId, ColorImage>;
#[test]
fn declared_plugin_panel_uses_the_shared_host_and_renders_in_both_themes() {
    use solidcraft_engine::plugin::ui::*;
    let previous = solidcraft_theme::is_dark();
    for dark in [false, true] {
        for (width, height) in [(1280.0, 720.0), (800.0, 600.0)] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.call("ui.set", json!({"dark":dark}));
            h.frames(3);
            let declaration = PanelSpec {
                id: "jobs".into(),
                title: "Machining jobs".into(),
                zones: vec![DockZone::Bottom],
                initially_visible: true,
                default_height: None,
                layout: Layout {
                    root: 0,
                    nodes: vec![
                        Node { widget: Widget::Group(vec![1, 2, 3]) },
                        Node { widget: Widget::Text("Plate / Setup 1".into()) },
                        Node {
                            widget: Widget::Toolbar(vec![ButtonSpec { label: "Post setup".into(), icon: None, entry: "post".into(), enabled: None }]),
                        },
                        Node {
                            widget: Widget::Table(TableSpec {
                                bind: "/jobs".into(),
                                row_id: "id".into(),
                                columns: vec![
                                    Column { key: "name".into(), label: "Operation".into(), unit: None },
                                    Column { key: "tool".into(), label: "Tool".into(), unit: None },
                                    Column { key: "state".into(), label: "State".into(), unit: None },
                                ],
                                select: SelectionMode::Single,
                                on_select: Some("select".into()),
                                on_edit: Some("edit".into()),
                            }),
                        },
                    ],
                },
            };
            let mut data = PanelData::default();
            let updates: Vec<_> = [
                ("0", "Face stock", "Face mill Ø 20", "Complete"),
                ("1", "Pocket", "End mill Ø 6", "Ready"),
                ("2", "Drill holes", "Drill Ø 3", "Skipped"),
            ]
            .into_iter()
            .flat_map(|(id, name, tool, state)| {
                [
                    Datum { path: format!("/jobs/{id}/id"), value: UiValue::Text(id.into()) },
                    Datum { path: format!("/jobs/{id}/name"), value: UiValue::Text(name.into()) },
                    Datum { path: format!("/jobs/{id}/tool"), value: UiValue::Text(tool.into()) },
                    Datum { path: format!("/jobs/{id}/state"), value: UiValue::Text(state.into()) },
                ]
            })
            .collect();
            data.set_data(&updates).unwrap();
            let folder = h.dir.join("machining");
            std::fs::create_dir_all(&folder).unwrap();
            let declarations = Declarations { ui_version: UI_VERSION, panels: vec![declaration], workspaces: Vec::new() };
            let entries: Vec<_> =
                ["post", "select", "edit"].into_iter().map(|name| json!({"name":name,"effect":"read","input_schema":{"type":"object"}})).collect();
            let manifest = json!({"id":"machining","name":"Machining","version":"1","capabilities":["commands@0.2","ui@0.1"],"runtime":{
                "module":"plugin.wasm","commands":["inspect.measure"],"entries":entries,
                "limits":{"fuel":1000000,"memory_mib":2,"deadline_ms":5000},"ui":declarations
            }});
            let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
            // Render inert manifest declarations with seeded data; the worker regression runs the guest.
            let source = include_str!("../../craft-plugin-wasm/src/ui_fixture.wat")
                .replace("__PACKAGE__", package)
                .replace("__VERSION__", version)
                .replace("__COMMAND__", "inspect.measure")
                .replace("__COMMAND_LEN__", "15")
                .replace("__ARGS__", "{}")
                .replace("__ARGS_LEN__", "2");
            std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
            std::fs::write(folder.join("plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
            solidcraft_engine::plugin::sync_panels(&mut h.app.session);
            h.app.session.plugin_state.panels.get_mut("machining").unwrap().data.insert("jobs".into(), data);
            h.ctx = egui::Context::default();
            solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
            solidcraft_theme::apply(&h.ctx);
            let mut textures = Textures::new();
            for _ in 0..8 {
                raster::paint_at(&mut h, &mut textures, Vec::new(), egui::vec2(width, height));
            }
            let frame = h.app.universal_panel_frame().unwrap();
            let panel = frame
                .layout
                .sections
                .iter()
                .find(|section| section.instance.0.starts_with("plugin."))
                .expect("plugin panel registered in the shared host");
            assert!(panel.outer.origin.y >= 0.0);
            let row = scenario::rect_of("plugin-panel:machining:jobs:row:0").expect("table rows are host widgets");
            assert!(h.ctx.viewport_rect().contains_rect(row));
            let output = raster::paint_at(&mut h, &mut textures, Vec::new(), egui::vec2(width, height));
            let image = raster::raster(&mut h, &textures, output);
            let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-docked-panels");
            std::fs::create_dir_all(&dir).unwrap();
            image.save(dir.join(format!("plugin-panel-{}-{width:.0}x{height:.0}.png", if dark { "dark" } else { "light" }))).unwrap();
            h.app.session.disabled_plugins.insert("machining".into());
            h.app.preferences.disabled_plugins.insert("machining".into());
            raster::paint_at(&mut h, &mut textures, Vec::new(), egui::vec2(width, height));
            assert!(
                !h.app.universal_panel_frame().unwrap().layout.sections.iter().any(|section| section.instance.0.starts_with("plugin.")),
                "disabled plugins stop presenting immediately"
            );
        }
    }
    solidcraft_theme::set_dark(previous);
}

/// Plugins have no resource ceilings, so Preferences › Plugins has no fields for them.
#[test]
fn the_plugins_page_has_no_resource_ceiling_fields() {
    let mut h = Harness::new();
    // An empty plugins folder: plugins installed on this computer would lengthen the page and push
    // the limits below the visible part.
    h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
    h.call("ui.resize", json!({"width":1100,"height":1500}));
    h.call("ui.prefs", json!({"language":"en","open":"Plugins"}));
    h.app.home.open = false;
    // A fresh context lets this painter receive the entire font atlas and icon uploads.
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures = Textures::new();
    for _ in 0..8 {
        raster::paint(&mut h, &mut textures, vec![]);
    }
    assert!(scenario::rect_of("prefs:plugins:folder").is_some(), "the page is drawn");
    assert!(scenario::rect_of("prefs:plugins:advanced_limits").is_none());
    assert!(scenario::rect_of("dialog:control:Max plugin fuel").is_none());
}
