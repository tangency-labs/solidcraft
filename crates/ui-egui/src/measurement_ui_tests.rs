//! World-axis component dimensions use the same endpoints as the displayed measurement.
use crate::dialogs::Kind;
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

fn result(h: &Harness) -> &Value {
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { result: Some(r), .. } => r,
        _ => panic!("expected a measurement result"),
    }
}

/// A measured item's values, each after its label, with the second unit in brackets when `dual`.
fn lines(h: &Harness, item: &Value, dual: bool) -> Vec<String> {
    let line = |row: crate::measurement_rows::Row| match row.value.second_unit(&h.app).filter(|_| dual) {
        Some(second) => format!("{}  {} [{}]", row.name, row.value.measured(&h.app).shown, second.shown),
        None => format!("{}  {}", row.name, row.value.measured(&h.app).shown),
    };
    crate::measurement_rows::item(item).into_iter().map(line).collect()
}

/// Is there a row of the panel with this name and value? They are painted one after the other.
fn has_row(texts: &[String], name: &str, value: &str) -> bool {
    texts.windows(2).any(|pair| pair[0] == name && pair[1] == value)
}

/// What a click on the Copy button of the Measure panel's row `key` copies.
fn copied(h: &mut Harness, key: &str) -> Vec<String> {
    let at = crate::scenario::handle_at(&format!("measure:copy:{key}")).unwrap_or_else(|| panic!("{key} has no Copy button"));
    let (hover, _) = crate::control::ControlRequest::new("ui.move", json!({"x": f64::from(at.x), "y": f64::from(at.y)}));
    crate::control::handle(&mut h.app, &h.ctx, &hover);
    h.frames(2);
    let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x": f64::from(at.x), "y": f64::from(at.y)}));
    crate::control::handle(&mut h.app, &h.ctx, &request);
    let mut copied = Vec::new();
    for _ in 0..8 {
        h.frame();
        copied.extend(h.output.commands.iter().filter_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        }));
    }
    copied
}

/// Opening the tool must populate its readout before another paint, including when started
/// through the same control request as a toolbar or shortcut command.
#[test]
fn measure_starts_with_selected_vertices_edges_and_faces() {
    for kind in ["vertex", "edge", "face"] {
        for count in 1..=2 {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"length": 30, "width": 40, "height": 12, "body_name": "Box"})).unwrap();
            let points = match kind {
                "edge" => [[15., 0., 0.], [15., 40., 0.]],
                "face" => [[15., 20., 0.], [15., 20., 12.]],
                _ => [[0., 0., 0.], [30., 40., 12.]],
            };
            let items: Vec<Value> = points
                .into_iter()
                .take(count)
                .map(|point| match kind {
                    "vertex" => json!({"type":kind,"body":"Box","point":point}),
                    _ => {
                        let st = crate::open_meshing::session_world(&h.app.session);
                        let mesh = st.body("Box").unwrap().mesh();
                        let point = cad_values::Vec3::from(point);
                        let index = if kind == "edge" {
                            mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
                        } else {
                            mesh.triangles
                                .iter()
                                .zip(&mesh.tri_face)
                                .find_map(|(tri, face)| {
                                    let t = mesh.tri(tri)?;
                                    t.iter().all(|p| (p.z - point.z).abs() < 1e-6).then_some(*face as usize)
                                })
                                .unwrap()
                        };
                        json!({"type":kind,"body":"Box","index":index,"point":point})
                    }
                })
                .collect();
            h.app.run("select.set", json!({"items":items})).unwrap();
            let expected = crate::measurement_rows::measure(&h.app.session, &h.app.session.selection);
            assert!(expected.get("error").is_none(), "{expected}");
            let (req, _rx) = crate::control::ControlRequest::new("ui.start", json!({"command":"inspect.measure"}));
            crate::control::handle(&mut h.app, &h.ctx, &req);
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(d.inputs[0].items.len(), count, "{kind}");
            assert!(h.app.session.selection.is_empty(), "selection belongs to the dialog");
            assert_eq!(*result(&h), expected, "{kind}: result is ready before painting");
            h.call("ui.view", json!({"view":"fit"}));
            if count == 2 {
                assert!(crate::scenario::handle_at("measure:label").is_some(), "{kind}: distance is visible without repicking");
            }
            if kind == "vertex"
                && count == 2
                && let Ok(dir) = std::env::var("SOLIDCRAFT_MEASURE_EVIDENCE")
            {
                h.ctx = egui::Context::default();
                crate::fonts::setup_bundled_fonts(&h.ctx);
                let mut textures = std::collections::HashMap::new();
                for frame in 0..6 {
                    let mut output = h.ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.))),
                            time: Some(frame as f64 / 60.),
                            ..Default::default()
                        },
                        |ui| h.app.ui(ui),
                    );
                    crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                    output.textures_delta.clear();
                    if frame == 5 {
                        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.));
                        let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
                        std::fs::create_dir_all(&dir).unwrap();
                        image.save(std::path::Path::new(&dir).join("measure-preselection.png")).unwrap();
                    }
                }
            }
        }
    }
}

fn vertex_measurement(a: [f64; 3], b: [f64; 3]) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length":3,"width":4,"height":12,"corner":[-3,0,-12],"body_name":"Box"})).unwrap();
    h.app.session.selection = [a, b].into_iter().map(|p| Sel::Vertex { body: "Box".into(), point: p.into() }).collect();
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"fit"}));
    h
}

/// One more frame's shapes, including the viewport labels (which are not widgets).
fn painted_shapes(h: &mut Harness) -> Vec<egui::epaint::ClippedShape> {
    // Continue the harness clock (a hair on) so egui's input history never sees time go backwards.
    let time = h.ctx.input(|i| i.time) + 1e-4;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(time),
        ..Default::default()
    };
    let mut output = h.ctx.run_ui(raw, |ui| h.app.ui(ui));
    output.textures_delta.clear();
    output.shapes
}

/// Inspect the actual painted text.
fn painted_text(h: &mut Harness) -> Vec<String> {
    let text = |s: &egui::epaint::ClippedShape| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None };
    painted_shapes(h).iter().filter_map(text).collect()
}

/// The measured lines painted in the view: each one's two ends, on screen.
fn painted_spans(h: &mut Harness) -> Vec<[egui::Pos2; 2]> {
    painted_segments(h, 2.0)
}

/// The leaders painted from what is measured to a label dragged away: where each starts and ends.
fn painted_leaders(h: &mut Harness) -> Vec<[egui::Pos2; 2]> {
    painted_segments(h, 1.0)
}

fn painted_segments(h: &mut Harness, width: f32) -> Vec<[egui::Pos2; 2]> {
    let stroke = egui::Stroke::new(width, solidcraft_theme::Tokens::get().manipulator);
    let span = |s: &egui::epaint::ClippedShape| match &s.shape {
        egui::Shape::LineSegment { points, stroke: drawn } if *drawn == stroke => Some(*points),
        _ => None,
    };
    painted_shapes(h).iter().filter_map(span).collect()
}

/// A point's complete position must be painted, not merely retained in an ellipsized galley.
#[test]
fn point_coordinates_are_not_truncated_in_the_measure_panel() {
    for layout in ["floating", "compact"] {
        for decimals in [2, 8] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.preferences.length_decimals = decimals;
            h.call("ui.set", json!({"layout":layout}));
            let point = [-99.56, -75.0, 12.345678];
            h.app.run("solid.box", json!({"corner":point,"length":1,"width":1,"height":1,"body_name":"Box"})).unwrap();
            h.app.session.selection = vec![Sel::Vertex { body: "Box".into(), point: point.into() }];
            h.app.start("inspect.measure");
            h.call("ui.view", json!({"view":"fit"}));
            h.frames(6);
            h.ctx = egui::Context::default();
            crate::fonts::setup_bundled_fonts(&h.ctx);
            let mut textures = std::collections::HashMap::new();
            let mut last = None;
            for frame in 0..6 {
                let mut output = h.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| h.app.ui(ui),
                );
                crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
                output.textures_delta.clear();
                last = Some(output);
            }
            let output = last.unwrap();
            if let Ok(dir) = std::env::var("SOLIDCRAFT_MEASURE_EVIDENCE") {
                let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
                let image = crate::ui_kit::test_raster(&h.ctx, output.shapes.clone(), output.pixels_per_point, bounds, &textures);
                std::fs::create_dir_all(&dir).unwrap();
                image.save(std::path::Path::new(&dir).join(format!("coordinates-{layout}-{decimals}.png"))).unwrap();
            }
            for value in point.map(|v| crate::prefs::show_mm(&h.app, v, 1)) {
                let painted = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == value => Some((s.clip_rect, t)),
                    _ => None,
                });
                let (clip, text) = painted.unwrap_or_else(|| panic!("{layout}, {decimals} decimals: {value} is painted"));
                assert!(!text.galley.elided, "{layout}, {decimals} decimals: {value}");
                assert!(clip.expand(1.0).contains_rect(text.visual_bounding_rect()), "{value} stays inside its clip");
            }
        }
    }
}

fn component_rects() -> Vec<egui::Rect> {
    ["measure:label", "measure:label:x", "measure:label:y", "measure:label:z"].into_iter().map(|key| crate::scenario::rect_of(key).unwrap()).collect()
}

#[test]
fn measure_dialog_shows_the_obtuse_corner_of_selected_lines() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[40, 0], [0, 0], [-24, 32]]})).unwrap();
    h.app.session.selection = ["l1", "l2"].into_iter().map(|id| Sel::SketchCurve { id: id.into(), sketch: None }).collect();
    h.app.start("inspect.measure");
    for layout in ["floating", "compact"] {
        h.call("ui.set", json!({"layout": layout}));
        let texts = painted_text(&mut h);
        assert!(texts.contains(&"126.9°".into()), "{layout}: {texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("53.1")), "the supplementary angle must not replace the corner: {texts:?}");
    }
}

/// A datum plane and the origin's axis measure against points: the shapes run on, so the
/// distances are exact rather than sampled.
#[test]
fn a_datum_plane_and_a_point_measure_their_distance() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    h.app.session.selection =
        vec![Sel::Plane { name: "XY".into(), feature: None }, Sel::Vertex { body: "Box".into(), point: [5.0, 5.0, 10.0].into() }];
    h.app.start("inspect.measure");
    h.settle();
    let d = result(&h)["distance_mm"].as_f64().unwrap();
    assert!((d - 10.0).abs() < 1e-9, "{d}");
}

#[test]
fn measurement_axis_distances_follow_the_upstream_centre_min_and_max_choices() {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let mut items = Vec::new();
    for (center, radius) in [([0, 0], 3), ([30, 40], 5)] {
        let made = h.app.run("sketch.circle.center", json!({"center":center,"radius":radius})).unwrap();
        items.push(Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None });
    }
    h.app.session.selection = items;
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"fit"}));
    let measured = result(&h).clone();
    assert!((measured["center_distance"].as_f64().unwrap() - 50.).abs() < 1e-8);
    // 50 - 3 - 5 and 50 + 3 + 5 along the line through the centres, (0.6, 0.8): the components shown
    // are those of the length shown (#41441).
    for (distance, from, to, length) in [("distance_mm", "from", "to", 42.), ("max", "max_from", "max_to", 58.)] {
        assert!((measured[distance].as_f64().unwrap() - length).abs() < 1e-8);
        for (index, part) in [(0, 0.6), (1, 0.8), (2, 0.)] {
            let delta = measured[to][index].as_f64().unwrap() - measured[from][index].as_f64().unwrap();
            assert!((delta - length * part).abs() < 1e-8, "{distance}: {measured}");
        }
    }

    for (label, distance, from, to) in [
        ("Center to center", "center_distance", "center_from", "center_to"),
        ("Min", "distance_mm", "from", "to"),
        ("Max", "max", "max_from", "max_to"),
    ] {
        let [x, y] = h.widget(label).unwrap_or_else(|| panic!("missing upstream distance choice: {label}"));
        h.call("ui.click", json!({"x":x,"y":y}));
        let texts = painted_text(&mut h);
        // Between two centres the offsets say where one hole is from the other; the nearest and the
        // farthest points of two circles are wherever they fall, so there are none.
        for (axis, index) in [("X", 0), ("Y", 1), ("Z", 2)] {
            let delta = measured[to][index].as_f64().unwrap() - measured[from][index].as_f64().unwrap();
            let expected = format!("Δ{axis}: {}", crate::prefs::show_mm(&h.app, delta.abs(), 1));
            assert_eq!(texts.contains(&expected), distance == "center_distance", "{label}, in the view: {texts:?}");
            assert_eq!(texts.contains(&format!("Δ{axis}")), distance == "center_distance", "{label}, in the panel: {texts:?}");
        }
        assert!(texts.contains(&crate::prefs::show_mm(&h.app, measured[distance].as_f64().unwrap(), 1)));
        assert_eq!(*result(&h), measured, "changing the displayed distance must retain upstream measurement results");
    }
}

