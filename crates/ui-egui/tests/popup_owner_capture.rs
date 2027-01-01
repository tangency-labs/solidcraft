//! Temporary visual review: rasterise the app's actual egui meshes without WindowServer.
use crate::raster;
use egui::{ColorImage, TextureId};
use serde_json::json;
use solidcraft_ui_egui::{
    dialogs::Kind,
    scenario::{self, Harness},
};
use std::collections::HashMap;
use std::path::Path;

#[test]
fn capture() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/popup-review");
    let root = directory.to_str().unwrap();
    std::fs::create_dir_all(root).unwrap();
    let crashes = format!("{root}/crashes");
    let id = "20261018-210412-bb60791ed6692f1d";
    std::fs::create_dir_all(format!("{crashes}/{id}")).unwrap();
    std::fs::write(
        format!("{crashes}/{id}/report.json"),
        json!({"format":"solidcraft-crash/1","id":id,"kind":"command_panic","count":3,"first_seen":"2026-10-18T21:04:12Z","message":"The radius produced a degenerate face while rebuilding Fillet2.","command":{"command":"solid.fillet","params":{"radius":2}},"backtrace":[],"app":{"version":"0.16.1"},"system":{}}).to_string(),
    )
    .unwrap();
    std::fs::write(format!("{crashes}/{id}/replay.json"), "{}").unwrap();
    let mut cases = Vec::with_capacity(10);
    for dark in [false, true] {
        for mode in ["appearance", "prefs", "crash", "params", "config"] {
            cases.push((dark, mode));
        }
    }
    crate::support::run_parallel(&cases, |&(dark, mode)| {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1100,"height":1500}));
        h.call("ui.set", json!({"dark":dark}));
        h.app.home.open = false;
        let theme = if dark { "dark" } else { "light" };
        if mode == "crash" || mode == "empty" {
            h.app.crashes.folder = Some(std::path::PathBuf::from(if mode == "empty" { format!("{root}/empty") } else { crashes.clone() }));
            h.call("ui.help", json!({"item":"crashes"}));
        } else if mode == "params" || mode == "config" {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
            if mode == "config" {
                h.app.run("config.configure", json!({"params":["width"]})).unwrap();
                h.app.start("config.table");
            } else {
                h.app.start("parameters.change");
            }
        } else if mode == "prefs" {
            h.call("ui.preferences", json!({}));
        } else {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#ccd0d6","appearance":"Aluminum - Satin","opacity":1.0})).unwrap();
            h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
            let path = format!("{root}/review-library-{theme}.json");
            h.app.run("library.export", json!({"path":path,"overwrite":true})).unwrap();
            h.app.start("appearance.assign");
            let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
            k.local.path = path.clone();
            k.local.catalog = Some(solidcraft_engine::io::catalog::Catalog::read(&path).unwrap());
            k.local.selected = k.local.catalog.as_ref().and_then(|c| c.entries.first()).map(|e| e.id.clone());
            k.note = Some("Appearance applied".into());
            if mode == "pbr" {
                k.pbr = Some(Default::default());
                k.component = Some("Plate".into());
            }
        }
        h.ctx = egui::Context::default();
        solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
        let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
        for _ in 0..6 {
            raster::paint(&mut h, &mut textures, vec![]);
        }
        let out = raster::paint(&mut h, &mut textures, vec![]);
        let image = raster::raster(&mut h, &textures, out);
        raster::save_png(&image, Path::new(&format!("{root}/{mode}-{theme}.png")));
        if mode == "appearance" {
            let at = scenario::handle_at("dialog:color:Colour").unwrap();
            for pressed in [true, false] {
                raster::paint(
                    &mut h,
                    &mut textures,
                    vec![
                        egui::Event::PointerMoved(at),
                        egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                    ],
                );
            }
            for _ in 0..3 {
                raster::paint(&mut h, &mut textures, vec![]);
            }
            let out = raster::paint(&mut h, &mut textures, vec![]);
            let image = raster::raster(&mut h, &textures, out);
            raster::save_png(&image, Path::new(&format!("{root}/picker-{theme}.png")));
        }
    });
}
