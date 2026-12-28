//! Review image of where an operation failed (decision 86, #34569): a round refused where it would
//! break through a thin wall, in a part placed 100 mm along x, its feature selected in the
//! History; the view's mark over the app's headless model render.
use crate::raster;
use egui::{ColorImage, Pos2, Rect, TextureId, vec2};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_ui_egui::scenario::Harness;
use std::collections::HashMap;

#[test]
fn a_failed_rounds_mark_is_drawn_over_the_model() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/failure-marker-review");
    std::fs::create_dir_all(&dir).unwrap();
    solidcraft_ui_egui::gpu::install_cpu_picture_renderer();
    let mut h = Harness::new();
    h.app.home.open = false;
    // A 104 x 64 x 42 case hollowed 2 mm from the inside, open at the bottom, in a part placed
    // 100 mm along x; an R7 round of its outer top edge opens the wall at the hollow's corner.
    h.app.run("component.create", json!({"name":"Case","grounded":true})).unwrap();
    h.app.run("solid.box", json!({"length":104,"width":64,"height":42,"corner":[-52,-32,0]})).unwrap();
    h.app.run("solid.box", json!({"length":100,"width":60,"height":41,"corner":[-50,-30,-1],"operation":"cut"})).unwrap();
    let round = h.app.run("solid.fillet", json!({"edges":[[0,32,42]],"radius":7}));
    assert!(round.is_err(), "the round is refused: {round:?}");
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    // A fresh context, so the textures the raster reads are all uploaded from its first frame.
    h.ctx = egui::Context::default();
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures = HashMap::new();
    let size = vec2(1280., 720.);
    raster::paint_at(&mut h, &mut textures, vec![], size);
    // The refused round as a feature, failing, to select in the History.
    let id = {
        let doc = h.app.session.doc_mut();
        let case = doc.components.iter().find(|c| c.name == "Case").map(|c| c.id).unwrap();
        let o = doc.occurrences.iter_mut().find(|o| o.component == case).unwrap();
        o.transform[3][0] = 100.0;
        let kind = solidcraft_engine::doc::FeatureKind::Fillet {
            faces: Vec::new(),
            edges: vec![solidcraft_engine::doc::Position(solidcraft_values::Vec3::new(0.0, 32.0, 42.0))],
            radius: "7".into(),
            body: None,
            style: Default::default(),
            fit: Default::default(),
            corner: Default::default(),
            setbacks: Vec::new(),
            corner_styles: Vec::new(),
            turn: Default::default(),
            tangent_chain: true,
            edge_radii: Vec::new(),
            overflow: solidcraft_engine::doc::FilletOverflow::RollPast,
            curved_end: solidcraft_engine::doc::FilletEnd::NEW,
            keeps_alone: false,
            ends: solidcraft_engine::doc::BlendEnd::NEW,
            end_styles: Vec::new(),
            saved_radii: Vec::new(),
        };
        let id = doc.add_feature(kind, None).unwrap();
        doc.feature_mut(id).unwrap().component = case;
        id
    };
    h.app.session.refresh();
    h.app.session.selection = vec![Sel::Feature { id }];
    h.app.fit_view();
    for _ in 0..6 {
        raster::paint_at(&mut h, &mut textures, vec![], size);
    }
    let mut out = raster::paint_at(&mut h, &mut textures, vec![], size);
    assert!(solidcraft_ui_egui::scenario::handle_at("failure_marker").is_some(), "the view marks where the round failed");
    let rect = h.app.viewport.rect.unwrap();
    let png = solidcraft_ui_egui::control::view_png(&h.app, rect.width().round() as u32, rect.height().round() as u32).unwrap();
    let model = image::load_from_memory(&png).unwrap().to_rgba8();
    let tex = TextureId::User(78);
    textures.insert(tex, ColorImage::from_rgba_unmultiplied([model.width() as usize, model.height() as usize], model.as_raw()));
    // The model goes under the mark: before its dot, the first shape it draws.
    let error = solidcraft_theme::Tokens::view().error;
    let dot = out
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, egui::Shape::Circle(c) if (c.radius - 3.0).abs() < 1e-3 && c.fill == error))
        .expect("the mark's dot");
    out.shapes.insert(
        dot,
        egui::epaint::ClippedShape::new(
            rect,
            egui::Shape::image(tex, rect, Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)), egui::Color32::WHITE),
        ),
    );
    raster::raster(&mut h, &textures, out).save(dir.join("failure-marker.png")).unwrap();
}