#[test]
fn measure_shows_signed_part_offsets_on_request_without_replacing_world_distances() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    h.app.preferences.length_decimals = 3;
    h.call("ui.resize", json!({"width":1280,"height":720}));
    let made = h.app.run("component.create", json!({"name":"Plate","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":12,"height":4,"corner":[-10,-6,0],"body_name":"Block"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":made["occurrence"],"axis":[0,1,0],"angle":"30 deg","capture":true})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let body = world.body("Block").unwrap();
    h.call("ui.view", json!({"view":"fit"}));
    h.app.session.selection = [[2., 0., 2. * 3f64.sqrt()], [0., 0., 0.]]
        .into_iter()
        .map(|p| {
            let point = cad_values::Vec3::from(p);
            let index = solidcraft_engine::doc::appearance::face_index_at(body, point).unwrap();
            Sel::Face { body: "Block".into(), index, point }
        })
        .collect();
    h.app.start("inspect.measure");
    let before = result(&h).clone();
    check_plate_readout(&mut h, "world", false);
    h.step(&json!({"click":{"handle":"measure:part_axes"}})).unwrap();
    check_plate_readout(&mut h, "part", true);
    assert_eq!(*result(&h), before);
    h.call("ui.resize", json!({"width":960,"height":600}));
    check_plate_readout(&mut h, "small", true);
    h.step(&json!({"click":{"handle":"measure:part_axes"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:report:part_z").is_none());
    assert!(crate::scenario::rect_of("dialog:report:distance").is_some());
}

fn check_plate_readout(h: &mut Harness, name: &str, local: bool) {
    use crate::scenario::rect_of;
    let save = |h: &mut Harness, suffix: &str| {
        if let Ok(dir) = std::env::var("SOLIDCRAFT_PART_AXES_EVIDENCE") {
            h.picture().save(std::path::Path::new(&dir).join(format!("{name}{suffix}.png"))).unwrap();
        }
    };
    h.frames(5);
    save(h, "");
    assert_eq!(rect_of("dialog:report:part_z").is_some(), local);
    if !local {
        assert!(rect_of("dialog:report:distance").is_some());
        return;
    }
    let body = rect_of("dialog:body:viewport").unwrap();
    let scroll = |h: &mut Harness, delta: f32| {
        let at = body.center();
        h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":delta}));
        h.frames(28);
        h.call("ui.move", json!({"x":5,"y":5}));
        h.frames(3);
    };
    for (key, label, value, suffix) in [
        ("distance", "Distance", "4.000 mm", "-distance"),
        ("ΔX", "World ΔX", "2.000 mm", "-world"),
        ("ΔZ", "World ΔZ", "3.464 mm", "-world-z"),
        ("part_x", "Part ΔX", "0.000 mm", "-part"),
        ("part_y", "Part ΔY", "0.000 mm", "-part-y"),
        ("part_z", "Part ΔZ", "-4.000 mm", "-part-z"),
    ] {
        let at = rect_of(&format!("dialog:report:{key}")).unwrap();
        scroll(h, body.center().y - at.center().y);
        save(h, suffix);
        // Check the text inside the actual scroll viewport at this window size.
        let visible = |text: &str| {
            h.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == text
                && s.clip_rect.intersect(body).contains(t.pos + t.galley.size() * 0.5))
            })
        };
        for text in [label, value] {
            assert!(visible(text), "{name} {suffix}: {text} in {body:?}");
        }
        assert!(!visible("-0.000 mm"));
    }
    scroll(h, 1000.);
}

#[test]
fn measurement_axis_distances_show_absolute_world_components_in_every_view() {
    for reverse in [false, true] {
        let (a, b) = ([0., 0., 0.], [-3., 4., -12.]);
        let mut h = if reverse { vertex_measurement(b, a) } else { vertex_measurement(a, b) };
        assert!((result(&h)["distance_mm"].as_f64().unwrap() - 13.).abs() < 1e-8);
        for view in ["iso", "top", "front", "right"] {
            h.call("ui.view", json!({"view":view}));
            let texts = painted_text(&mut h);
            for text in ["13.00 mm", "ΔX: 3.00 mm", "ΔY: 4.00 mm", "ΔZ: 12.00 mm"] {
                assert!(texts.iter().any(|t| t == text), "{view}, reverse={reverse}: {texts:?}");
            }
            let rects = component_rects();
            for (i, a) in rects.iter().enumerate() {
                assert!(rects.iter().skip(i + 1).all(|b| !a.intersects(*b)), "labels overlap in {view}: {rects:?}");
            }
        }
        h.call("ui.set", json!({"perspective":true}));
        h.call("ui.prefs", json!({"up_axis":"y"}));
        let texts = painted_text(&mut h);
        assert!(texts.contains(&"ΔZ: 12.00 mm".to_string()), "view orientation does not change world-axis distances");
        h.call("ui.key", json!({"key":"Escape"}));
        assert!(crate::scenario::handles("measure:label").is_empty(), "all temporary dimensions disappear on close");
    }
}

#[test]
fn measurement_axis_distances_keep_zero_components_readable_and_follow_units() {
    let mut h = vertex_measurement([0., 0., 0.], [-3., 0., 0.]);
    h.call("ui.view", json!({"view":"top"}));
    let texts = painted_text(&mut h);
    assert!(texts.contains(&"ΔY: 0.00 mm".into()) && texts.contains(&"ΔZ: 0.00 mm".into()));
    let rects = component_rects();
    for (i, a) in rects.iter().enumerate() {
        assert!(rects.iter().skip(i + 1).all(|b| !a.intersects(*b)), "zero-component labels must remain readable: {rects:?}");
    }
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.call("ui.prefs", json!({"length_decimals":3}));
    let texts = painted_text(&mut h);
    assert!(texts.contains(&"ΔX: 0.1181 in".into()), "inch dimensions retain a meaningful fourth digit: {texts:?}");
    assert!(texts.contains(&"ΔY: 0.000 in".into()) && texts.contains(&"ΔZ: 0.000 in".into()));
}

#[test]
fn measurement_axis_distances_can_be_disabled_saved_and_restored_in_preferences() {
    assert!(serde_json::from_value::<crate::prefs::Prefs>(json!({})).unwrap().measure_axis_distances, "existing settings get the default-on option");
    let mut h = vertex_measurement([0., 0., 0.], [-3., 4., -12.]);
    let measurement = result(&h).clone();
    h.call("ui.prefs", json!({"open":"Tools"}));
    // The kit's 24 pt rows scroll inside the bounded Preferences page.
    let page = crate::scenario::rect_of("prefs:page_body").unwrap();
    for _ in 0..8 {
        if page.contains_rect(crate::scenario::rect_of("prefs:measure_axis_distances").unwrap()) {
            break;
        }
        h.call("ui.scroll", json!({"x":page.center().x,"y":page.center().y,"delta":-100}));
        h.frames(12);
    }
    let checkbox_rect = crate::scenario::rect_of("prefs:measure_axis_distances").unwrap();
    assert!(page.contains_rect(checkbox_rect), "the toggle must be visible before clicking: {checkbox_rect:?} in {page:?}");
    let checkbox = checkbox_rect.center();
    h.call("ui.click", json!({"x":checkbox.x,"y":checkbox.y}));
    assert!(!h.app.preferences.measure_axis_distances);
    assert!(crate::scenario::handle_at("measure:label").is_some(), "total stays visible");
    assert!(crate::scenario::handle_at("measure:label:x").is_none());
    assert_eq!(*result(&h), measurement, "hiding the extra overlay does not change the measurement");
    h.call("ui.prefs", json!({"button":"ok"}));
    let texts = painted_text(&mut h);
    assert!(!texts.iter().any(|text| ["ΔX: ", "ΔY: ", "ΔZ: "].iter().any(|axis| text.starts_with(axis))));
    let mut restored = crate::SolveApp::new(Default::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    assert!(!restored.preferences.measure_axis_distances, "disabled preference survives restart");
    h.call("ui.prefs", json!({"open":"Tools","measure_axis_distances":true}));
    assert!(crate::scenario::handle_at("measure:label:x").is_some());
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert!(!h.app.preferences.measure_axis_distances, "Cancel restores the saved choice");
    h.call("ui.prefs", json!({"open":"Tools"}));
    h.call("ui.prefs", json!({"button":"defaults"}));
    assert!(h.app.preferences.measure_axis_distances);
    h.call("ui.prefs", json!({"button":"apply"}));
    h.call("ui.prefs", json!({"measure_axis_distances":false}));
    h.call("ui.prefs", json!({"button":"cancel"}));
    assert!(h.app.preferences.measure_axis_distances, "Cancel restores the last Apply");
}

/// The view numbers the picks as the panel does (#6020): "1" beside the first pick's end of the
/// line, "2" beside the second's, in every view and whichever way round they were picked, clear
/// of the distance label.
#[test]
fn the_view_numbers_the_two_picks() {
    for reverse in [false, true] {
        let (a, b) = ([0., 0., 0.], [-3., 4., -12.]);
        let (first, second) = if reverse { (b, a) } else { (a, b) };
        let mut h = vertex_measurement(first, second);
        for view in ["iso", "top", "front", "right"] {
            h.call("ui.view", json!({"view": view}));
            let texts = painted_text(&mut h);
            assert!(texts.iter().any(|t| t == "1") && texts.iter().any(|t| t == "2"), "{view}: {texts:?}");
            let mut at = |p: [f64; 3]| {
                let r = h.call("ui.at", json!({ "world": p }))["result"].clone();
                egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
            };
            let (pa, pb) = (at(first), at(second));
            let label = crate::scenario::rect_of("measure:label").unwrap();
            for (n, own, other) in [("1", pa, pb), ("2", pb, pa)] {
                let r = crate::scenario::rect_of(&format!("measure:item:{n}")).unwrap();
                assert!(r.center().distance(own) < r.center().distance(other), "{view}, reverse={reverse}: {n} beside its own pick");
                assert!(r.center().distance(own) < 40.0, "{view}: {n} is {} from its pick", r.center().distance(own));
                assert!(!r.intersects(label), "{view}: {n} covers the distance");
            }
        }
        h.call("ui.key", json!({"key": "Escape"}));
        assert!(crate::scenario::handles("measure:item:1").is_empty(), "the numbers go with the measure");
    }
}

/// The labels in the view can be dragged away from the part (#8510): each follows the pointer,
/// keeps a leader to what it measures, picks nothing and starts no box selection on the way, and
/// goes back to its own place on a double-click or with the next measurement.
#[test]
fn the_measure_labels_drag_away_from_the_part_and_back() {
    let mut h = vertex_measurement([0., 0., 0.], [-3., 4., -12.]);
    h.call("ui.view", json!({"view": "iso"}));
    painted_text(&mut h);
    let own = component_rects();
    let measurement = result(&h).clone();
    let picks = h.call("ui.selection", json!({}))["result"].clone();
    let drag = |h: &mut Harness, from: egui::Pos2, by: egui::Vec2| {
        h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + by.x, "y1": from.y + by.y, "steps": 6}));
        painted_text(h);
    };
    // The distance, then the Z part, each dragged by the grabbed point away from the part.
    for (i, by) in [(0, egui::vec2(180.0, -130.0)), (3, egui::vec2(-160.0, 90.0))] {
        let from = component_rects()[i].left_top() + egui::vec2(6.0, 4.0);
        let before = component_rects();
        drag(&mut h, from, by);
        let after = component_rects();
        let moved = after[i].min - before[i].min;
        assert!((moved - by).length() < 1.0, "label {i} follows the pointer: moved {moved:?}, dragged {by:?}");
        if i == 3 {
            assert_eq!(after[..3], before[..3], "only the dragged label moves");
        }
        assert_eq!(*result(&h), measurement, "dragging a label measures nothing new");
        assert_eq!(h.call("ui.selection", json!({}))["result"], picks, "dragging a label picks nothing");
        assert!(h.app.viewport.boxsel.is_none(), "dragging a label starts no box selection");
    }
    let dragged = component_rects();
    assert!(!dragged[0].intersects(own[0]), "the distance left its place over the part: {:?} vs {:?}", dragged[0], own[0]);
    // The view turns: a dragged label stays away from the line by the same amount.
    h.call("ui.view", json!({"view": "front"}));
    painted_text(&mut h);
    let turned = component_rects();
    h.call("ui.view", json!({"view": "iso"}));
    painted_text(&mut h);
    assert_eq!(component_rects()[0], dragged[0], "back in the same view, back in the same place");
    assert!(turned.iter().all(|r| r.is_finite()));
    // A double-click puts the distance back.
    let at = dragged[0].center();
    h.call("ui.click", json!({"x": at.x, "y": at.y, "double": true}));
    painted_text(&mut h);
    assert_eq!(component_rects()[0], own[0], "a double-click puts the label back");
    // Another measurement puts the Z part back too.
    let offsets = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { labels, .. } => (0..4).map(|i| labels.offset(i)).collect::<Vec<_>>(),
        _ => panic!("expected the Measure dialog"),
    };
    assert_ne!(offsets(&h)[3], egui::Vec2::ZERO);
    if let Some(input) = h.app.dialog.as_mut().and_then(|d| d.inputs.first_mut()) {
        input.items = [[0., 0., 0.], [-3., 4., 0.]].into_iter().map(|p| Sel::Vertex { body: "Box".into(), point: p.into() }).collect();
    }
    painted_text(&mut h);
    assert!((result(&h)["distance_mm"].as_f64().unwrap() - 5.).abs() < 1e-8, "measured the new picks");
    assert!(offsets(&h).iter().all(|o| *o == egui::Vec2::ZERO), "{:?}", offsets(&h));
}

