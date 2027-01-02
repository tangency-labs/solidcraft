//! Review captures for undo/redo history menus on the application bar (#42262).

use crate::raster;
use egui::{ColorImage, TextureId};
use serde_json::json;
use solidcraft_ui_egui::scenario::{self, Harness};
use std::collections::HashMap;

fn capture_menu(name: &str, width: u32, height: u32, redo: bool) {
    let dir = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/opt/cursor/artifacts"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.step(&json!({"call": "ui.resize", "params": {"width": width, "height": height}})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 12})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 8, "operation": "new"})).unwrap();
    if redo {
        h.app.run("edit.undo", json!({})).unwrap();
    }
    h.frames(4);
    let menu = if redo { "appbar:redo:menu" } else { "appbar:undo:menu" };
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let size = egui::vec2(width as f32, height as f32);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    for _ in 0..6 {
        raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    }
    let pos = scenario::handle_at(menu).expect("application bar menu chevron");
    let click = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    raster::paint_at(&mut h, &mut textures, vec![egui::Event::PointerMoved(pos), click(true)], size);
    raster::paint_at(&mut h, &mut textures, vec![click(false)], size);
    for _ in 0..6 {
        raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    }
    let output = raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    let image = raster::raster(&mut h, &textures, output);
    image.save(dir.join(format!("{name}.png"))).unwrap();
}

#[test]
#[ignore = "run manually with SOLIDCRAFT_SCENARIO_SHOTS set; raster capture deadlocks when CI shares the build lock"]
fn undo_and_redo_history_menus_render_for_review() {
    let previous = solidcraft_theme::is_dark();
    solidcraft_theme::set_dark(false);
    capture_menu("undo-history-menu-1280x720", 1280, 720, false);
    capture_menu("redo-history-menu-1280x720", 1280, 720, true);
    capture_menu("undo-history-menu-640x480", 640, 480, false);
    solidcraft_theme::set_dark(previous);
}
