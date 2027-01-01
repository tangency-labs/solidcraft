//! Raster checks for the real Parameters and Crash Reports cards at device scales.
use crate::raster;

use egui::{ColorImage, Rect, TextureId, pos2};
use serde_json::json;
use solidcraft_theme::Tokens;
use solidcraft_ui_egui::scenario::{self, Harness};
use std::collections::HashMap;

fn setup(dark: bool, ppp: f32) -> Harness {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1100,"height":1500}));
    h.call("ui.set", json!({"dark":dark}));
    h.app.home.open = false;
    h.app.preferences.ui_scale = ppp;
    h
}

fn capture(h: &mut Harness, name: &str) -> (image::RgbaImage, Rect, egui::FullOutput) {
    // Control calls run layout frames. A fresh context ensures this renderer receives
    // the initial font atlas and every icon texture, including the white fill texel.
    h.ctx = egui::Context::default();
    h.ctx.set_pixels_per_point(h.app.preferences.ui_scale);
    solidcraft_ui_egui::fonts::setup_fonts(&h.ctx);
    solidcraft_theme::apply(&h.ctx);
    let mut textures: HashMap<TextureId, ColorImage> = HashMap::new();
    for _ in 0..8 {
        raster::paint(h, &mut textures, vec![]);
    }
    if name.starts_with("crash-") {
        // ScrollAreaOutput reports the viewport before auto-shrink; use the painted list bounds.
        let viewport =
            scenario::rect_of("dialog:list:reports:viewport").unwrap().intersect(scenario::rect_of("dialog:list:reports").unwrap().shrink(1.0));
        let at = if name.ends_with("true") { viewport.right_top() + egui::vec2(-1.0, 4.0) } else { viewport.right_bottom() - egui::vec2(4.0, 1.0) };
        for _ in 0..8 {
            raster::paint(h, &mut textures, vec![egui::Event::PointerMoved(at)]);
        }
    }
    let out = raster::paint(h, &mut textures, vec![]);
    let card = scenario::rect_of("dialog:window")
        .unwrap_or_else(|| scenario::rect_of("dialog:header").unwrap().union(scenario::rect_of("dialog:footer").unwrap()));
    let card_image = raster::raster_rect(h, &textures, out.clone(), card);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/popup-regressions");
    std::fs::create_dir_all(&dir).unwrap();
    raster::save_png(&card_image, &dir.join(format!("{name}.png")));
    (card_image, card, out)
}

fn crop_from_card(card_image: &image::RgbaImage, card: Rect, rect: Rect, ppp: f32) -> image::RgbaImage {
    let origin_x = (card.left() * ppp).max(0.0) as u32;
    let origin_y = (card.top() * ppp).max(0.0) as u32;
    let x = ((rect.left() * ppp).max(0.0) as u32).saturating_sub(origin_x);
    let y = ((rect.top() * ppp).max(0.0) as u32).saturating_sub(origin_y);
    let w = ((rect.width() * ppp) as u32).min(card_image.width().saturating_sub(x));
    let h = ((rect.height() * ppp) as u32).min(card_image.height().saturating_sub(y));
    image::imageops::crop_imm(card_image, x, y, w, h).to_image()
}

#[test]
fn parameter_transfer_buttons_use_existing_distinct_tray_arrows_at_1x_and_2x() {
    let cases = [(false, 1.0_f32), (false, 2.0), (true, 1.0), (true, 2.0)];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(dark, ppp)) = cases.get(idx) else { break };
                            let mut h = setup(dark, ppp);
                            h.app.start("parameters.change");
                            let (card_image, card, out) = capture(&mut h, &format!("parameters-{dark}-{ppp}x"));
                            let meshes = h.ctx.tessellate(out.shapes, ppp);
                            let t = Tokens::get();
                            for (label, id, handle) in [
                                ("Import", "import_tray", "params:import"),
                                ("Export CSV", "export_tray", "params:export_csv"),
                                ("Export JSON", "export_tray", "params:export_json"),
                            ] {
                                let button = scenario::rect_of(handle).unwrap();
                                // Narrow headers use the kit's icon-only button; labelled actions keep 14 pt icons.
                                let icon_side =
                                    if button.width() <= t.control_height { button.width() - 2.0 * t.form_icon_inset } else { t.space_14 };
                                let expected = format!("icon:{id}:{}", (icon_side * ppp) as u32);
                                assert_ne!(solidcraft_ui_egui::icon_svg::resolve(id).master, "placeholder");
                                assert!(
                                    meshes.iter().any(|clipped| match &clipped.primitive {
                                        egui::epaint::Primitive::Mesh(mesh) =>
                                            h.ctx.tex_manager().read().meta(mesh.texture_id).is_some_and(|meta| meta.name == expected)
                                                && mesh.vertices.iter().any(|v| button.contains(v.pos)),
                                        _ => false,
                                    }),
                                    "{label} must render {expected} inside its own button"
                                );
                                let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/popup-regressions");
                                raster::save_png(
                                    &crop_from_card(&card_image, card, button, ppp),
                                    &dir.join(format!("{id}-{label}-{dark}-{ppp}x.png")),
                                );
                            }
                            assert_ne!(
                                solidcraft_ui_egui::icon_svg::resolve("import_tray").master,
                                solidcraft_ui_egui::icon_svg::resolve("export_tray").master
                            );
                        }
                    })
                    .unwrap(),
            );
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
}

const REPORT: &str = "20261018-210412-bb60791ed6692f1d";