/// A 20 × 10 × 5 plate with a ⌀4 hole through its middle, and a ⌀8 counterbore 1 deep when asked.
fn plate_with_a_hole(counterbore: bool) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length":20,"width":10,"height":5,"corner":[0,0,0],"body_name":"Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":2,"height":7,"base":[10,5,-1],"operation":"cut"})).unwrap();
    if counterbore {
        h.app.run("solid.cylinder", json!({"radius":4,"height":2,"base":[10,5,4],"operation":"cut"})).unwrap();
    }
    h
}

/// The rim of radius `radius` about `centre`, as a click on it picks it.
fn rim(h: &Harness, centre: cad_values::Vec3, radius: f64) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let body = st.bodies.first().unwrap();
    let on = |e: &Vec<cad_values::Vec3>| e.len() > 3 && e.iter().all(|p| (p.dist(centre) - radius).abs() < 1e-6);
    let (index, edge) = body.mesh().edges.iter().enumerate().find(|(_, e)| on(e)).map(|(i, e)| (i, e.clone())).unwrap();
    Sel::Edge { body: body.name.clone(), index, point: edge[edge.len() / 2] }
}

/// Measure is open on `items` alone, whatever it was open on.
fn measure_only(h: &mut Harness, items: Vec<Sel>) {
    if h.app.dialog.is_none() {
        h.app.start("inspect.measure");
    }
    h.app.dialog.as_mut().unwrap().inputs[0].items = items;
    h.frames(3);
}

fn choose(h: &mut Harness, row: &str) {
    // Long enough after the last click not to be the second of a double-click.
    h.frames(20);
    h.step(&json!({"click":{"handle":format!("dialog:list:{row}")}})).unwrap();
    h.frames(3);
}

/// The ends of the circle size drawn in the view, in space: from the measurement the view draws.
fn circle_ends(h: &Harness) -> Option<(f64, cad_values::Vec3, cad_values::Vec3)> {
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { result: Some(r), show, .. } => crate::dialogs::shown_circle(r, *show).map(|(_, d, a, b)| (d, a, b)),
        _ => panic!("expected a measurement result"),
    }
}

/// The one line drawn goes between where `a` and `b` are on screen.
fn assert_span_joins(h: &mut Harness, a: cad_values::Vec3, b: cad_values::Vec3, what: &str) {
    let mut at = |p: cad_values::Vec3| {
        let r = h.call("ui.at", json!({"world":[p.x, p.y, p.z]}))["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    };
    let want = [at(a), at(b)];
    let spans = painted_spans(h);
    let [span] = spans.as_slice() else { panic!("{what}: one line, not {spans:?}") };
    assert!(span.iter().zip(want).all(|(p, q)| p.distance(q) < 0.1), "{what}: {span:?}, not {want:?}");
}

/// The ⌀ or R row of a single circle draws that value on it (#37719): nothing until a row is
/// chosen, then the diameter across the picked rim or the radius from its centre, its ends exactly
/// on that rim, and nothing again once the row is clicked a second time.
#[test]
fn a_circles_diameter_or_radius_row_draws_it_on_the_picked_rim() {
    let mut h = plate_with_a_hole(true);
    // Two rims about one axis: the counterbore's at the top, the hole's at its floor.
    for (z, radius, across, half, lines) in [
        (5.0, 4.0, "⌀8.00 mm", "R4.00 mm", [("Diameter", "8.00 mm"), ("Radius", "4.00 mm"), ("Circumference", "25.13 mm")]),
        (4.0, 2.0, "⌀4.00 mm", "R2.00 mm", [("Diameter", "4.00 mm"), ("Radius", "2.00 mm"), ("Circumference", "12.57 mm")]),
    ] {
        let centre = cad_values::Vec3::new(10.0, 5.0, z);
        let items = vec![rim(&h, centre, radius)];
        measure_only(&mut h, items);
        h.call("ui.view", json!({"view":"iso"}));
        h.call("ui.view", json!({"view":"fit"}));
        let measured = result(&h).clone();
        let text = painted_text(&mut h);
        assert!(lines.iter().all(|(name, value)| has_row(&text, name, value)), "the panel's lines: {text:?}");
        assert!(crate::scenario::handle_at("measure:label").is_none() && painted_spans(&mut h).is_empty(), "nothing chosen, nothing drawn");

        choose(&mut h, "diameter");
        let (d, a, b) = circle_ends(&h).unwrap();
        assert!(
            (d - 2.0 * radius).abs() < 1e-12 && (a.dist(b) - d).abs() < 1e-12 && ((a + b) * 0.5).dist(centre) < 1e-12,
            "across the circle: {a:?} {b:?}"
        );
        assert!([a, b].iter().all(|p| (p.dist(centre) - radius).abs() < 1e-12 && (p.z - z).abs() < 1e-12), "on the rim: {a:?} {b:?}");
        assert_span_joins(&mut h, a, b, across);
        let text = painted_text(&mut h);
        assert!(text.iter().any(|s| s == across), "{text:?}");
        assert!(!text.iter().any(|s| s == "1" || s == "2" || s.starts_with("ΔX: ")), "one item: no numbers or offsets: {text:?}");

        choose(&mut h, "radius");
        let (d, a, b) = circle_ends(&h).unwrap();
        assert!(
            (d - radius).abs() < 1e-12 && a.dist(centre) < 1e-12 && (b.dist(centre) - radius).abs() < 1e-12 && (b.z - z).abs() < 1e-12,
            "{a:?} {b:?}"
        );
        assert_span_joins(&mut h, a, b, half);
        let text = painted_text(&mut h);
        assert!(text.iter().any(|s| s == half) && !text.iter().any(|s| s == across), "{text:?}");
        assert_eq!(*result(&h), measured, "showing a value measures nothing new");

        choose(&mut h, "radius");
        assert!(crate::scenario::handle_at("measure:label").is_none() && painted_spans(&mut h).is_empty(), "the row again hides it");
    }
}

/// A circle's label drags away from it and stays joined to the rim, while the ends stay on the
/// circle, from every side and close up.
#[test]
fn a_circles_label_drags_away_while_its_ends_stay_on_the_circle() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    for row in ["diameter", "radius"] {
        choose(&mut h, row);
        let (_, a, b) = circle_ends(&h).unwrap();
        let label = || crate::scenario::rect_of("measure:label").unwrap();
        let own = label();
        let from = own.left_top() + egui::vec2(6.0, 4.0);
        h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 150.0, "y1": from.y - 110.0, "steps": 6}));
        h.frames(2);
        assert!((label().min - own.min - egui::vec2(150.0, -110.0)).length() < 1.0, "{row}: the label follows the pointer");
        assert_eq!(measure_picks(&h), 1, "{row}: dragging picks nothing");
        for view in ["iso", "top", "front", "right", "bottom"] {
            h.call("ui.view", json!({"view":view}));
            assert_span_joins(&mut h, a, b, &format!("{row}, {view}"));
            let rim = h.call("ui.at", json!({"world":[b.x, b.y, b.z]}))["result"].clone();
            let rim = egui::pos2(rim[0].as_f64().unwrap() as f32, rim[1].as_f64().unwrap() as f32);
            let (leaders, end) = (painted_leaders(&mut h), label().clamp(rim));
            let [leader] = leaders.as_slice() else { panic!("{row}, {view}: one leader, not {leaders:?}") };
            assert!(
                leader[0].distance(rim) < 0.1 && leader[1].distance(end) < 0.1 && rim.distance(end) > 10.0,
                "{row}, {view}: {leader:?} joins the rim at {rim:?} to the label at {end:?}"
            );
            assert_eq!(circle_ends(&h).unwrap().1, a, "{row}, {view}: the same place on the circle");
        }
        h.call("ui.view", json!({"view":"iso"}));
        let at = label().center();
        h.call("ui.click", json!({"x": at.x, "y": at.y, "double": true}));
        h.frames(2);
        assert_eq!(label(), own, "{row}: a double-click puts the label back");
        assert!(painted_leaders(&mut h).is_empty(), "{row}: beside the rim it needs no leader");
    }
    // Close up, the rim leaves the view: the label stays in it.
    h.app.cam.distance = 5.0;
    h.frames(3);
    let view = crate::scenario::rect_of("measure:label").unwrap();
    assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)).contains_rect(view), "{view:?}");
}

/// The rows that draw a circle's size copy it in full as the panel's other rows do, which draws nothing.
/// A double-click on one draws the size once, not on and off again.
#[test]
fn a_circles_size_rows_copy_their_value_and_a_double_click_draws_it_once() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"fit"}));
    for (row, value) in [("diameter", "4 mm"), ("radius", "2 mm"), ("measure_item_0_2", "12.5663706144 mm")] {
        assert_eq!(copied(&mut h, row), [value], "{row}");
        assert!(circle_ends(&h).is_none(), "{row}: Copy draws nothing");
    }
    let at = crate::scenario::rect_of("dialog:list:diameter").unwrap();
    h.frames(20);
    h.call("ui.click", json!({"x": at.left() + 14.0, "y": at.center().y, "double": true}));
    h.frames(2);
    assert!(circle_ends(&h).is_some());
}

/// A single circle's rows keep their value with the design as any other item's do (#39287), and pressing
/// Keep shows nothing on the circle: that is the row's own click.
#[test]
fn a_circles_size_rows_keep_their_value() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    for (i, (row, value, name, mm)) in [
        ("diameter", "diameter", "Diameter 1", 4.0),
        ("radius", "radius", "Radius 1", 2.0),
        ("measure_item_0_2", "length", "Length 1", 4.0 * std::f64::consts::PI),
    ]
    .into_iter()
    .enumerate()
    {
        press(&mut h, &format!("measure:keep:{row}"));
        assert_eq!(kept_in_design(&h).last(), Some(&(name.to_owned(), value.to_owned())), "{row}: {:?}", h.app.status);
        let list = h.app.run("measurement.list", json!({})).unwrap();
        let got = list["measurements"][i]["mm"].as_f64().unwrap();
        assert!((got - mm).abs() < 1e-6, "{row}: {list}");
        assert!(circle_ends(&h).is_none(), "{row}: Keep draws nothing");
    }
    choose(&mut h, "diameter");
    assert!(circle_ends(&h).is_some());
    assert_eq!(kept_in_design(&h).len(), 3, "a row's click keeps nothing");
}

/// A circle of a placed part is drawn where the part is: the plate moved by (30, 20, 10) and turned
/// a quarter about X has its hole's top rim about (40, 15, 15), with the axis along Y.
#[test]
fn a_placed_parts_circle_is_drawn_where_the_part_is() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.set_origin_shown(false);
    let part = h.app.run("component.create", json!({"name":"Plate","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":20,"width":10,"height":5,"corner":[0,0,0],"body_name":"Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":2,"height":7,"base":[10,5,-1],"operation":"cut"})).unwrap();
    let place = json!({"occurrence":part["occurrence"],"translate":[30,20,10],"axis":[1,0,0],"angle":"90 deg","capture":true});
    h.app.run("occurrence.move", place).unwrap();
    // (10, 5, 5) turned a quarter about X is (10, -5, 5).
    let centre = cad_values::Vec3::new(40.0, 15.0, 15.0);
    let items = vec![rim(&h, centre, 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    choose(&mut h, "diameter");
    let (d, a, b) = circle_ends(&h).unwrap();
    assert!((d - 4.0).abs() < 1e-9 && ((a + b) * 0.5).dist(centre) < 1e-9, "{a:?} {b:?}");
    assert!([a, b].iter().all(|p| (p.dist(centre) - 2.0).abs() < 1e-9 && (p.y - 15.0).abs() < 1e-9), "on the moved rim: {a:?} {b:?}");
    assert_span_joins(&mut h, a, b, "placed part");
}

/// The label on a circle follows the design's unit and the dual units, as the panel does.
#[test]
fn a_circles_label_follows_the_units() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"fit"}));
    choose(&mut h, "diameter");
    open_options(&mut h);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    // 4 mm is 0.15748 in, 2 mm 0.07874 in.
    assert!(text.iter().any(|s| s == "⌀4.00 mm [0.1575 in]"), "{text:?}");
    assert!(has_row(&text, "Radius", "2.00 mm") && text.iter().any(|s| s == "0.0787 in"), "the panel has both units too: {text:?}");
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    choose(&mut h, "radius");
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s == "R0.0787 in [2.00 mm]"), "{text:?}");
}

/// Only a single whole circle offers the rows: a pair keeps its distances, with the radius chosen
/// before too, and an arc and a hole's wall are listed as before. A sketch circle is one as well.
#[test]
fn only_a_single_whole_circle_can_show_its_size_in_the_view() {
    let mut h = plate_with_a_hole(true);
    let (top, floor) = (rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 4.0), rim(&h, cad_values::Vec3::new(10.0, 5.0, 4.0), 2.0));
    measure_only(&mut h, vec![top.clone()]);
    h.call("ui.view", json!({"view":"fit"}));
    choose(&mut h, "radius");
    measure_only(&mut h, vec![top, floor]);
    assert!(circle_ends(&h).is_none());
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s == "1.00 mm") && !text.iter().any(|s| s == "R4.00 mm"), "the centres' distance: {text:?}");
    assert!(has_row(&text, "Diameter", "8.00 mm"), "a pair's items are listed as before: {text:?}");
    assert!(crate::scenario::handle_at("dialog:list:radius").is_none());

    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center":[40,0],"radius":3})).unwrap();
    let arc = h.app.run("sketch.arc.center_point", json!({"center":[60,0],"start":[63,0],"end":[60,3]})).unwrap();
    let curve = |made: &Value| vec![Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None }];
    measure_only(&mut h, curve(&arc));
    assert!(result(&h)["items"][0]["radius"].is_number() && circle_ends(&h).is_none(), "{}", result(&h));
    assert!(crate::scenario::handle_at("dialog:list:radius").is_none(), "an arc has no row to choose");
    measure_only(&mut h, curve(&circle));
    let (d, a, b) = circle_ends(&h).expect("the radius is still chosen");
    assert!((d - 3.0).abs() < 1e-12 && a.dist(cad_values::Vec3::new(40.0, 0.0, 0.0)) < 1e-12 && (a.dist(b) - 3.0).abs() < 1e-12, "{a:?} {b:?}");
}

