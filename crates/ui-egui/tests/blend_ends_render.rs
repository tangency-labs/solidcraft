//! A chamfer's Ends rows, rasterised from the actual egui meshes without a GPU (images in
//! target/blend-ends): several ends, a long place, and a setting whose end is gone.
// The shared helper also has a fixed-size `paint` this test does not use.
#[allow(dead_code)]
use crate::raster;

use egui::{ColorImage, TextureId};
use serde_json::{Value, json};
use solidcraft_ui_egui::scenario::{self, Harness};
use std::collections::HashMap;

/// A plate at `(x, y)` whose long sides turn in past both ends of their middle part, with its chamfer opened for
/// editing.
fn shot(name: &str, (x, y): (f64, f64), edges: Value, styles: Value, dark: bool) {
    let size = egui::vec2(1280.0, 1100.0);
    solidcraft_theme::set_dark(dark);
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.set", json!({"dark": dark}));
    let outline: Vec<[f64; 2]> = [[0.4, 0.0], [19.6, 0.0], [20.0, 5.0], [20.0, 15.0], [19.6, 20.0], [0.4, 20.0], [0.0, 15.0], [0.0, 5.0], [0.4, 0.0]]
        .iter()
        .map(|[a, b]| [x + a, y + b])
        .collect();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.line", json!({"points": outline})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch": "S", "distance": 20, "body_name": "B"})).unwrap();
    let place = |p: &Value| json!([x + p[0].as_f64().unwrap(), y + p[1].as_f64().unwrap(), p[2]]);
    let edges: Vec<Value> = edges.as_array().unwrap().iter().map(place).collect();
    let styles: Vec<Value> = styles.as_array().unwrap().iter().map(|s| json!({"vertex": place(&s["vertex"]), "end": s["end"]})).collect();
    h.app.run("solid.chamfer", json!({"edges": edges, "distance": "2", "tangent_chain": false, "ends": "square", "end_styles": styles})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames(8);
    // A fresh context hands every texture, fonts included, to the software rasteriser.
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    for _ in 0..12 {
        raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    }
    let output = raster::paint_at(&mut h, &mut textures, Vec::new(), size);
    let row = scenario::handle_at("dialog:ui.blend_ends");
    let image = raster::raster(&mut h, &textures, output);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/blend-ends");
    std::fs::create_dir_all(&dir).unwrap();
    image.save(dir.join(format!("{name}.png"))).unwrap();
    assert!(row.is_some(), "{name}: the Ends row is drawn");
}

#[test]
fn a_chamfers_ends_rows_render() {
    let previous = solidcraft_theme::is_dark();
    let one = json!([[0, 10, 20]]);
    let both = json!([[0, 10, 20], [20, 10, 20]]);
    let on = json!([{"vertex": [0, 15, 20], "end": "run_on"}]);
    // on the lower edge, which the chamfer does not touch
    let gone = json!([{"vertex": [0, 15, 20], "end": "run_on"}, {"vertex": [20, 0, 0], "end": "run_on"}]);
    let near = (-1234.5678, 9876.5432);
    shot("two-ends", near, one, on.clone(), false);
    shot("four-ends-dark", near, both.clone(), on, true);
    shot("removed-end", near, both.clone(), gone.clone(), false);
    shot("long-place", (-112_345.678, -298_765.432), both, gone, false);
    solidcraft_theme::set_dark(previous);
}