#[test]
fn crash_card_has_no_horizontal_bar_but_long_reports_still_scroll_vertically() {
    let mut cases = Vec::with_capacity(8);
    for dark in [false, true] {
        for ppp in [1.0_f32, 2.0] {
            for long in [false, true] {
                cases.push((dark, ppp, long));
            }
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(cases.len()).clamp(1, 8);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(dark, ppp, long)) = cases.get(idx) else { break };
                            let mut h = setup(dark, ppp);
                            let folder = h.dir.join("crashes");
                            // Diagnostic previews are bounded now. Overflow comes from several cards,
                            // including one with a long line and hundreds of diagnostic lines.
                            for index in 0..if long { 12 } else { 1 } {
                                let id = if index == 0 { REPORT.to_owned() } else { format!("202610{:02}-210412-bb60791ed6692f1d", 18 - index) };
                                let message = if long && index == 0 {
                                    format!("{}\n{}", "Long report line. ".repeat(100), "Diagnostic frame.\n".repeat(800))
                                } else {
                                    "The radius produced a degenerate face while rebuilding Fillet2.".to_owned()
                                };
                                std::fs::create_dir_all(folder.join(&id)).unwrap();
                                std::fs::write(
                                    folder.join(&id).join("report.json"),
                                    json!({"format":"solidcraft-crash/1", "id":id, "kind":"command_panic", "count":3,
                                        "first_seen":format!("2026-10-{:02}T21:04:12Z", 18 - index), "message":message,
                                        "command":{"command":"solid.fillet","params":{"radius":2}}, "backtrace":[],
                                        "app":{"version":"0.16.1"}, "system":{}})
                                    .to_string(),
                                )
                                .unwrap();
                            }
                            h.app.crashes.folder = Some(folder);
                            h.call("ui.help", json!({"item":"crashes"}));
                            for expanded in [false, true] {
                                if expanded {
                                    h.step(&json!({"click":{"handle":format!("dialog:card:{REPORT}:toggle")}})).unwrap();
                                }
                                let (card_image, dialog_rect, out) = capture(&mut h, &format!("crash-{dark}-{ppp}x-expanded-{expanded}-long-{long}"));
                                let viewport = scenario::rect_of("dialog:list:reports:viewport").unwrap();
                                let card = scenario::rect_of(&format!("dialog:card:{REPORT}")).unwrap();
                                let toggle = scenario::rect_of(&format!("dialog:card:{REPORT}:toggle")).unwrap();
                                let t = Tokens::get();
                                assert!(card.left() >= viewport.left() - 1.0 && card.right() <= viewport.right() + 1.0);
                                assert!(scenario::count_of("dialog:list:reports:content_width").unwrap() <= f64::from(viewport.width().ceil()));
                                for action in ["report", "delete"] {
                                    let rect = scenario::rect_of(&format!("dialog:card:{REPORT}:{action}")).unwrap();
                                    assert!(card.contains_rect(rect));
                                    assert!(!toggle.intersects(rect), "actions stay outside the disclosure target");
                                }
                                if expanded {
                                    for field in ["version", "command", "code", "copy", "copy_details"] {
                                        assert!(card.contains_rect(scenario::rect_of(&format!("dialog:card:{REPORT}:{field}")).unwrap()), "{field}");
                                    }
                                    let code = scenario::rect_of(&format!("dialog:card:{REPORT}:code")).unwrap();
                                    assert!(code.height() < t.control_height * 3.0, "long diagnostics stay a bounded preview");
                                } else {
                                    assert!(scenario::rect_of(&format!("dialog:card:{REPORT}:code")).is_none());
                                    assert!(card.height() < t.control_height * 2.0, "collapsed cards stay compact");
                                }
                                if long {
                                    let next = scenario::rect_of("dialog:card:20261017-210412-bb60791ed6692f1d").unwrap();
                                    assert!((next.top() - card.bottom() - t.space_8).abs() <= 1.0);
                                }
                                // Check the scrollbar primitive rather than glyph pixels in the new
                                // summary's second line: labels and action icons may also use form_ink.
                                assert!(
                                    !out.shapes.iter().any(|shape| matches!(&shape.shape,
                                        egui::Shape::Rect(rect) if rect.fill == t.form_ink
                                            && viewport.intersects(rect.rect) && rect.rect.width() > rect.rect.height()
                                            && rect.rect.width() > t.control_height
                                    )),
                                    "no horizontal scrollbar: dark={dark}, ppp={ppp}, long={long}, expanded={expanded}"
                                );
                                let right = Rect::from_min_max(
                                    pos2(viewport.right() - 4.0, viewport.top() + 2.0),
                                    pos2(viewport.right(), viewport.bottom() - 2.0),
                                );
                                let bar_pixels =
                                    crop_from_card(&card_image, dialog_rect, right, ppp).pixels().filter(|p| p.0 == t.form_ink.to_array()).count();
                                assert_eq!(
                                    bar_pixels > 0,
                                    long,
                                    "vertical scrollbar pixels: {bar_pixels}, long={long}, dark={dark}, ppp={ppp}, expanded={expanded}"
                                );
                                if expanded {
                                    h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":-120}));
                                    h.frames(30);
                                    let moved = scenario::rect_of(&format!("dialog:card:{REPORT}")).unwrap();
                                    if long {
                                        assert!(moved.top() < card.top() - 1.0, "the card list responds to vertical scrolling");
                                    } else {
                                        assert!((moved.top() - card.top()).abs() <= 1.0, "a fitting card does not scroll");
                                    }
                                }
                            }
                        }
                    })
                    .unwrap(),
            );
        }
        for handle in handles {
            handle.join().unwrap();
        }
    });
}