/// The text of the tooltip that rests over `at`, a line each; none where there is no tooltip.
pub(crate) fn tooltip(h: &mut Harness, at: egui::Pos2) -> Vec<String> {
    h.step(&json!({"move":[at.x, at.y]})).unwrap();
    // Longer than the pointer has to rest.
    h.frames(45);
    let over: Vec<egui::Rect> = h.ctx.memory(|m| {
        let tips = m.areas().visible_layer_ids().into_iter().filter(|layer| layer.order == egui::Order::Tooltip);
        tips.filter_map(|layer| m.area_rect(layer.id)).collect()
    });
    assert!(over.len() <= 1, "one tooltip at a time: {over:?}");
    let Some(area) = over.first() else { return Vec::new() };
    let inside = h.shapes.iter().filter_map(|s| match &s.shape {
        egui::Shape::Text(t) if area.contains(t.pos + t.galley.size() * 0.5) => Some(t.galley.text().to_owned()),
        _ => None,
    });
    // What the tooltip covers is painted before it.
    inside.collect::<Vec<_>>().pop().map(|text| text.lines().map(str::to_owned).collect()).unwrap_or_default()
}

/// Every value in the panel is shown to the preference's decimals. Its Copy button copies the value
/// itself, and its tooltip shows the same text.
#[test]
fn every_measured_value_has_a_copy_button_and_a_tooltip_with_what_it_copies() {
    // A right triangle's hypotenuse, √2, and its corner.
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[1, 0], [0, 1], [0, 0]]})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center": [5, 0], "radius": 1.2})).unwrap();
    let circle = circle["curves"][0].as_str().unwrap().to_owned();
    let point = |x: f64, y: f64| Sel::Vertex { body: "none".into(), point: [x, y, 0.0].into() };
    let curve = |id: &str| Sel::SketchCurve { id: id.into(), sketch: None };
    for (picks, shown, copies) in [
        (vec![curve("l1")], ("Length", "1.41 mm"), vec![("measure_item_0_0", "1.4142135624 mm")]),
        (vec![curve("l2")], ("Length", "1.00 mm"), vec![("measure_item_0_0", "1 mm")]),
        (
            vec![point(1.0 / 3.0, 2.5)],
            ("X", "0.33 mm"),
            vec![("measure_item_0_0_X", "0.3333333333 mm"), ("measure_item_0_0_Y", "2.5 mm"), ("measure_item_0_0_Z", "0 mm")],
        ),
        (
            vec![curve("l1"), curve("l2")],
            ("Angle", "45.0°"),
            vec![("measure_item_0_0", "1.4142135624 mm"), ("measure_item_1_0", "1 mm"), ("distance", "0 mm"), ("angle", "45°")],
        ),
        // A line and a circle: the line to the centre, and the two ends of the range beside it.
        (
            vec![curve("l2"), curve(&circle)],
            ("Diameter", "2.40 mm"),
            vec![
                ("measure_item_1_0", "2.4 mm"),
                ("measure_item_1_1", "1.2 mm"),
                ("measure_item_1_2", "7.5398223686 mm"),
                ("center_distance", "5 mm"),
                ("distance_mm", "3.8 mm"),
            ],
        ),
    ] {
        h.app.session.selection = picks;
        h.app.start("inspect.measure");
        h.frames(4);
        let texts = painted_text(&mut h);
        assert!(has_row(&texts, shown.0, shown.1), "{shown:?}: {texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with('Δ')), "no pair here runs between two points: {texts:?}");
        let buttons: Vec<egui::Rect> = copies.iter().map(|(key, _)| crate::scenario::rect_of(&format!("measure:copy:{key}")).unwrap()).collect();
        for (i, a) in buttons.iter().enumerate() {
            assert!(buttons.iter().skip(i + 1).all(|b| !a.intersects(*b)), "no two Copy buttons overlap: {buttons:?}");
        }
        for (key, want) in copies {
            assert_eq!(copied(&mut h, key), [want], "{key}");
            let at = crate::scenario::rect_of(&format!("dialog:report:{key}")).unwrap().center();
            assert_eq!(tooltip(&mut h, at), [want], "{key}");
        }
        h.call("ui.key", json!({"key": "Escape"}));
        h.app.session.selection.clear();
    }
}

/// A list longer than the panel scrolls with everything above it, over Close, which stays.
#[test]
fn a_long_measurement_scrolls_with_the_whole_panel() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let circle = |h: &mut Harness, x: i32| {
        let made = h.app.run("sketch.circle.center", json!({"center": [x * 10, 0], "radius": 2})).unwrap();
        Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None }
    };
    h.app.session.selection = (0..20).map(|x| circle(&mut h, x)).collect();
    h.app.start("inspect.measure");
    // Until the panel has the height it keeps.
    h.frames(64);
    let kind = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { spacing, enclosed, .. } => (*spacing, *enclosed),
        _ => panic!("expected the Measure dialog"),
    };
    assert_eq!(kind(&h), (true, false), "circles selected before open in Hole spacing, which measures them");
    let last = "measure:copy:measure_item_19_0";
    let body = crate::scenario::rect_of("dialog:body:viewport").unwrap();
    assert!(crate::scenario::handle_at(last).unwrap().y > body.bottom(), "the last pick starts out of sight");
    scroll_to(&mut h, last);
    assert_eq!(crate::scenario::rect_of("dialog:body:viewport").unwrap(), body, "the panel keeps its place");
    // The mode can still be left with those picks in.
    for _ in 0..20 {
        h.call("ui.scroll", json!({"x": body.center().x, "y": body.center().y, "delta": 1000}));
        h.frames(10);
    }
    h.step(&json!({"click": {"handle": "measure:items"}})).unwrap();
    h.frames(3);
    assert_eq!(kind(&h), (false, false));
}

/// A row to choose can be reached and chosen with the keyboard, which an outline shows, and a screen
/// reader gets its second unit too.
#[test]
fn a_result_is_chosen_with_the_keyboard_and_read_out_whole() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    open_options(&mut h);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let tree = h.output.accesskit_update.clone().expect("the accessibility tree");
    let said = |want: &str| tree.nodes.iter().any(|(_, n)| n.label() == Some(want) || n.value() == Some(want));
    assert!(said("Radius 2.00 mm 0.0787 in"), "a row to choose, in both units");
    assert!(said("0.4947 in"), "the circumference, which is not to choose");

    let primary = solidcraft_theme::Tokens::get().form_primary;
    let row = || crate::scenario::rect_of("dialog:list:radius").unwrap();
    let outlined = |h: &Harness| {
        h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == row() && r.stroke.color == primary && r.stroke.width > 1.0))
    };
    assert!(!outlined(&h));
    for _ in 0..80 {
        if outlined(&h) {
            break;
        }
        h.step(&json!({"key": "Tab"})).unwrap();
    }
    assert!(outlined(&h), "Tab reaches the row");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(2);
    let (radius, ..) = circle_ends(&h).expect("the radius is drawn");
    assert!((radius - 2.0).abs() < 1e-9);
}

/// The settings for picking and units are folded, so that the results come right under the modes.
#[test]
fn the_settings_are_folded_under_options() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 0.]);
    h.frames(4);
    let settings = ["measure:dual_units", "dialog:Snap points", "dialog:Pick through bodies with Shift"];
    let shown = || settings.map(|handle| crate::scenario::handle_at(handle).is_some());
    assert_eq!(shown(), [false; 3], "folded at first");
    let top = |key: &str| crate::scenario::rect_of(key).unwrap().top();
    let folded = top("dialog:report:distance");
    open_options(&mut h);
    assert_eq!(shown(), [true; 3]);
    // Each says what it does.
    let key = crate::tool_modifiers::ModifierCombo::SHIFT.shown_label();
    let help = [tr!("measure.dual_units_help").to_owned(), tr!("pick_snap.filter_help").to_owned(), tr!("pick_snap.through_help", key = &key)];
    let row = |name: &str| crate::scenario::rect_of(&format!("dialog:row:{name}")).unwrap().left_center() + egui::vec2(20.0, 0.0);
    for (name, help) in ["Dual units", "Snap points", "Pick through bodies with Shift"].into_iter().zip(help) {
        assert_eq!(tooltip(&mut h, row(name)), [help], "{name}");
    }
    assert!(top("measure:items") < top("measure:dual_units") && top("measure:dual_units") < top("dialog:report:distance"));
    assert!(top("dialog:report:distance") > folded);
}

/// The panel has room for the name of a distance beside its value.
#[test]
fn the_name_of_a_distance_is_not_cut_short_by_its_value() {
    let mut h = Harness::new();
    h.app.preferences.language = "en".into();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[1, 0], [0, 1]]})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 1.7})).unwrap();
    let circle = circle["curves"][0].as_str().unwrap().to_owned();
    h.app.session.selection = ["l1".to_owned(), circle].map(|id| Sel::SketchCurve { id, sketch: None }).to_vec();
    h.app.start("inspect.measure");
    h.ctx = egui::Context::default();
    crate::fonts::setup_bundled_fonts(&h.ctx);
    for dual in [false, true] {
        if let Some(Kind::Measure { dual_units, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *dual_units = dual;
        }
        let mut shapes = Vec::new();
        for frame in 0..6 {
            let time = f64::from(frame + 10 * i32::from(dual)) / 60.0;
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0)));
            let mut output = h.ctx.run_ui(egui::RawInput { screen_rect, time: Some(time), ..Default::default() }, |ui| h.app.ui(ui));
            output.textures_delta.clear();
            shapes = output.shapes;
        }
        for want in ["Line to center", "0.71 mm"] {
            let whole = |s: &egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == want && !t.galley.elided);
            assert!(shapes.iter().any(whole), "{want} is shown whole, dual units: {dual}");
        }
    }
}

#[test]
fn the_distance_row_has_a_copy_button_that_copies_the_measured_value() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 0.]);
    h.frames(4);
    assert_eq!(copied(&mut h, "distance"), ["5 mm"]);
}

/// The labels in the view are as short as the panel's values, and their tooltips as whole.
#[test]
fn a_label_in_the_view_has_a_tooltip_with_the_measured_value() {
    let mut h = vertex_measurement([0., 0., 0.], [-1.0 / 3.0, 4., -12.]);
    h.frames(4);
    let whole = copied(&mut h, "distance");
    assert!(whole[0].starts_with("12.6535"), "{whole:?}");
    for (label, want) in [("measure:label", whole[0].as_str()), ("measure:label:x", "0.3333333333 mm"), ("measure:label:y", "4 mm")] {
        let at = crate::scenario::rect_of(label).unwrap_or_else(|| panic!("{label} is drawn")).center();
        assert_eq!(tooltip(&mut h, at), [want], "{label}");
    }
}

