//! Review evidence from the actual developer UI, without taking over the desktop.
#[allow(dead_code)]
#[path = "support/raster.rs"]
mod raster;

use solidcraft_theme as theme;
use solidcraft_ui_egui::{
    broken_view_preview::BreakPreview,
    scenario::Harness,
    ui_kit::{Container, Surface},
};
use std::collections::HashMap;

/// Capture the actual Drawing workspace with the same rail before and after the edit.
/// Run explicitly for PR evidence. The workspace interaction tests exercise the clicks in CI.
#[test]
#[ignore = "renders full Drawing workspace images for review"]
fn render_saved_broken_view_on_sheet() {
    // Every command family, before the first command lookup: this binary doesn't otherwise link
    // engine-app, so its load-time install (`test-support`) would not run.
    solidcraft_engine_app::install();
    use serde_json::json;
    let mut h = Harness::new();
    h.app.preferences.workspace_follows_view = false;
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":200,"width":12,"height":24,"body_name":"Rail"})).unwrap();
    for x in [24, 94, 176] {
        h.app.run("solid.cylinder", json!({"radius":5,"height":16,"base":[x,-2,12],"axis":"Y","operation":"cut","targets":["Rail"]})).unwrap();
    }
    solidcraft_ui_egui::workspace::enter(&mut h.app, "drawing").unwrap();
    h.app.run("drawing.create", json!({})).unwrap();
    h.app.ui.tab = "DRAWING LAYOUT".into();
    let result = h.app.run("drawing.view.base", json!({"sheet":"Sheet 1","view":"front","scale":"1:1","position_mm":[210,145]})).unwrap();
    let view = &result["view"];
    let dimension =
        h.app.run("drawing.dimension.add", json!({"view":view,"kind":{"linear":{"a":[0,0,0],"b":[200,0,0],"direction":"horizontal"}}})).unwrap();
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    let mut textures = HashMap::new();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/broken-view-review");
    std::fs::create_dir_all(&dir).unwrap();
    let id = solidcraft_engine::doc::ids::decode(view.as_str().unwrap()).unwrap();
    let sheet = h.app.session.drawing("test").unwrap().view(id).unwrap().sheet;
    let dim = solidcraft_engine::doc::ids::decode(dimension["dimension"].as_str().unwrap()).unwrap();
    let mut capture = |h: &mut Harness, name: &str, size: egui::Vec2, tool_open: bool| {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let start = std::time::Instant::now();
        loop {
            let output = raster::paint_at(h, &mut textures, vec![], size);
            let page = solidcraft_ui_egui::drawing_sheet_page::inspect(&h.app);
            let rail_ready = page["views"].as_array().is_some_and(|states| {
                states.iter().any(|state| state["view"] == *view && state["status"] == "drawn" && state["out_of_date"] == false)
            });
            let sheet_visible = solidcraft_ui_egui::scenario::rect_of("sheet:paper").is_some_and(|paper| screen.intersect(paper).is_positive());
            let angle = solidcraft_ui_egui::scenario::rect_of("drawing:break:angle");
            let tool_ready = if tool_open { angle.is_some_and(|rect| screen.contains_rect(rect)) } else { angle.is_none() };
            assert!(page["error"].is_null(), "{name}: {page}");
            if rail_ready && page["working"] == false && sheet_visible && tool_ready {
                let scene = solidcraft_engine::drawing_scene::extract(&mut h.app.session, sheet).unwrap();
                if !scene.stale_dimensions.contains(&dim) && scene.dimensions.iter().any(|d| d.dimension == dim && d.drawn) {
                    let image = raster::raster(h, &textures, output);
                    assert_eq!(image.dimensions(), (size.x as u32, size.y as u32));
                    image.save(dir.join(name)).unwrap();
                    break;
                }
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(120), "{name}: angle={angle:?}, page={page}");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    };
    let full = egui::vec2(1280.0, 720.0);
    capture(&mut h, "sheet-before.png", full, false);
    h.app
        .run(
            "drawing.view.break",
            json!({"view":view,"angle_rad":-60_f64.to_radians(),"shortening_axis":[1,0],
        "breaks":[{"start":62,"end":112,"gap_mm":6}]}),
        )
        .unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Drawing { drawing: h.app.session.open_drawing.unwrap(), object: id }];
    h.app.start("drawing.view.break");
    capture(&mut h, "sheet-break-tool.png", full, true);
    capture(&mut h, "sheet-break-tool-small.png", egui::vec2(960.0, 640.0), true);

    let design = dir.join("broken-rail.sc");
    let drawing = solidcraft_engine::doc::ids::encode(h.app.session.open_drawing.unwrap());
    h.app.run("file.save_as", json!({"path":design})).unwrap();
    let mut reopened = Harness::new();
    reopened.app.run("doc.open", json!({"path":design})).unwrap();
    reopened.app.run("drawing.open", json!({"drawing":drawing})).unwrap();
    let measurement = reopened.app.run("drawing.dimension.inspect", json!({"dimension":dimension["dimension"]})).unwrap();
    assert_eq!(measurement["value"], 200.0);
    let restored = reopened.app.run("drawing.view.inspect", json!({"view":view})).unwrap();
    assert_eq!(restored["breaks"]["breaks"].as_array().unwrap().len(), 1);
}

#[test]
fn render_oblique_sample_for_alignment_review() {
    solidcraft_engine_app::install();
    let mut h = Harness::new();
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    theme::set_dark(true);
    theme::apply(&h.ctx);
    let mut preview = BreakPreview::oblique_sample();
    let mut textures = HashMap::new();
    let mut output = None;
    for frame in 0..8 {
        let mut out = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 820.0))),
                time: Some(f64::from(frame) / 15.0),
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx().clone();
                let tokens = theme::Tokens::get();
                Container::new(&ctx, Surface::Viewport)
                    .frame(&ctx, tokens.panel, solidcraft_ui_egui::frame::Side::Right)
                    .inner_margin(tokens.space_12)
                    .show(ui, |ui| preview.show(ui));
            },
        );
        raster::collect_textures(&mut textures, &mut out);
        output = Some(out);
    }
    let screenshot = raster::raster(&mut h, &textures, output.unwrap());
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/broken-view-review");
    std::fs::create_dir_all(&dir).unwrap();
    screenshot.save(dir.join("aligned-oblique.png")).unwrap();
}