/// With the pointer on an offset's row, the view draws that offset alone.
#[test]
fn hovering_an_offset_row_draws_only_that_offset() {
    for dual in [false, true] {
        let mut h = vertex_measurement([0., 0., 0.], [3., 4., 12.]);
        if let Some(Kind::Measure { dual_units, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *dual_units = dual;
        }
        h.frames(4);
        let drawn = || ["x", "y", "z"].map(|axis| crate::scenario::rect_of(&format!("measure:label:{axis}")).is_some());
        assert_eq!(drawn(), [true; 3]);
        let row = "dialog:report:ΔY";
        let at = crate::scenario::rect_of(row).unwrap().center();
        h.call("ui.move", json!({"x": at.x, "y": at.y}));
        h.frames(3);
        assert_eq!(drawn(), [false, true, false], "dual units: {dual}");
        h.call("ui.move", json!({"x": 5, "y": 5}));
        h.frames(3);
        assert_eq!(drawn(), [true; 3]);
    }
}

/// STL outlines are real distances even though they are not B-rep operands.
#[test]
fn measure_imported_stl_edges_and_vertices_from_viewport_clicks() {
    let _turn = crate::dialogs_save_mesh::tests::SlicerTurn::take();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    let path = h.dir.join("measure.stl");
    h.app.run("solid.box", json!({"length":20,"width":30,"height":10})).unwrap();
    h.app.run("file.save_mesh", json!({"path":path})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    let imported = h.app.run("file.insert_mesh", json!({"path":path})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.copy", json!({"component":imported["component"],"translate":[40,0,0]})).unwrap();
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(4);

    // Off the edges' middles (z = 5): a click there picks the woken middle point (#5912).
    for offset in [0., 40.] {
        h.app.start("inspect.measure");
        h.step(&json!({"click":{"world":[offset + 20.,0,3]}})).unwrap();
        assert!(
            matches!(h.app.dialog.as_ref().unwrap().inputs[0].items.as_slice(), [Sel::Edge { .. }]),
            "must select the outline, not the whole STL face"
        );
        assert_eq!(result(&h)["items"][0]["type"], "edge");
        assert!((result(&h)["items"][0]["length_mm"].as_f64().unwrap() - 10.).abs() < 1e-6);
        let texts = painted_text(&mut h);
        assert!(texts.iter().any(|text| text == "10.00 mm"), "{texts:?}");
        h.step(&json!({"click":{"world":[offset,0,3]}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.iter().all(|s| matches!(s, Sel::Edge { .. })));
        assert!((result(&h)["distance_mm"].as_f64().unwrap() - 20.).abs() < 1e-6);
        assert!(result(&h)["angle_deg"].as_f64().unwrap().abs() < 1e-6);
        h.call("ui.key", json!({"key":"Escape"}));
        h.app.session.selection.clear();
        h.app.start("inspect.measure");
        for x in [offset, offset + 20.] {
            h.step(&json!({"click":{"world":[x,0,10]}})).unwrap();
        }
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.iter().all(|s| matches!(s, Sel::Vertex { .. })));
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
        assert!((result(&h)["distance_mm"].as_f64().unwrap() - 20.).abs() < 1e-6);
        h.call("ui.key", json!({"key":"Escape"}));
        h.app.session.selection.clear();
    }
}

/// The Measure tool lists a face's perimeter after its area, and the outer and inner lengths when
/// the face has a hole (#12048).
#[test]
fn measure_lists_a_faces_perimeter_after_its_area() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 5, "height": 12, "base": [30, 20, -1], "operation": "cut"})).unwrap();
    let rows = |h: &mut Harness, point: [f64; 3]| {
        let r = h.app.session.execute("inspect.measure", &json!({"items":[{"type":"face","body":"Plate","point":point}]})).unwrap();
        lines(h, &r["items"][0], false)
    };
    let holed = rows(&mut h, [5., 5., 10.]);
    let circle = crate::prefs::show_mm(&h.app, std::f64::consts::TAU * 5.0, 1);
    let total = crate::prefs::show_mm(&h.app, 200.0 + std::f64::consts::TAU * 5.0, 1);
    let outer = crate::prefs::show_mm(&h.app, 200.0, 1);
    assert!(holed[0].starts_with("Area  "), "{holed:?}");
    assert_eq!(holed[1..], [format!("Perimeter  {total}"), format!("Outer perimeter  {outer}"), format!("Inner perimeter  {circle}")], "{holed:?}");
    let plain = rows(&mut h, [5., 0., 5.]);
    assert_eq!(plain.len(), 2, "a face with no hole has one perimeter row: {plain:?}");
    assert!(plain[1].starts_with("Perimeter  "), "{plain:?}");
}

/// #37691: a flat face's second moments of area are folded away at first; opened, they show with the
/// centroid and the axes. A round face has none.
#[test]
fn measure_folds_a_flat_faces_second_moments_of_area() {
    const HEADER: &str = "dialog:section:Second moments of area";
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Plate"})).unwrap();
    h.app.run("solid.hole", json!({"position": [10, 5, 5], "diameter": 4})).unwrap();
    let face = |h: &Harness, x: f64, y: f64, z: f64| {
        let point = cad_values::Vec3::new(x, y, z);
        let st = crate::open_meshing::session_world(&h.app.session);
        let index = solidcraft_engine::doc::appearance::face_index_at(st.body("Plate").unwrap(), point).unwrap();
        Sel::Face { body: "Plate".into(), index, point }
    };
    h.app.session.selection = vec![face(&h, 3.0, 3.0, 5.0)];
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    assert!(!painted_text(&mut h).iter().any(|s| s.contains("mm⁴")), "folded at first");
    h.step(&json!({"click": {"handle": HEADER}})).unwrap();
    h.frames(3);
    let mut text = painted_text(&mut h);
    // Below the Snap points rows the opened section is longer than the window: its end scrolls in.
    let body = crate::scenario::rect_of("dialog:body:viewport").unwrap().center();
    h.call("ui.scroll", json!({"x":body.x,"y":body.y,"delta":-1000}));
    h.frames(12);
    text.extend(painted_text(&mut h));
    for want in ["1654.10 mm⁴", "6654.10 mm⁴", "0.00 mm⁴", "Centroid X", "10.00 mm", "1.000, 0.000, 0.000"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    let wall = face(&h, 12.0, 5.0, 2.5);
    let mut d = h.app.dialog.take().unwrap();
    d.inputs[0].items = vec![wall];
    h.app.dialog = Some(d);
    h.frames(3);
    assert!(crate::scenario::rect_of(HEADER).is_none(), "a hole's wall isn't flat");
}

/// Snap points (#5912): hovering each hole's rim wakes its centre, and clicking the
/// centres measures centre to centre: 30 mm between Ø6 and Ø8 holes at x = 15 and x = 45.
#[test]
fn measure_takes_woken_hole_centres() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("inspect.measure");
    for (rim, centre) in [([18, 20, 10], [15, 20, 10]), ([49, 20, 10], [45, 20, 10])] {
        h.step(&json!({ "move": { "world": rim } })).unwrap();
        h.step(&json!({ "click": { "world": centre } })).unwrap();
    }
    let picked: Vec<Sel> = h.app.dialog.as_ref().unwrap().inputs.iter().flat_map(|i| i.items.clone()).collect();
    assert!(matches!(picked.as_slice(), [Sel::Vertex { .. }, Sel::Vertex { .. }]), "{picked:?}");
    assert!((result(&h)["distance_mm"].as_f64().unwrap() - 30.0).abs() < 1e-6, "{}", result(&h));
}

/// A sphere's woken centre lies inside its own face: it is picked through that face.
#[test]
fn measure_takes_a_spheres_woken_centre_through_its_face() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.sphere", json!({"center": [30, 30, 30], "radius": 10})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("inspect.measure");
    h.step(&json!({ "move": { "world": [35.774, 35.774, 35.774] } })).unwrap();
    let centre = cad_values::Vec3::new(30.0, 30.0, 30.0);
    assert!(
        h.app.viewport.woken.points.iter().any(|p| p.at.dist(centre) < 1e-6),
        "hover {:?} woken {:?}",
        h.app.viewport.hover,
        h.app.viewport.woken
    );
    h.step(&json!({ "click": { "world": [30, 30, 30] } })).unwrap();
    let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(picked.as_slice(), [Sel::Vertex { point, .. }] if point.dist(centre) < 1e-6), "{picked:?}");
}

/// A woken centre doesn't take a click on its own rim: zoomed out, a Ø6 hole's centre is
/// within a woken point's reach of the rim, and a click on the rim still measures the rim.
#[test]
fn a_click_on_a_small_rim_measures_the_rim_not_its_woken_centre() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.cam.distance = 400.0;
    h.settle();
    h.app.start("inspect.measure");
    // On the rim at -55 degrees: away from the two vertices the kernel splits the circle at.
    h.step(&json!({ "move": { "world": [16.72073, 17.54254, 10] } })).unwrap();
    assert!(!h.app.viewport.woken.points.is_empty(), "the rim wakes its centre: hover {:?}, woken {:?}", h.app.viewport.hover, h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [16.72073, 17.54254, 10] } })).unwrap();
    let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(picked.as_slice(), [Sel::Edge { .. }]), "{picked:?}");
}

/// In a sketch, hovering a line wakes its middle, and a click there takes the middle, not the
/// line it lies on (#5912).
#[test]
fn measure_takes_a_sketch_lines_woken_middle() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [40, 10]]})).unwrap();
    h.app.cam.distance = 120.0;
    h.settle();
    h.app.start("inspect.measure");
    h.step(&json!({ "move": { "sketch": [10, 2.5] } })).unwrap();
    let middle = cad_values::Vec3::new(20.0, 5.0, 0.0);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(middle) < 1e-9), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "sketch": [20, 5] } })).unwrap();
    let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert!(matches!(picked.as_slice(), [Sel::Vertex { point, .. }] if point.dist(middle) < 1e-9), "{picked:?}");
}

#[test]
fn dual_measure_converts_original_lengths_and_area_without_changing_document_units() {
    let mut h = Harness::new();
    let measured = |h: &Harness, v: f64, power: i32, dual: bool| crate::measured::Measured::mm_dual(&h.app, v, power, dual).shown;
    for (unit, primary, dual) in [
        ("mm", "6.50 mm", "6.50 mm [0.2559 in]"),
        ("in", "0.2559 in", "0.2559 in [6.50 mm]"),
        ("cm", "0.65 cm", "0.65 cm [0.2559 in]"),
        ("m", "0.01 m", "0.01 m [0.2559 in]"),
        ("ft", "0.02 ft", "0.02 ft [6.50 mm]"),
    ] {
        h.app.run("document.units", json!({"units":unit})).unwrap();
        assert_eq!(measured(&h, 6.5, 1, false), primary);
        assert_eq!(measured(&h, 6.5, 1, true), dual);
        assert_eq!(h.app.session.doc.units, unit);
    }
    h.app.run("document.units", json!({"units":"mm"})).unwrap();
    assert_eq!(measured(&h, 645.16, 2, true), "645.16 mm² [1.000 in²]");
    assert_eq!(measured(&h, 16387.064, 3, true), "16387.06 mm³ [1.000 in³]");
    let face = lines(&h, &json!({"type":"face", "area_mm2":645.16, "perimeter_mm":101.6}), true);
    assert_eq!(face, ["Area  645.16 mm² [1.000 in²]", "Perimeter  101.60 mm [4.000 in]"]);
    let round = lines(&h, &json!({"type":"edge", "diameter":6.5, "radius":3.25, "circumference":20.42}), true);
    assert_eq!(round[0], "Diameter  6.50 mm [0.2559 in]");
}

#[test]
fn dual_measure_toggle_updates_panel_and_viewport_and_can_be_turned_off() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 12.]);
    h.app.preferences.length_decimals = 2;
    let units = h.app.session.doc.units.clone();
    let before = result(&h).clone();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { dual_units: false, .. }));
    open_options(&mut h);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("13.00 mm [0.5118 in]")), "viewport: {text:?}");
    assert!(text.iter().any(|s| s == "13.00 mm"), "panel primary column: {text:?}");
    assert!(text.iter().any(|s| s == "0.5118 in"), "panel secondary column: {text:?}");
    assert!(crate::scenario::rect_of("dialog:report:distance:secondary").is_some(), "the second unit has its place under the first");
    assert_eq!(h.app.session.doc.units, units);
    assert_eq!(*result(&h), before);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:report:distance:secondary").is_none());
    assert!(!painted_text(&mut h).iter().any(|s| s.contains("0.5118")));
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    dual_measure_evidence(&mut h, "dual-measure-distance.png");
}

/// Optional full-size UI evidence from the same rendered controls exercised by the test.
fn dual_measure_evidence(h: &mut Harness, name: &str) {
    let Ok(dir) = std::env::var("SOLIDCRAFT_DUAL_MEASURE_EVIDENCE") else { return };
    h.ctx = egui::Context::default();
    crate::fonts::setup_bundled_fonts(&h.ctx);
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280., 720.));
    let mut textures = std::collections::HashMap::new();
    for frame in 0..6 {
        let mut output =
            h.ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.), ..Default::default() }, |ui| h.app.ui(ui));
        crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if frame == 5 {
            let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            std::fs::create_dir_all(&dir).unwrap();
            image.save(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }
}

#[test]
fn dual_measure_shows_a_selected_edges_length_in_both_units() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.run("solid.box", json!({"length":6.5,"width":10,"height":5,"body_name":"Box"})).unwrap();
    let point = cad_values::Vec3::new(3.25, 0., 0.);
    let index = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mesh = st.body("Box").unwrap().mesh();
        mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
    };
    h.app.session.selection = vec![Sel::Edge { body: "Box".into(), index, point }];
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"fit"}));
    open_options(&mut h);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    assert!(has_row(&text, "Length", "6.50 mm") && text.iter().any(|s| s == "0.2559 in"), "{text:?}");
    dual_measure_evidence(&mut h, "dual-measure-edge.png");
}

/// The design changes under an open Measure (a parameter edited in its window, by a script or an
/// agent): the same picks are measured again, as the quick readout does, not shown as they were.
#[test]
fn measure_follows_a_design_change_under_the_same_picks() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name":"len","expression":"30 mm"})).unwrap();
    h.app.run("solid.box", json!({"length":"len","width":10,"height":5,"body_name":"Box"})).unwrap();
    let point = cad_values::Vec3::new(15., 0., 0.);
    let index = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mesh = st.body("Box").unwrap().mesh();
        mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
    };
    h.app.session.selection = vec![Sel::Edge { body: "Box".into(), index, point }];
    h.app.start("inspect.measure");
    h.frames(2);
    let length = |h: &Harness| result(h)["items"][0]["length_mm"].as_f64();
    assert!(length(&h).is_some_and(|l| (l - 30.0).abs() < 1e-9), "{}", result(&h));
    h.app.run("parameters.change", json!({"name":"len","expression":"50 mm"})).unwrap();
    h.frames(2);
    let picks = h.app.dialog.as_ref().expect("Measure stays open").inputs[0].items.clone();
    assert_eq!(*result(&h), h.app.session.measure_items(&picks), "the design as it is now");
    assert!(length(&h).is_some_and(|l| (l - 50.0).abs() < 1e-9), "{}", result(&h));
}

/// A 400 × 40 × 5 panel with 3 mm holes at x = 22.5, 111.25, 200 and 377.5 on y = 20: three at
/// a pitch of 88.75 and one 177.5 further on, where a hole is left out. Measure is open on it.
fn panel_with_a_row_of_holes() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":400,"width":40,"height":5,"corner":[0,0,0],"body_name":"Panel"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Holes"})).unwrap();
    for x in [22.5, 111.25, 200.0, 377.5] {
        h.app.run("sketch.circle.center", json!({"center":[x, 20],"diameter":3})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance":5,"operation":"cut"})).unwrap();
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h
}

/// The wall of the panel's hole at `x`, as a click on it picks it.
fn hole_wall(h: &Harness, x: f64) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let mesh = st.body("Panel").unwrap().mesh();
    let on_wall = |p: &cad_values::Vec3| ((p.x - x).det_hypot(p.y - 20.0) - 1.5).abs() < 1e-3;
    let index =
        mesh.triangles.iter().zip(&mesh.tri_face).find_map(|(tri, face)| mesh.tri(tri)?.iter().all(on_wall).then_some(*face as usize)).unwrap();
    Sel::Face { body: "Panel".into(), index, point: cad_values::Vec3::new(x + 1.5, 20.0, 2.5) }
}

fn pick_hole(h: &mut Harness, x: f64) {
    let sel = hole_wall(h, x);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, sel);
    h.app.dialog = Some(d);
}

fn measure_picks(h: &Harness) -> usize {
    h.app.dialog.as_ref().unwrap().inputs[0].items.len()
}

/// Two straight runs joined by a quarter circle of radius 10 mm.
fn open_path() -> (Harness, Vec<Sel>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.preferences.quick_measure = false;
    h.app.preferences.length_decimals = 2;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let mut path = Vec::new();
    for (command, params) in [
        ("sketch.line", json!({"points":[[-30,-10],[0,-10]]})),
        ("sketch.arc.center_point", json!({"center":[0,0],"start":[0,-10],"sweep":90})),
        ("sketch.line", json!({"points":[[10,0],[10,20]]})),
    ] {
        let made = h.app.run(command, params).unwrap();
        path.push(Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None });
    }
    h.app.cam.distance = 120.0;
    h.settle();
    (h, path)
}

#[test]
fn measure_shift_click_extends_an_open_path_but_a_plain_third_click_starts_over() {
    let (mut h, path) = open_path();
    h.app.session.selection = path[..2].to_vec();
    h.app.start("inspect.measure");
    h.frames(3);
    let pair = result(&h).clone();
    assert_eq!(pair["items"].as_array().unwrap().len(), 2);
    // Two curves add up too, beside the distance between them.
    assert!((pair["total_length_mm"].as_f64().unwrap() - (30.0 + 5.0 * std::f64::consts::PI)).abs() < 1e-6, "{pair}");
    // Away from the endpoints and the midpoint, so this takes the line itself.
    h.step(&json!({"click":{"sketch":[10,5]},"shift":true})).unwrap();
    h.frames(3);
    assert_eq!(measure_picks(&h), 3);
    let text = painted_text(&mut h);
    for want in ["Total length (3 edges)", "65.71 mm"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    assert!(crate::scenario::handle_at("measure:copy:total_length").is_some());
    h.frames(3);
    h.step(&json!({"click":{"sketch":[10,5]}})).unwrap();
    h.frames(3);
    assert_eq!(result(&h), &pair);
    h.step(&json!({"click":{"sketch":[10,5]}})).unwrap();
    h.frames(3);
    assert_eq!(measure_picks(&h), 1);
    assert!((result(&h)["items"][0]["length_mm"].as_f64().unwrap() - 20.0).abs() < 1e-6);
}

#[test]
fn measure_shift_pick_through_select_other_extends_the_path() {
    let (mut h, path) = open_path();
    // Select Other identifies the picked curve by both its sketch and its local ID.
    let Sel::SketchCurve { id, .. } = &path[2] else { panic!("{path:?}") };
    let third = Sel::ExternalSketchCurve { sketch: h.app.session.active_sketch.unwrap(), id: id.clone() };
    h.app.session.selection = path[..2].to_vec();
    h.app.start("inspect.measure");
    h.frames(3);
    h.step(&json!({"hold":{"sketch":[10,5]}})).unwrap();
    let rows = crate::select_other::describe(&h.app)["rows"].clone();
    let i = rows.as_array().unwrap().iter().position(|row| row["sel"] == json!(third)).unwrap_or_else(|| panic!("{rows}"));
    h.step(&json!({"click":{"handle":format!("select_other:{i}")},"shift":true})).unwrap();
    h.frames(3);
    let items = &h.app.dialog.as_ref().unwrap().inputs[0].items;
    assert_eq!(items[..2], path[..2]);
    assert_eq!(items[2..], [third]);
    assert!((result(&h)["total_length_mm"].as_f64().unwrap() - (50.0 + 5.0 * std::f64::consts::PI)).abs() < 1e-6);
}

#[test]
fn measure_shift_pick_at_the_limit_keeps_all_64_curves_and_their_total() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let points: Vec<_> = (0..=65).map(|x| [x, 0]).collect();
    let made = h.app.run("sketch.line", json!({"points":points,"infer":false})).unwrap();
    let mut path: Vec<_> =
        made["curves"].as_array().unwrap().iter().map(|id| Sel::SketchCurve { id: id.as_str().unwrap().into(), sketch: None }).collect();
    let extra = path.pop().unwrap();
    assert_eq!(path.len(), 64);
    h.app.session.selection = path.clone();
    h.app.start("inspect.measure");
    h.frames(3);
    let before = result(&h).clone();
    assert!((before["total_length_mm"].as_f64().unwrap() - 64.0).abs() < 1e-6);
    let mut d = h.app.dialog.take().unwrap();
    d.pick_with_add(&h.app.session, extra, true);
    h.app.dialog = Some(d);
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, path);
    assert_eq!(result(&h), &before);
    assert!(d.error.as_deref().is_some_and(|message| message.contains("64")));
    // A pick already in the list can still be removed at the limit.
    let mut d = h.app.dialog.take().unwrap();
    d.pick_with_add(&h.app.session, path[0].clone(), true);
    assert!(d.error.is_none());
    h.app.dialog = Some(d);
    h.frames(3);
    assert_eq!(measure_picks(&h), 63);
    assert!((result(&h)["total_length_mm"].as_f64().unwrap() - 63.0).abs() < 1e-6);
}

#[test]
fn measure_connected_semicircles_give_length_and_separate_arcs_keep_spacing() {
    for last in [40, 60] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.length_decimals = 2;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let mut arcs = Vec::new();
        for x in [0, 20, last] {
            let made = h.app.run("sketch.arc.center_point", json!({"center":[x,0],"start":[x-10,0],"sweep":180})).unwrap();
            arcs.push(Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None });
        }
        let spacing = h.app.session.measure_items(&arcs);
        assert!(spacing["spacing"].is_object(), "{spacing}");
        h.app.session.selection = arcs;
        h.app.start("inspect.measure");
        h.frames(3);
        if last == 60 {
            assert_eq!(result(&h)["spacing"], spacing["spacing"]);
            continue;
        }
        // Three semicircles of radius 10 mm, although their centres also form a row.
        assert!((result(&h)["total_length_mm"].as_f64().unwrap() - 30.0 * std::f64::consts::PI).abs() < 1e-6);
        let text = painted_text(&mut h);
        assert!(text.iter().any(|s| s == "94.25 mm"), "{text:?}");
        assert!(!text.iter().any(|s| s == "ROW OF 3"), "{text:?}");
        assert!(crate::scenario::handle_at("measure:copy:total_length").is_some());
        h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
        h.frames(3);
        assert_eq!(result(&h)["spacing"], spacing["spacing"]);
    }
}

#[test]
fn measure_totals_preselected_curves_and_recomputes_after_removing_a_spline() {
    let (mut h, mut path) = open_path();
    let made = h.app.run("sketch.spline.fit_point", json!({"points":[[10,20],[20,25],[30,20]]})).unwrap();
    h.settle();
    let spline = Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None };
    let length = h.app.session.measure_items(std::slice::from_ref(&spline))["items"][0]["length_mm"].as_f64().unwrap();
    assert!(length > 20.0);
    path.push(spline.clone());
    h.app.session.selection = path;
    h.app.start("inspect.measure");
    h.frames(3);
    let three = 50.0 + 5.0 * std::f64::consts::PI;
    assert!((result(&h)["total_length_mm"].as_f64().unwrap() - (three + length)).abs() < 1e-6);
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, spline);
    h.app.dialog = Some(d);
    h.frames(3);
    assert_eq!(measure_picks(&h), 3);
    assert!((result(&h)["total_length_mm"].as_f64().unwrap() - three).abs() < 1e-6);
    // Switching the question with the very same picks must not reuse the previous answer.
    for option in ["measure:enclosed", "measure:spacing"] {
        h.step(&json!({"click":{"handle":option}})).unwrap();
        h.frames(3);
        assert!(result(&h)["error"].is_string(), "{option}: {}", result(&h));
        h.step(&json!({"click":{"handle":"measure:items"}})).unwrap();
        h.frames(3);
        assert!((result(&h)["total_length_mm"].as_f64().unwrap() - three).abs() < 1e-6);
    }
}

/// Measure's Hole spacing mode (#10170): without it, a third pick starts over as it
/// always did; on, round picks add up and the panel lists the gaps in order along the row, the
/// span and whether the spacing is even, with each gap labelled in the view.
#[test]
fn measure_spacing_option_lists_the_gaps_of_a_row_of_holes() {
    let mut h = panel_with_a_row_of_holes();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { spacing: false, .. }), "the option starts off");
    for x in [22.5, 111.25] {
        pick_hole(&mut h, x);
    }
    let text = painted_text(&mut h);
    assert!((result(&h)["center_distance"].as_f64().unwrap() - 88.75).abs() < 1e-9, "{}", result(&h));
    assert!(result(&h).get("spacing").is_none() && !text.iter().any(|s| s.contains("Even spacing")), "{text:?}");
    pick_hole(&mut h, 200.0);
    assert_eq!(measure_picks(&h), 1, "off, a third pick starts over from itself");

    h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
    h.frames(3);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { spacing: true, .. }));
    for x in [22.5, 111.25] {
        pick_hole(&mut h, x);
    }
    assert_eq!(measure_picks(&h), 3, "on, the picks add up");
    // The panel measures the new picks in one frame and the view draws them in the next.
    h.frames(2);
    let text = painted_text(&mut h);
    let sp = result(&h)["spacing"].clone();
    assert_eq!((&sp["pattern"], &sp["even"]), (&json!("line"), &json!(true)), "{sp}");
    // Picked 200, 22.5, 111.25: items 1, 2, 3. The row runs from the end picked first: 1, 3, 2.
    assert!(text.iter().any(|s| s == "ROW OF 3"), "{text:?}");
    for (name, value) in [("Spacing 1–3", "88.75 mm"), ("Spacing 3–2", "88.75 mm"), ("Span", "177.50 mm"), ("Even spacing", "88.75 mm")] {
        assert!(has_row(&text, name, value), "{name} {value}: {text:?}");
    }
    assert!(text.windows(2).any(|row| row[0].starts_with("3  ") && row[1] == "⌀ 3.00 mm"), "the third pick by its number: {text:?}");
    assert_eq!(text.iter().filter(|s| *s == "88.75 mm").count(), 5, "three rows, and each gap labelled in the view: {text:?}");
    for handle in ["measure:gap:1", "measure:gap:2", "measure:item:1", "measure:item:2", "measure:item:3"] {
        assert!(crate::scenario::handle_at(handle).is_some(), "{handle}");
    }
    assert!(crate::scenario::handle_at("measure:gap:3").is_none() && crate::scenario::handle_at("measure:label").is_none());
    spacing_evidence(&mut h, "measure-spacing-even-row.png");

    // The hole left out: its gap is the one that differs.
    pick_hole(&mut h, 377.5);
    h.frames(2);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s == "ROW OF 4"), "{text:?}");
    for (name, value) in [("Spacing 1–4 (differs)", "177.50 mm"), ("Span", "355.00 mm"), ("Uneven spacing, most common", "88.75 mm")] {
        assert!(has_row(&text, name, value), "{name} {value}: {text:?}");
    }
    assert!(text.iter().any(|s| s == "177.50 mm") && crate::scenario::handle_at("measure:gap:3").is_some(), "{text:?}");
    spacing_evidence(&mut h, "measure-spacing-hole-left-out.png");

    // A gap's label drags away from the part, as a distance's does.
    let own = crate::scenario::rect_of("measure:gap:1").unwrap();
    let from = own.left_top() + egui::vec2(6.0, 4.0);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 40.0, "y1": from.y - 60.0, "steps": 6}));
    painted_text(&mut h);
    let moved = crate::scenario::rect_of("measure:gap:1").unwrap().min - own.min;
    assert!((moved - egui::vec2(40.0, -60.0)).length() < 1.0, "the gap's label follows the pointer: {moved:?}");
    assert_eq!(measure_picks(&h), 4, "dragging a label picks nothing");

    // Something that is not round among them is said, not measured.
    let top = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mesh = st.body("Panel").unwrap().mesh();
        let index = mesh
            .triangles
            .iter()
            .zip(&mesh.tri_face)
            .find_map(|(tri, f)| mesh.tri(tri)?.iter().all(|p| (p.z - 5.0).abs() < 1e-6).then_some(*f as usize));
        Sel::Face { body: "Panel".into(), index: index.unwrap(), point: cad_values::Vec3::new(300.0, 20.0, 5.0) }
    };
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, top);
    h.app.dialog = Some(d);
    h.frames(2);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("three or more round edges or holes")), "{text:?}");
    assert!(crate::scenario::handle_at("measure:gap:1").is_none(), "nothing measured, nothing drawn");

    // Back to one or two, the next pick starts over.
    h.step(&json!({"click":{"handle":"measure:items"}})).unwrap();
    h.frames(3);
    pick_hole(&mut h, 22.5);
    assert_eq!(measure_picks(&h), 1);
}

/// Optional full-size evidence of the spacing measurement's panel and view labels.
fn spacing_evidence(h: &mut Harness, name: &str) {
    let Ok(dir) = std::env::var("SOLIDCRAFT_MEASURE_SPACING_EVIDENCE") else { return };
    let ctx = egui::Context::default();
    crate::fonts::setup_bundled_fonts(&ctx);
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.));
    let mut textures = std::collections::HashMap::new();
    for frame in 0..6 {
        let mut output =
            ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(frame as f64 / 60.), ..Default::default() }, |ui| h.app.ui(ui));
        crate::ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if frame == 5 {
            let image = crate::ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            std::fs::create_dir_all(&dir).unwrap();
            image.save(std::path::Path::new(&dir).join(name)).unwrap();
        }
    }
}

/// The design of #39287 with Measure open on it: a plate 60 × 40 × 10 with a ⌀10 hole at [20, 20],
/// a ⌀9.8 pin in the hole and a stop 0.3 mm from the plate's side.
fn plate_pin_and_stop() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 3;
    h.app.set_origin_shown(false);
    for (id, params) in [
        ("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate", "name": "Plate"})),
        ("solid.cylinder", json!({"diameter": 10, "height": 10, "base": [20, 20, 0], "operation": "cut", "targets": ["Plate"], "name": "Hole"})),
        ("solid.cylinder", json!({"diameter": 9.8, "height": 20, "base": [20, 20, -5], "operation": "new_body", "body_name": "Pin", "name": "Pin"})),
        (
            "solid.box",
            json!({"corner": [60.3, 0, 0], "length": 10, "width": 40, "height": 10, "operation": "new_body", "body_name": "Stop", "name": "Stop"}),
        ),
    ] {
        h.app.run(id, params).unwrap();
    }
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.view", json!({"view": "fit"}));
    h
}

/// The issue's three measurements, kept by the command.
fn keep_the_three(h: &mut Harness) {
    let face = |body: &str, at: [f64; 3]| json!({"type": "face", "body": body, "at": at});
    for (name, value, items) in [
        ("Pin gap", "distance", json!([face("Pin", [24.9, 20.0, 5.0]), face("Plate", [25.0, 20.0, 5.0])])),
        ("Stop gap", "distance", json!([face("Plate", [60.0, 20.0, 5.0]), face("Stop", [60.3, 20.0, 5.0])])),
        ("Pin diameter", "diameter", json!([face("Pin", [24.9, 20.0, 5.0])])),
    ] {
        h.app.run("measurement.add", json!({"name": name, "value": value, "items": items})).unwrap();
    }
    crate::kept_measurements::settle(h);
}

fn pick(h: &mut Harness, sel: Sel) {
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, sel);
    h.app.dialog = Some(d);
    // The form rolls to its buttons.
    h.frames(30);
}

/// Pick the face of `body` that `at` is on.
fn pick_face(h: &mut Harness, body: &str, at: [f64; 3]) {
    let point = cad_values::Vec3::from(at);
    let index = {
        let st = crate::open_meshing::session_world(&h.app.session);
        solidcraft_engine::doc::appearance::face_index_at(st.body(body).unwrap(), point).unwrap()
    };
    pick(h, Sel::Face { body: body.into(), index, point });
}

#[track_caller]
fn press(h: &mut Harness, handle: &str) {
    // Below the Snap points rows the last results are out of view: scroll there, as a user does.
    let body = crate::scenario::rect_of("dialog:body:viewport").expect("the window's fields");
    if handle.starts_with("measure:keep:")
        && let Some(at) = crate::scenario::handle_at(handle).filter(|at| !body.contains(*at))
    {
        h.call("ui.scroll", json!({"x": body.center().x, "y": body.center().y, "delta": body.center().y - at.y}));
        h.frames(30);
    }
    if let Err(e) = h.step(&json!({"click": {"handle": handle}})) {
        panic!("{handle}: {e}");
    }
    // Two presses in a row are two clicks, not a double-click.
    h.frames(30);
}

/// Unfold the panel's Options.
fn open_options(h: &mut Harness) {
    h.step(&json!({"click": {"handle": "dialog:section:Options"}})).unwrap();
    h.frames(30);
}

/// Turn the wheel over the panel until `handle` is in the part that shows.
#[track_caller]
fn scroll_to(h: &mut Harness, handle: &str) {
    let body = crate::scenario::rect_of("dialog:body:viewport").unwrap();
    h.step(&json!({"move": [body.center().x, body.center().y]})).unwrap();
    let inside = body.shrink(24.0).y_range();
    for _ in 0..40 {
        let y = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("{handle} is in the panel")).y;
        if inside.contains(y) {
            return;
        }
        let delta = egui::vec2(0.0, if y > inside.max { -1.0 } else { 1.0 });
        h.frame_with(vec![egui::Event::MouseWheel {
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Line,
            delta,
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
        }]);
        h.frames(15);
    }
    panic!("{handle} does not come into view");
}

/// The kept measurements as the design has them: each one's name and what it measures.
fn kept_in_design(h: &Harness) -> Vec<(String, String)> {
    h.app.session.doc.measurements.iter().map(|m| (m.name.clone(), m.value.clone())).collect()
}

#[track_caller]
fn assert_painted(h: &mut Harness, wanted: &[&str], unwanted: &[&str]) {
    let text = painted_text(h);
    for want in wanted {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    for not in unwanted {
        assert!(!text.iter().any(|s| s.contains(not)), "{not}: {text:?}");
    }
}

/// Keep saves what its row shows (#39287): each value of the items picked, and of the pair.
#[test]
fn keep_saves_the_value_of_its_row_with_the_design() {
    let mut h = plate_pin_and_stop();
    pick_face(&mut h, "Pin", [24.9, 20.0, 5.0]);
    pick_face(&mut h, "Plate", [25.0, 20.0, 5.0]);
    let r = result(&h).clone();
    let undo = h.app.session.undo.len();
    let rows = [
        ("measure_item_0_0", "diameter", "Diameter 1", &r["items"][0]["diameter"]),
        ("measure_item_0_1", "radius", "Radius 1", &r["items"][0]["radius"]),
        ("measure_item_1_0", "diameter", "Diameter 2", &r["items"][1]["diameter"]),
        ("measure_item_1_3", "area", "Area 1", &r["items"][1]["area_mm2"]),
        ("center_distance", "center_distance", "Centre distance 1", &r["center_distance"]),
        ("distance_mm", "distance", "Distance 1", &r["distance_mm"]),
        ("max", "max_distance", "Farthest distance 1", &r["max"]),
    ];
    for (i, (row, value, name, number)) in rows.into_iter().enumerate() {
        let handle = format!("measure:keep:{row}");
        scroll_to(&mut h, &handle);
        press(&mut h, &handle);
        assert_eq!(kept_in_design(&h).last(), Some(&(name.to_owned(), value.to_owned())), "{row}: {:?}", h.app.status);
        assert_eq!(h.app.session.undo.len(), undo + i + 1, "one undo step each");
        let list = h.app.run("measurement.list", json!({})).unwrap();
        let kept = &list["measurements"][i];
        let got = kept["mm"].as_f64().or_else(|| kept["mm2"].as_f64()).unwrap();
        assert!((got - number.as_f64().unwrap()).abs() < 1e-6, "{row}: {kept}, not {number}");
    }
    assert!(h.app.status.as_ref().is_some_and(|(text, ..)| text == "Kept as Farthest distance 1"), "{:?}", h.app.status);
    // Copy is beside the value and Keep after it, and Copy has one place in a row with Keep and without.
    scroll_to(&mut h, "measure:copy:center_distance");
    let at = |button: &str| crate::scenario::handle_at(button).unwrap().x;
    let copy = at("measure:copy:center_distance");
    assert!(crate::scenario::rect_of("dialog:report:center_distance").unwrap().right() < copy && copy < at("measure:keep:center_distance"));
    assert_eq!(copy, at("measure:copy:ΔX"));
    // A round face's circumference and a pair's offsets are no values a design keeps.
    for row in ["measure_item_0_2", "ΔX", "ΔY", "ΔZ"] {
        assert!(crate::scenario::handle_at(&format!("measure:keep:{row}")).is_none(), "{row}");
    }
    crate::kept_measurements::settle(&mut h);
    let distance = h.app.session.doc.measurements.iter().find(|m| m.name == "Distance 1").unwrap().id;
    scroll_to(&mut h, &format!("dialog:list:kept_{distance}"));
    assert_painted(&mut h, &["KEPT (7)", "Distance 1", "0.100 mm"], &["Updating"]);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.measurements.len(), 6);

    // An angle between flat faces, and an edge's length.
    pick_face(&mut h, "Plate", [50.0, 30.0, 10.0]);
    pick_face(&mut h, "Plate", [60.0, 20.0, 5.0]);
    scroll_to(&mut h, "measure:keep:angle");
    press(&mut h, "measure:keep:angle");
    assert_eq!(kept_in_design(&h).last(), Some(&("Angle 1".to_owned(), "angle".to_owned())));
    let point = cad_values::Vec3::new(30.0, 0.0, 10.0);
    let index = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mesh = st.body("Plate").unwrap().mesh();
        mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
    };
    pick(&mut h, Sel::Edge { body: "Plate".into(), index, point });
    scroll_to(&mut h, "measure:keep:measure_item_0_0");
    press(&mut h, "measure:keep:measure_item_0_0");
    assert_eq!(kept_in_design(&h).last(), Some(&("Length 1".to_owned(), "length".to_owned())));
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["90.0°", "60.000 mm"], &[]);
}

/// A row whose picks a design has no lasting way back to has its Keep off, and says why.
#[test]
fn keep_is_off_and_says_why_for_what_a_design_cant_keep() {
    let mut h = plate_pin_and_stop();
    let corner = Sel::Vertex { body: "Plate".into(), point: cad_values::Vec3::new(0.0, 0.0, 10.0) };
    let plane = Sel::Plane { name: "XY".into(), feature: None };
    h.app.run("inspect.section", json!({"plane": "XZ", "at": 20})).unwrap();
    let cut = Sel::CutFace { body: "Plate".into(), plane: 1, point: cad_values::Vec3::new(5.0, 20.0, 5.0) };
    for (picks, row, why) in [
        (vec![corner.clone()], "measure_item_0_0_X", "Points can't be kept yet"),
        (vec![plane.clone()], "measure_item_0_0_X", "Planes, axes and construction points can't be kept yet"),
        (vec![cut.clone()], "measure_item_0_0", "The cut face of a section can't be kept"),
        (vec![plane.clone(), cut], "distance", "Planes, axes and construction points can't be kept yet"),
        (vec![corner, plane], "distance", "Points can't be kept yet"),
    ] {
        press(&mut h, "measure:spacing");
        press(&mut h, "measure:items");
        let mut d = h.app.dialog.take().unwrap();
        crate::dialogs::clear_input(&mut d, 0);
        h.app.dialog = Some(d);
        for sel in picks {
            pick(&mut h, sel);
        }
        let handle = format!("measure:keep:{row}");
        press(&mut h, &handle);
        assert!(h.app.session.doc.measurements.is_empty(), "{handle} keeps nothing");
        h.step(&json!({"move": {"handle": handle}})).unwrap();
        h.frames(60);
        let text = painted_text(&mut h);
        assert!(text.iter().any(|s| s.contains(why)), "{why}: {text:?}");
        h.call("ui.move", json!({"x": 5, "y": 5}));
    }
}

/// The list measures the design as it is, beside the window's thread: until a number is in, the
/// row says it is updating, and one that can't be measured says why. An old number never shows.
#[test]
fn the_kept_list_measures_again_beside_the_window_and_shows_no_old_number() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    // Copy and the tooltip give a kept value as they give the results above it: in full.
    let gap = format!("kept_{}", h.app.session.doc.measurements[0].id);
    assert_eq!(copied(&mut h, &gap), ["0.1 mm"]);
    let at = crate::scenario::rect_of(&format!("dialog:report:{gap}")).unwrap().center();
    assert_eq!(tooltip(&mut h, at), ["0.1 mm"]);
    let three = ["KEPT (3)", "Pin gap", "Stop gap", "Pin diameter"];
    assert_painted(&mut h, &[&three[..], &["0.100 mm", "0.300 mm", "9.800 mm"]].concat(), &["Updating"]);

    let held = crate::kept_measurements::hold(&h);
    {
        let _wait = held.lock().unwrap();
        h.app.run("timeline.edit", json!({"feature": "Pin", "set": {"radius": "4.8"}})).unwrap();
        h.frames(4);
        assert_painted(&mut h, &["Updating"], &["0.100 mm", "0.300 mm", "9.800 mm", "0.200 mm"]);
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["0.200 mm", "0.300 mm", "9.600 mm"], &["Updating", "0.100 mm", "9.800 mm"]);

    h.app.run("timeline.suppress", json!({"features": ["Pin"], "suppressed": true})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Not now", "0.300 mm"], &["0.200 mm", "9.600 mm", "Lost"]);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("`Pin`") && s.contains("suppressed")), "{text:?}");
    h.app.run("timeline.suppress", json!({"features": ["Pin"], "suppressed": false})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["0.200 mm", "9.600 mm"], &["Not now"]);

    h.app.run("timeline.delete", json!({"features": ["Pin"]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Lost", "0.300 mm"], &["0.200 mm", "9.600 mm"]);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("`Pin`") && s.contains("no longer exists")), "{text:?}");

    // A face comes nearest a whole body where their exact surfaces do: 60.3 - 60.
    let items = json!([{"type": "face", "body": "Plate", "at": [60, 20, 5]}, {"type": "body", "body": "Stop"}]);
    h.app.run("measurement.add", json!({"name": "To the stop", "value": "distance", "items": items})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["KEPT (4)", "To the stop", "0.300 mm"], &["About 0.300 mm"]);
    let text = painted_text(&mut h);
    assert_eq!(text.iter().filter(|s| *s == "0.300 mm").count(), 2, "Stop gap and To the stop: {text:?}");

    // A number read off the display mesh is only about right, as the farthest points of these two
    // are, from the plate's corner [60, 0, 0] to the stop's [70.3, 40, 10]: √(10.3² + 40² + 10²).
    h.app.run("measurement.add", json!({"name": "Across the stop", "value": "max_distance", "items": items})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["KEPT (5)", "Across the stop", "About 42.498 mm"], &[]);
}

/// A part that shows away from where the design has it (an exploded view, a motion being previewed)
/// is measured where it shows, as the results above the list are.
#[test]
fn kept_measurements_are_read_where_the_parts_show() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, params) in [
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"})),
        ("component.create", json!({"name": "Part"})),
        ("solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body", "body_name": "Cube"})),
        ("component.activate", json!({"component": "root"})),
    ] {
        h.app.run(id, params).unwrap();
    }
    let face = |body: &str, x: f64| json!({"type": "face", "body": body, "at": [x, 5.0, 5.0]});
    h.app.run("measurement.add", json!({"value": "distance", "items": [face("Base", 10.0), face("Cube", 20.0)]})).unwrap();
    h.app.start("inspect.measure");
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Distance 1", "10.00 mm"], &[]);
    let (id, mut pose) = h.app.session.doc.occurrences.first().map(|o| (o.id, o.transform)).unwrap();
    pose[3][0] += 5.0;
    h.app.session.drag_preview = Some(solidcraft_engine::DragPreview { design: h.app.session.doc.clone(), moves: [(id, pose)].into() });
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["15.00 mm"], &["10.00 mm"]);
    h.app.session.drag_preview = None;
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["10.00 mm"], &["15.00 mm"]);
}

/// Nothing is measured while nobody looks: not with the list folded, and not once Measure is closed.
#[test]
fn kept_measurements_are_measured_only_while_their_list_is_open() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let held = crate::kept_measurements::hold(&h);
    let _wait = held.lock().unwrap();
    let change = |h: &mut Harness, radius: &str| {
        h.app.run("timeline.edit", json!({"feature": "Pin", "set": {"radius": radius}})).unwrap();
        h.frames(3);
        crate::kept_measurements::measuring(h)
    };
    assert!(change(&mut h, "4.8"), "open: it measures");
    press(&mut h, "dialog:section:Kept (3)");
    assert!(!crate::kept_measurements::measuring(&h), "folded, a measuring that runs stops");
    assert_painted(&mut h, &["KEPT (3)"], &["Pin gap", "Updating"]);
    assert!(!change(&mut h, "4.7"), "folded");
    press(&mut h, "dialog:section:Kept (3)");
    assert!(crate::kept_measurements::measuring(&h), "open again");
    h.app.dialog = None;
    h.frames(2);
    assert!(!crate::kept_measurements::measuring(&h), "closed");
    assert!(!change(&mut h, "4.6"), "closed");
}

/// The list picks, renames, measures something else and deletes, each by its command and one undo
/// step, and lights what the picked one measures.
#[test]
fn a_kept_measurement_is_lit_renamed_picked_again_and_deleted_from_its_list() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let ids: Vec<String> = h.app.session.doc.measurements.iter().map(|m| m.id.to_string()).collect();
    let bodies = |h: &Harness| -> Vec<String> {
        let mut lit: Vec<String> =
            h.app.highlighted().iter().filter_map(|s| if let Sel::Face { body, .. } = s { Some(body.clone()) } else { None }).collect();
        lit.sort();
        lit.dedup();
        lit
    };
    pick_face(&mut h, "Stop", [70.3, 20.0, 5.0]);
    assert_eq!(bodies(&h), ["Stop"], "the window's own pick");
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    assert_eq!(bodies(&h), ["Pin", "Plate"], "what the measurement picked in the list measures");
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    assert_eq!(bodies(&h), ["Stop"], "clicked again, it is let go");
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    pick_face(&mut h, "Plate", [60.0, 20.0, 5.0]);
    assert_eq!(bodies(&h), ["Plate", "Stop"], "another pick is about something else");

    // Rename.
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    let undo = h.app.session.undo.len();
    press(&mut h, "measure:kept_name");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "Gap at the pin"})).unwrap();
    press(&mut h, "measure:kept_rename");
    assert_eq!(kept_in_design(&h)[0].0, "Gap at the pin", "{:?}", h.app.status);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_painted(&mut h, &["Gap at the pin", "0.100 mm"], &["Updating"]);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(kept_in_design(&h)[0].0, "Pin gap");
    crate::kept_measurements::settle(&mut h);

    // Its pin is gone: what is left stays picked, and the stop takes the pin's place.
    h.app.run("timeline.delete", json!({"features": ["Pin"]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    press(&mut h, &format!("dialog:list:kept_{}", ids[1]));
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    press(&mut h, "measure:kept_pick_again");
    assert_eq!(measure_picks(&h), 1, "the plate's wall is still there");
    let undo = h.app.session.undo.len();
    press(&mut h, "measure:kept_use");
    assert_eq!(h.app.session.undo.len(), undo, "a distance is of two things");
    pick_face(&mut h, "Stop", [60.3, 20.0, 5.0]);
    press(&mut h, "measure:kept_use");
    assert_eq!(h.app.session.undo.len(), undo + 1, "{:?}", h.app.status);
    assert_eq!(h.app.session.doc.measurements[0].id.to_string(), ids[0], "the same measurement");
    crate::kept_measurements::settle(&mut h);
    let list = h.app.run("measurement.list", json!({})).unwrap();
    let number = list["measurements"][0]["mm"].as_f64().unwrap();
    // From the hole's wall at x = 25 to the stop's side at x = 60.3.
    assert!((number - 35.3).abs() < 1e-6, "{}", list["measurements"][0]);
    assert_painted(&mut h, &["Pin gap", "35.300 mm"], &[]);

    // Delete, and undo. A double-click deletes the one it is on, not the next one as well.
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    h.step(&json!({"click": {"handle": format!("measure:delete:kept_{}", ids[1])}, "double": true})).unwrap();
    h.frames(30);
    assert_eq!(kept_in_design(&h).iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["Pin gap", "Pin diameter"]);
    h.app.run("edit.undo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["KEPT (3)", "Stop gap", "0.300 mm"], &[]);
}

/// With another row picked in the list, the view lights what that one measures from the first
/// frame on, never what the row before measured.
#[test]
fn picking_another_kept_measurement_lights_it_at_once() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    let lit = |h: &Harness| -> Vec<String> {
        let faces = h.app.highlighted().into_iter().filter_map(|s| if let Sel::Face { body, .. } = s { Some(body) } else { None });
        faces.collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    };
    let bodies = [["Pin", "Plate"], ["Plate", "Stop"]];
    press(&mut h, &format!("dialog:list:kept_{}", ids[0]));
    assert_eq!((crate::kept_measurements::chosen(&h), lit(&h)), (Some(ids[0]), bodies[0].map(String::from).to_vec()));
    for next in [1, 0] {
        let row = json!({"handle": format!("dialog:list:kept_{}", ids[next])});
        h.step(&json!({"move": row})).unwrap();
        let [x, y] = h.at(&row).unwrap();
        let pos = egui::pos2(x as f32, y as f32);
        let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        let mut events = vec![vec![button(true)], vec![button(false)], vec![], vec![], vec![]];
        for (i, events) in events.drain(..).enumerate() {
            h.frame_with(events);
            let now = crate::kept_measurements::chosen(&h).unwrap();
            let which = usize::from(now == ids[1]);
            assert_eq!(lit(&h), bodies[which], "frame {i} with measurement {which} picked");
        }
        assert_eq!(crate::kept_measurements::chosen(&h), Some(ids[next]));
        h.frames(30);
    }
}

/// Measure's Loop area mode (#37717): without it, a third pick starts over; in it, the
/// edges round an opening add up to the area inside and the perimeter. It and the spacing option
/// turn each other off.
#[test]
fn measure_area_option_gives_the_area_inside_an_opening() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 2;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":40,"width":24,"height":5,"corner":[-20,-12,0],"body_name":"Plate"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":6,"height":5,"corner":[-5,-3,0],"operation":"cut"})).unwrap();
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    let pick = |h: &mut Harness, [x, y]: [f64; 2]| {
        let point = cad_values::Vec3::new(x, y, 5.0);
        let index = {
            let st = crate::open_meshing::session_world(&h.app.session);
            let mesh = st.body("Plate").unwrap().mesh();
            mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
        };
        let mut d = h.app.dialog.take().unwrap();
        d.pick(&h.app.session, Sel::Edge { body: "Plate".into(), index, point });
        h.app.dialog = Some(d);
    };
    let sides = [[-5.0, 0.0], [5.0, 0.0], [0.0, 3.0], [0.0, -3.0]];
    for side in &sides[..3] {
        pick(&mut h, *side);
    }
    assert_eq!(measure_picks(&h), 1, "off, a third pick starts over from itself");

    h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
    h.step(&json!({"click":{"handle":"measure:enclosed"}})).unwrap();
    h.frames(3);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { spacing: false, enclosed: true, .. }));
    for side in [sides[0], sides[1]] {
        pick(&mut h, side);
    }
    h.frames(2);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("one closed loop")), "three sides: {text:?}");
    pick(&mut h, sides[3]);
    h.frames(2);
    let text = painted_text(&mut h);
    for want in ["LOOP", "Loop area", "60.00 mm²", "Perimeter", "32.00 mm"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    let place = |of: &str| text.iter().position(|s| s.starts_with(of)).unwrap();
    assert!(place("LOOP") < place("ITEMS"), "the area comes before the edges' lengths: {text:?}");
    // In One or two, the same closed loop still reports area, not an open-path total.
    let area = result(&h).clone();
    h.step(&json!({"click":{"handle":"measure:items"}})).unwrap();
    h.frames(3);
    assert_eq!(result(&h), &area);
    h.step(&json!({"click":{"handle":"measure:enclosed"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
    h.frames(3);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { spacing: true, enclosed: false, .. }));
}

/// A Measure user only needs the hold key once there are points to keep.
#[test]
fn measure_explains_holding_snap_points_and_the_held_state() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":30,"width":20,"height":10})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.app.start("inspect.measure");
    h.frames(3);
    open_options(&mut h);
    let shown = |h: &Harness, text: &str| h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(text)));
    let shift = crate::tool_modifiers::ModifierCombo::SHIFT.shown_label();
    let hint = crate::tr!("pick_snap.hold", key = &shift);
    let held = crate::tr!("pick_snap.held");
    assert!(!shown(&h, &hint));
    h.step(&json!({"move":{"world":[8,6,10]}})).unwrap();
    h.frames(3);
    assert!(shown(&h, &hint) && !shown(&h, held));
    for _ in 0..3 {
        h.frame_with_modifiers(Vec::new(), egui::Modifiers::SHIFT);
    }
    assert!(shown(&h, held) && !shown(&h, &hint));
    crate::prefs::set(&mut h.app, &json!({"snap_points":false})).unwrap();
    h.frames(3);
    assert!(!shown(&h, held) && !shown(&h, &hint));
    assert!(!shown(&h, crate::tr!("pick_snap.filter")));
}

#[test]
fn measure_picks_a_covered_center_only_with_pick_through_enabled() {
    for through in [false, true] {
        let h = crate::test_support::pick_covered_plate_center("inspect.measure", through);
        let picked = &h.app.dialog.as_ref().unwrap().inputs[0].items;
        if through {
            assert!(
                matches!(picked.as_slice(), [Sel::Vertex { body, point }] if body == "Plate" && point.dist(cad_values::Vec3::new(30., 20., 10.)) < 1e-6),
                "{picked:?}"
            );
        } else {
            assert!(matches!(picked.as_slice(), [Sel::Face { body, .. }] if body == "Cap"), "{picked:?}");
        }
    }
}
