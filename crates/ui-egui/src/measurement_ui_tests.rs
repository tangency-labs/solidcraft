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
            let expected = h.app.session.measure_items(&h.app.session.selection);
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
            let line = crate::quick_measure::item_lines(&h.app, &result(&h)["items"][0]).remove(0);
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
            let painted = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text().contains(&line) => Some((s.clip_rect, t)),
                    _ => None,
                })
                .expect("the position is painted");
            assert!(!painted.1.galley.elided, "{layout}, {decimals} decimals: {line}");
            assert!(painted.0.expand(1.0).contains_rect(painted.1.visual_bounding_rect()), "the complete position stays inside its clip");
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
        assert!(texts.contains(&"126.870°".into()), "{layout}: {texts:?}");
        assert!(!texts.contains(&"53.130°".into()), "the supplementary angle must not replace the corner: {texts:?}");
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

    // The centres' distance shows already, and a click on it would hide it.
    for (label, distance, from, to) in [
        ("Min", "distance_mm", "from", "to"),
        ("Max", "max", "max_from", "max_to"),
        ("Center to center", "center_distance", "center_from", "center_to"),
    ] {
        let [x, y] = h.widget(label).unwrap_or_else(|| panic!("missing upstream distance choice: {label}"));
        h.call("ui.click", json!({"x":x,"y":y}));
        let texts = painted_text(&mut h);
        for (axis, index) in [("X", 0), ("Y", 1), ("Z", 2)] {
            let delta = measured[to][index].as_f64().unwrap() - measured[from][index].as_f64().unwrap();
            let expected = format!("{axis}: {}", crate::prefs::show_mm(&h.app, delta.abs(), 1));
            assert!(texts.contains(&expected), "{label} must use its own endpoints: {texts:?}");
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
    assert!(crate::scenario::rect_of("dialog:column:measure_results:Value").is_some());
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
        assert!(rect_of("dialog:column:measure_results:Value").is_some());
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
    for (first, last, suffix) in [("distance", "ΔZ", "-world"), ("part_frame", "part_z", "-part")] {
        let cell = |key: &str| rect_of(&format!("dialog:report:{key}")).unwrap();
        scroll(h, body.center().y - cell(first).union(cell(last)).center().y);
        save(h, suffix);
        // Check the text inside the actual scroll viewport at this window size.
        let visible = |label: &str| {
            h.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label
                && s.clip_rect.intersect(body).contains(t.pos + t.galley.size() * 0.5))
            })
        };
        let expected =
            if first == "distance" { ["World ΔX", "2.000 mm", "3.464 mm", "4.000 mm"] } else { ["Part ΔX", "Part ΔY", "Part ΔZ", "-4.000 mm"] };
        for label in expected {
            assert!(visible(label), "{name} {suffix}: {label} in {body:?}");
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
            for text in ["13.00 mm", "X: 3.00 mm", "Y: 4.00 mm", "Z: 12.00 mm"] {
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
        assert!(texts.contains(&"Z: 12.00 mm".to_string()), "view orientation does not change world-axis distances");
        h.call("ui.key", json!({"key":"Escape"}));
        assert!(crate::scenario::handles("measure:label").is_empty(), "all temporary dimensions disappear on close");
    }
}

#[test]
fn measurement_axis_distances_keep_zero_components_readable_and_follow_units() {
    let mut h = vertex_measurement([0., 0., 0.], [-3., 0., 0.]);
    h.call("ui.view", json!({"view":"top"}));
    let texts = painted_text(&mut h);
    assert!(texts.contains(&"Y: 0.00 mm".into()) && texts.contains(&"Z: 0.00 mm".into()));
    let rects = component_rects();
    for (i, a) in rects.iter().enumerate() {
        assert!(rects.iter().skip(i + 1).all(|b| !a.intersects(*b)), "zero-component labels must remain readable: {rects:?}");
    }
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    h.call("ui.prefs", json!({"length_decimals":3}));
    let texts = painted_text(&mut h);
    assert!(texts.contains(&"X: 0.1181 in".into()), "inch dimensions retain a meaningful fourth digit: {texts:?}");
    assert!(texts.contains(&"Y: 0.000 in".into()) && texts.contains(&"Z: 0.000 in".into()));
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
    assert!(!texts.iter().any(|text| text.starts_with("X: ") || text.starts_with("Y: ") || text.starts_with("Z: ")));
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
        Kind::Measure { result: Some(_), drawn, .. } => match drawn.as_ref()?.drawing {
            Some(solidcraft_engine::MeasureDrawing::Across { from, to }) => Some((from.dist(to), from, to)),
            ref other => panic!("a line across the circle, not {other:?}"),
        },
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
        (5.0, 4.0, "⌀8.00 mm", "R4.00 mm", ["Item 1  ⌀  8.00 mm", "R  4.00 mm", "Circumference  25.13 mm"]),
        (4.0, 2.0, "⌀4.00 mm", "R2.00 mm", ["Item 1  ⌀  4.00 mm", "R  2.00 mm", "Circumference  12.57 mm"]),
    ] {
        let centre = cad_values::Vec3::new(10.0, 5.0, z);
        let items = vec![rim(&h, centre, radius)];
        measure_only(&mut h, items);
        h.call("ui.view", json!({"view":"iso"}));
        h.call("ui.view", json!({"view":"fit"}));
        let measured = result(&h).clone();
        let text = painted_text(&mut h);
        assert!(lines.iter().all(|line| text.iter().any(|s| s == line)), "the panel's lines: {text:?}");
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
        assert!(!text.iter().any(|s| s == "1" || s == "2" || s.starts_with("X: ")), "one item: no numbers or offsets: {text:?}");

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

/// The rows that draw a circle's size keep their text to mark and copy, as the panel's other lines:
/// a drag over one marks it and draws nothing, a double-click marks a word and draws the size once.
#[test]
fn a_circles_size_rows_can_be_marked_and_copied() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"fit"}));
    let copied = |h: &mut Harness| {
        h.app.synthetic.push(egui::Event::Copy);
        let mut copied = Vec::new();
        for _ in 0..4 {
            h.frame();
            copied.extend(h.output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }));
        }
        copied
    };
    for (row, line) in [("diameter", "Item 1  ⌀  4.00 mm"), ("radius", "R  2.00 mm")] {
        let at = crate::scenario::rect_of(&format!("dialog:list:{row}")).unwrap();
        let y = at.center().y;
        h.call("ui.drag", json!({"x0": at.left() + 2.0, "y0": y, "x1": at.right() - 4.0, "y1": y, "steps": 6}));
        h.frames(2);
        assert_eq!(copied(&mut h), [line], "{row}");
        assert!(circle_ends(&h).is_none(), "{row}: marking chooses nothing");
    }
    let at = crate::scenario::rect_of("dialog:list:diameter").unwrap();
    h.frames(20);
    h.call("ui.click", json!({"x": at.left() + 14.0, "y": at.center().y, "double": true}));
    h.frames(2);
    assert_eq!(copied(&mut h), ["Item"], "a double-click marks the word");
    assert!(circle_ends(&h).is_some(), "and draws the diameter, not on and off again");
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
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    // 4 mm is 0.15748 in, 2 mm 0.07874 in.
    assert!(text.iter().any(|s| s == "⌀4.00 mm [0.1575 in]"), "{text:?}");
    assert!(text.iter().any(|s| s == "R  2.00 mm [0.0787 in]"), "the panel has both units too: {text:?}");
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    choose(&mut h, "radius");
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s == "R0.0787 in [2.00 mm]"), "{text:?}");
}

/// A radius chosen for one circle shows for the next item measured alone that has one, an arc
/// (#44972) and a sketch circle; a pair in between keeps its distance.
#[test]
fn a_chosen_size_stands_for_the_next_item_measured_alone() {
    let mut h = plate_with_a_hole(true);
    let (top, floor) = (rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 4.0), rim(&h, cad_values::Vec3::new(10.0, 5.0, 4.0), 2.0));
    measure_only(&mut h, vec![top.clone()]);
    h.call("ui.view", json!({"view":"fit"}));
    choose(&mut h, "radius");
    measure_only(&mut h, vec![top, floor]);
    assert!(circle_ends(&h).is_none());
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s == "1.00 mm") && !text.iter().any(|s| s == "R4.00 mm"), "the centres' distance: {text:?}");
    assert!(text.iter().any(|s| s == "Item 2  ⌀  4.00 mm"), "a pair's items are listed as before: {text:?}");
    assert!(crate::scenario::handle_at("dialog:list:radius").is_none());

    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let circle = h.app.run("sketch.circle.center", json!({"center":[40,0],"radius":3})).unwrap();
    let arc = h.app.run("sketch.arc.center_point", json!({"center":[60,0],"start":[63,0],"end":[60,3]})).unwrap();
    let curve = |made: &Value| vec![Sel::SketchCurve { id: made["curves"][0].as_str().unwrap().into(), sketch: None }];
    measure_only(&mut h, curve(&arc));
    let (d, a, b) = circle_ends(&h).expect("the arc's radius");
    assert!((d - 3.0).abs() < 1e-9 && a.dist(cad_values::Vec3::new(60.0, 0.0, 0.0)) < 1e-9 && (a.dist(b) - 3.0).abs() < 1e-9, "{a:?} {b:?}");
    let line = h.app.run("sketch.line", json!({"points":[[80,0],[90,0]]})).unwrap();
    measure_only(&mut h, curve(&line));
    assert!(drawn_as(&h).is_none() && !label_shown(), "a line has no radius, and nothing else shows");
    measure_only(&mut h, curve(&circle));
    let (d, a, b) = circle_ends(&h).expect("the radius is still chosen");
    assert!((d - 3.0).abs() < 1e-12 && a.dist(cad_values::Vec3::new(40.0, 0.0, 0.0)) < 1e-12 && (a.dist(b) - 3.0).abs() < 1e-12, "{a:?} {b:?}");

    // The value of one item, chosen in a pair, is the newer choice.
    measure_only(&mut h, vec![curve(&circle).remove(0), curve(&arc).remove(0)]);
    choose(&mut h, "measure_item_1_0");
    measure_only(&mut h, curve(&circle));
    let (d, ..) = circle_ends(&h).expect("the diameter, as chosen last");
    assert!((d - 6.0).abs() < 1e-12, "{d}");
}

#[test]
fn the_distance_row_has_a_copy_button_that_copies_the_shown_value() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 0.]);
    h.frames(4);
    let want = crate::prefs::show_mm(&h.app, 5.0, 1);
    assert!(crate::scenario::handle_at("measure:copy:distance").is_some(), "the Distance row publishes its copy button");
    let at = crate::scenario::handle_at("measure:copy:distance").unwrap_or_default();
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
    assert_eq!(copied, [want]);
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
        assert!(texts.iter().any(|text| text.contains("10.00 mm")), "{texts:?}");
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
        crate::quick_measure::item_lines(&h.app, &r["items"][0])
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
    let text = painted_text(&mut h);
    for want in ["1654.10 mm⁴", "6654.10 mm⁴", "Centroid  10.00 mm, 5.00 mm, 5.00 mm", "X axis  1.0000, 0.0000, 0.0000"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    // Kept as one measurement of three numbers (#44982).
    press(&mut h, "measure_moment:keep:ixx_mm4");
    assert_eq!(kept_in_design(&h), [("Second moments of area 1".to_owned(), "second_moments_of_area".to_owned())]);
    h.app.run("edit.undo", json!({})).unwrap();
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
    h.app.preferences.length_decimals = 2;
    for (unit, primary, dual) in [
        ("mm", "6.50 mm", "6.50 mm [0.2559 in]"),
        ("in", "0.2559 in", "0.2559 in [6.50 mm]"),
        ("cm", "0.65 cm", "0.65 cm [0.2559 in]"),
        ("m", "0.01 m", "0.01 m [0.2559 in]"),
        ("ft", "0.02 ft", "0.02 ft [6.50 mm]"),
    ] {
        h.app.run("document.units", json!({"units":unit})).unwrap();
        assert_eq!(crate::prefs::show_measure(&h.app, 6.5, 1, false), primary);
        assert_eq!(crate::prefs::show_measure(&h.app, 6.5, 1, true), dual);
        assert_eq!(h.app.session.doc.units, unit);
    }
    h.app.run("document.units", json!({"units":"mm"})).unwrap();
    assert_eq!(crate::prefs::show_measure(&h.app, 645.16, 2, true), "645.16 mm² [1.000 in²]");
    assert_eq!(crate::prefs::show_measure(&h.app, 16387.064, 3, true), "16387.06 mm³ [1.000 in³]");
    let lines = crate::quick_measure::item_lines_with_units(&h.app, &json!({"type":"face", "area_mm2":645.16, "perimeter_mm":101.6}), true);
    assert!(lines.iter().any(|s| s.contains("645.16 mm² [1.000 in²]")), "{lines:?}");
    assert!(lines.iter().any(|s| s.contains("101.60 mm [4.000 in]")), "{lines:?}");
    let lines =
        crate::quick_measure::item_lines_with_units(&h.app, &json!({"type":"edge", "diameter":6.5, "radius":3.25, "circumference":20.42}), true);
    assert!(lines[0].contains("6.50 mm [0.2559 in]"), "{lines:?}");
}

#[test]
fn dual_measure_toggle_updates_panel_and_viewport_and_can_be_turned_off() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 12.]);
    h.app.preferences.length_decimals = 2;
    let units = h.app.session.doc.units.clone();
    let before = result(&h).clone();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { dual_units: false, .. }));
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("13.00 mm [0.5118 in]")), "viewport: {text:?}");
    assert!(text.iter().any(|s| s == "13.00 mm"), "panel primary column: {text:?}");
    assert!(text.iter().any(|s| s == "0.5118 in"), "panel secondary column: {text:?}");
    let value_col = crate::scenario::rect_of("dialog:column:measure_results:Value").expect("Value column");
    let dual_col = crate::scenario::rect_of("dialog:column:measure_results:in").expect("secondary unit column");
    assert!(dual_col.left() >= value_col.right(), "secondary column sits right of Value");
    assert_eq!(h.app.session.doc.units, units);
    assert_eq!(*result(&h), before);
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:column:measure_results:in").is_none());
    assert!(!painted_text(&mut h).iter().any(|s| s.contains("0.5118 in")));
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
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.contains("Length  6.50 mm [0.2559 in]")), "{text:?}");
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

/// Measure's "Spacing of several holes" option (#10170): off, a third pick starts over as it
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
    for want in ["Row of 3", "Gap 1–3  88.75 mm", "Gap 3–2  88.75 mm", "Span  177.50 mm", "Even spacing  88.75 mm", "Item 3  ⌀  3.00 mm"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    assert_eq!(text.iter().filter(|s| *s == "88.75 mm").count(), 2, "each gap is labelled in the view: {text:?}");
    for handle in ["measure:gap:1", "measure:gap:2", "measure:item:1", "measure:item:2", "measure:item:3"] {
        assert!(crate::scenario::handle_at(handle).is_some(), "{handle}");
    }
    assert!(crate::scenario::handle_at("measure:gap:3").is_none() && crate::scenario::handle_at("measure:label").is_none());
    spacing_evidence(&mut h, "measure-spacing-even-row.png");

    // The hole left out: its gap is the one that differs.
    pick_hole(&mut h, 377.5);
    h.frames(2);
    let text = painted_text(&mut h);
    for want in ["Row of 4", "Gap 1–4 (differs)  177.50 mm", "Span  355.00 mm", "Uneven spacing, most gaps  88.75 mm"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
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

    // An item's diameter shows in their place. Clicked again, nothing shows.
    choose(&mut h, "measure_item_0_0");
    assert!(label_shown() && crate::scenario::handle_at("measure:gap:1").is_none());
    choose(&mut h, "measure_item_0_0");
    assert!(!label_shown() && crate::scenario::handle_at("measure:gap:1").is_none(), "hidden by choice");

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

    // Off again, the next pick starts over.
    h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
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
    if let Err(e) = h.step(&json!({"click": {"handle": handle}})) {
        panic!("{handle}: {e}");
    }
    // Two presses in a row are two clicks, not a double-click.
    h.frames(30);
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
        press(&mut h, &format!("measure:keep:{row}"));
        assert_eq!(kept_in_design(&h).last(), Some(&(name.to_owned(), value.to_owned())), "{row}: {:?}", h.app.status);
        assert_eq!(h.app.session.undo.len(), undo + i + 1, "one undo step each");
        let list = h.app.run("measurement.list", json!({})).unwrap();
        let kept = &list["measurements"][i];
        let got = kept["mm"].as_f64().or_else(|| kept["mm2"].as_f64()).unwrap();
        assert!((got - number.as_f64().unwrap()).abs() < 1e-6, "{row}: {kept}, not {number}");
    }
    assert!(h.app.status.as_ref().is_some_and(|(text, ..)| text == "Kept as Farthest distance 1"), "{:?}", h.app.status);
    // A round face's circumference and a pair's offsets are no values a design keeps.
    for row in ["measure_item_0_2", "ΔX", "ΔY", "ΔZ"] {
        assert!(crate::scenario::handle_at(&format!("measure:keep:{row}")).is_none(), "{row}");
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["KEPT (7)", "Distance 1", "0.100 mm"], &["Updating"]);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.measurements.len(), 6);

    // An angle between flat faces, and an edge's length.
    pick_face(&mut h, "Plate", [50.0, 30.0, 10.0]);
    pick_face(&mut h, "Plate", [60.0, 20.0, 5.0]);
    press(&mut h, "measure:keep:angle");
    assert_eq!(kept_in_design(&h).last(), Some(&("Angle 1".to_owned(), "angle".to_owned())));
    let point = cad_values::Vec3::new(30.0, 0.0, 10.0);
    let edge = crate::dialogs::edge_sel_on(&h.app.session, Some("Plate"), point).unwrap();
    pick(&mut h, edge);
    press(&mut h, "measure:keep:measure_item_0_0");
    assert_eq!(kept_in_design(&h).last(), Some(&("Length 1".to_owned(), "length".to_owned())));
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["90.000°", "60.000 mm"], &[]);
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
        (vec![corner.clone()], "measure_item_0_0", "Points can't be kept yet"),
        (vec![plane.clone()], "measure_item_0_0", "Planes, axes and construction points can't be kept yet"),
        (vec![cut.clone()], "measure_item_0_0", "The cut face of a section can't be kept"),
        (vec![plane.clone(), cut], "distance", "Planes, axes and construction points can't be kept yet"),
        (vec![corner, plane], "distance", "Points can't be kept yet"),
    ] {
        press(&mut h, "measure:spacing");
        press(&mut h, "measure:spacing");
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

/// #39287: the callout survives closing Measure. A drag edits the presentation
/// once, and neither hiding nor reopening the saved record discards its position.
#[test]
fn kept_callout_placement_is_one_undo_and_saves_no_number() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[0].id;
    let key = format!("measure:callout:{id}");
    let old = serde_json::to_value(&h.app.session.doc.measurements[0]).unwrap();
    assert!(old.get("show_callout").is_none() && old.get("callout_position").is_none());
    assert!(crate::scenario::rect_of(&key).is_none());
    press(&mut h, &format!("dialog:list:kept_{id}"));
    press(&mut h, "measure:kept_callout");
    assert!(h.app.session.doc.measurements[0].show_callout);
    press(&mut h, "measure:kept_callout");
    assert!(!h.app.session.doc.measurements[0].show_callout);
    h.app.run("edit.undo", json!({})).unwrap();
    h.app.dialog = None;
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap · 0.100 mm"], &["Stop gap"]);
    let from = crate::scenario::rect_of(&key).unwrap().center();
    let undo = h.app.session.undo.len();
    let before = h.call("ui.selection", json!({}))["result"].clone();
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x - 100.0, "y1": from.y + 75.0, "steps": 6}));
    h.frames(2);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.call("ui.selection", json!({}))["result"], before);
    assert!(h.app.viewport.boxsel.is_none());
    let after = crate::scenario::rect_of(&key).unwrap().center();
    assert!((after - from - egui::vec2(-100.0, 75.0)).length() < 1.0);
    let kept = &h.app.session.doc.measurements[0];
    let position = kept.callout_position.unwrap();
    let saved = serde_json::to_value(kept).unwrap();
    assert!(saved.get("mm").is_none() && saved.get("exact").is_none());
    let original: solidcraft_engine::doc::measurements::KeptMeasurement = serde_json::from_value(old).unwrap();
    assert!(!original.show_callout && original.callout_position.is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.measurements[0].callout_position.is_none());
    h.app.run("edit.redo", json!({})).unwrap();
    h.app.run("measurement.callout", json!({"measurement":id, "visible":false})).unwrap();
    assert_eq!(h.app.session.doc.measurements[0].callout_position, Some(position));
    assert_painted(&mut h, &[], &["Pin gap"]);
    assert!(h.app.run("measurement.callout", json!({"measurement":id, "visible":true, "position":[1.1,0]})).is_err());
    assert!(!h.app.session.doc.measurements[0].show_callout);
    h.app.run("measurement.callout", json!({"measurement":id, "visible":true})).unwrap();
    let path = h.dir.join("kept.sc");
    h.app.run("file.save_as", json!({"path":path})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    crate::kept_measurements::settle(&mut h);
    let reopened = &h.app.session.doc.measurements[0];
    assert_eq!((reopened.id, reopened.show_callout, reopened.callout_position), (id, true, Some(position)));
    assert_painted(&mut h, &["Pin gap · 0.100 mm"], &["Updating"]);
}

/// Escape belongs to the drag before it belongs to Measure, even when the
/// button is released in the same frame. A later Escape still closes Measure.
#[test]
fn escape_cancels_only_the_kept_callout_drag_until_release() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[0].id;
    h.app.run("measurement.callout", json!({"measurement":id, "visible":true, "position":[0.45,0.3]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    let key = format!("measure:callout:{id}");
    let rect = || crate::scenario::rect_of(&key).unwrap();
    let original = rect();
    let undo = h.app.session.undo.len();
    let before = h.app.session.doc.measurements[0].clone();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let escape = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    for release_with_escape in [false, true] {
        let from = original.center();
        let to = from + egui::vec2(-80.0, 60.0);
        h.frame_with(vec![egui::Event::PointerMoved(from)]);
        h.frame_with(vec![button(from, true)]);
        h.frame_with(vec![egui::Event::PointerMoved(to)]);
        assert_ne!(rect(), original, "the preview moved");
        assert!(!h.ctx.egui_wants_keyboard_input());
        if release_with_escape {
            h.frame_with(vec![escape(true), button(to, false)]);
        } else {
            h.frame_with(vec![escape(true)]);
            assert_eq!(rect(), original);
            let farther = to + egui::vec2(-40.0, 30.0);
            h.frame_with(vec![egui::Event::PointerMoved(farther)]);
            assert_eq!(rect(), original, "moving while held must not restart the drag");
            h.frame_with(vec![button(farther, false)]);
        }
        h.frame_with(vec![escape(false)]);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Measure { .. })));
        assert_eq!(rect(), original);
        assert_eq!(h.app.session.doc.measurements[0], before);
        assert_eq!(h.app.session.undo.len(), undo);
    }
    h.frame_with(vec![escape(true)]);
    assert!(h.app.dialog.is_none());
}

/// The press on a callout is its own from the start, before the pointer has moved far enough to drag
/// it: Escape then leaves Measure open and the label where it is, however far the pointer goes on.
#[test]
fn escape_after_the_press_on_a_kept_callout_leaves_measure_open() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[0].id;
    h.app.run("measurement.callout", json!({"measurement":id, "visible":true, "position":[0.45,0.3]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    let key = format!("measure:callout:{id}");
    let rect = || crate::scenario::rect_of(&key).unwrap();
    let (original, undo, before) = (rect(), h.app.session.undo.len(), h.app.session.doc.measurements[0].clone());
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let escape = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    let measuring = |h: &Harness| matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Measure { .. }));
    let from = original.center();
    h.frame_with(vec![egui::Event::PointerMoved(from)]);
    h.frame_with(vec![button(from, true)]);
    h.frame_with(vec![escape(true)]);
    assert!(measuring(&h), "Escape closed Measure under a pressed callout");
    h.frame_with(vec![escape(false)]);
    let to = from + egui::vec2(-80.0, 60.0);
    h.frame_with(vec![egui::Event::PointerMoved(to)]);
    assert_eq!(rect(), original, "the cancelled press must not become a drag");
    h.frame_with(vec![button(to, false)]);
    assert_eq!((rect(), h.app.session.undo.len()), (original, undo));
    assert_eq!(h.app.session.doc.measurements[0], before);
    assert!(measuring(&h));
    // Released, the callout has no claim on the next Escape.
    h.frame_with(vec![escape(true)]);
    assert!(h.app.dialog.is_none());
}

/// The table and callouts cannot leak the last numbers while a replacement
/// measurement is in flight, even when the list is no longer on the screen.
#[test]
fn kept_readings_follow_the_pin_with_measure_closed() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    for id in &ids {
        h.app.run("measurement.callout", json!({"measurement":id, "visible":true})).unwrap();
    }
    crate::kept_measurements::settle(&mut h);
    press(&mut h, "measure:kept_copy");
    assert!(h.app.status.as_ref().is_some_and(|(text, ..)| text == "Kept measurements copied"));
    h.app.dialog = None;
    let held = crate::kept_measurements::hold(&h);
    {
        let _wait = held.lock().unwrap();
        h.app.run("timeline.edit", json!({"feature":"Pin","set":{"radius":"4.8"}})).unwrap();
        h.frames(3);
        assert!(crate::kept_measurements::table(&h.app).is_none());
        assert_painted(&mut h, &["Pin gap · Updating"], &["0.100 mm", "9.800 mm"]);
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap · 0.200 mm", "Stop gap · 0.300 mm", "Pin diameter · ⌀9.600 mm"], &["0.100 mm"]);
    let table = crate::kept_measurements::table(&h.app).unwrap();
    assert_eq!(table.lines().count(), 4);
    assert!(table.contains(&format!("{}\tPin gap\t0.200 mm", ids[0])));
    for suppressed in [true, false] {
        h.app.run("timeline.suppress", json!({"features":["Pin"],"suppressed":suppressed})).unwrap();
        crate::kept_measurements::settle(&mut h);
        if suppressed {
            assert_painted(&mut h, &["Pin gap · Not now", "Stop gap · 0.300 mm"], &["0.200 mm", "9.600 mm"]);
            assert!(!crate::kept_measurements::table(&h.app).unwrap().contains("0.200 mm"));
        } else {
            assert_painted(&mut h, &["Pin gap · 0.200 mm"], &["Not now"]);
        }
    }
    h.app.run("timeline.delete", json!({"features":["Pin"]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap · Lost"], &["0.200 mm", "9.600 mm"]);
    h.app.run("file.new", json!({})).unwrap();
    h.frames(2);
    assert_painted(&mut h, &[], &["Pin gap", "Stop gap"]);
    assert!(crate::kept_measurements::table(&h.app).is_none());
}

#[test]
fn fifty_kept_values_share_one_snapshot_and_stop_on_document_switch() {
    let mut h = plate_pin_and_stop();
    h.app.dialog = None;
    let items = json!([{"type":"face","body":"Pin","at":[24.9,20,5]}]);
    for i in 0..50 {
        let row = h.app.run("measurement.add", json!({"name":format!("D{i}"),"value":"diameter","items":items})).unwrap();
        h.app.run("measurement.callout", json!({"measurement":row["id"],"visible":true})).unwrap();
    }
    crate::kept_measurements::settle(&mut h);
    assert_eq!(crate::kept_measurements::table(&h.app).unwrap().matches("9.800 mm").count(), 50);
    let held = crate::kept_measurements::hold(&h);
    let _wait = held.lock().unwrap();
    h.call("ui.view", json!({"view":"front"}));
    h.frames(4);
    assert!(!crate::kept_measurements::measuring(&h));
    h.app.run("timeline.edit", json!({"feature":"Pin","set":{"radius":"4.8"}})).unwrap();
    h.frames(3);
    assert!(crate::kept_measurements::measuring(&h));
    assert!(crate::kept_measurements::table(&h.app).is_none());
    h.app.run("file.new", json!({})).unwrap();
    h.frames(2);
    assert!(!crate::kept_measurements::measuring(&h));
    assert_painted(&mut h, &[], &["9.800 mm", "9.600 mm"]);
}

/// The list measures the design as it is, beside the window's thread: until a number is in, the
/// row says it is updating, and one that can't be measured says why. An old number never shows.
#[test]
fn the_kept_list_measures_again_beside_the_window_and_shows_no_old_number() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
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
    assert!(crate::kept_measurements::table(&h.app).unwrap().contains("Across the stop\tAbout 42.498 mm"));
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

/// What a kept measurement is in expressions stands under the one picked (#14145), and under any
/// other where a later step changed what it measures: the value beside the name is of the design
/// as it is now, the one in expressions of the step it is measured after.
#[test]
fn a_kept_measurement_says_what_it_is_in_expressions() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    assert_painted(&mut h, &["0.100 mm"], &["in expressions"]);
    let id = h.app.session.doc.measurements[0].id;
    press(&mut h, &format!("dialog:list:kept_{id}"));
    assert_painted(&mut h, &["Pin_gap in expressions, measured after Pin"], &[]);
    press(&mut h, &format!("dialog:list:kept_{id}"));
    assert_painted(&mut h, &[], &["in expressions"]);
    // A step of its own moves the stop 0.2 mm closer: 0.1 mm now, and 0.3 mm after the step before.
    h.app.run("solid.move", json!({"bodies": ["Stop"], "translate": [-0.2, 0, 0]})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["0.100 mm", "Stop_gap in expressions: 0.300 mm, measured after Stop"], &[]);
}

/// A measurement that is lost now, and still was there at its step, says both: why it is lost, and
/// what expressions read (#14145).
#[test]
fn a_lost_kept_measurement_still_says_what_expressions_read() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[1].id;
    press(&mut h, &format!("dialog:list:kept_{id}"));
    // The end of the plate it measures from is inside the plate now.
    let longer = json!({"corner": [60, 0, 0], "length": 0.1, "width": 40, "height": 10, "operation": "join", "targets": ["Plate"]});
    h.app.run("solid.box", longer).unwrap();
    crate::kept_measurements::settle(&mut h);
    let text = painted_text(&mut h);
    let note = text.iter().find(|t| t.contains("Stop_gap in expressions, measured after Stop"));
    assert!(note.is_some_and(|t| t.lines().count() == 2 && t.contains("Plate")), "{text:?}");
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
    press(&mut h, "measure:kept_callout");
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
    assert_painted(&mut h, &["Pin gap", "35.300 mm", "Pin gap · 35.300 mm"], &["Pin gap · Lost"]);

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

/// Measure's "Area inside several edges" option (#37717): off, a third pick starts over; on, the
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
    for want in ["Enclosed area", "60.00 mm²", "Perimeter", "32.00 mm"] {
        assert!(text.iter().any(|s| s == want), "{want}: {text:?}");
    }
    let place = |of: &str| text.iter().position(|s| s.starts_with(of)).unwrap();
    assert!(place("Enclosed area") < place("Item 1"), "the area comes before the edges' lengths: {text:?}");
    h.step(&json!({"click":{"handle":"measure:spacing"}})).unwrap();
    h.frames(3);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Measure { spacing: true, enclosed: false, .. }));
}

/// Only an expanded Browser folder needs readings with Measure closed. The same row and
/// references follow the pin through edits, suppression, deletion and undo.
#[test]
fn browser_kept_measurements_follow_the_design() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    h.app.dialog = None;
    h.call("ui.resize", json!({"width":1280, "height":720}));
    h.frames(5);
    let id = h.app.session.doc.measurements[0].id;
    let key = format!("row:measurement:{id}");
    let held = crate::kept_measurements::hold(&h);
    {
        let _wait = held.lock().unwrap();
        h.app.run("timeline.edit", json!({"feature": "Pin", "set": {"radius": "4.8"}})).unwrap();
        h.frames(4);
        assert!(!crate::kept_measurements::measuring(&h));
        press(&mut h, "fold:measurements");
        assert_painted(&mut h, &["Updating"], &["0.100 mm", "0.200 mm"]);
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap", "0.200 mm", "0.300 mm"], &["0.100 mm"]);
    press(&mut h, &key);
    assert!(h.app.dialog.is_none());
    let highlighted = |h: &Harness, name: &str| h.app.highlighted().iter().any(|s| matches!(s, Sel::Face {body, ..} if body == name));
    assert!(highlighted(&h, "Pin") && highlighted(&h, "Plate"));
    for (command, params, expected) in [
        ("timeline.suppress", json!({"features":["Pin"],"suppressed":true}), "Not now"),
        ("timeline.suppress", json!({"features":["Pin"],"suppressed":false}), "0.200 mm"),
        ("timeline.delete", json!({"features":["Pin"]}), "Lost"),
        ("edit.undo", json!({}), "0.200 mm"),
    ] {
        h.app.run(command, params).unwrap();
        crate::kept_measurements::settle(&mut h);
        let found = expected == "0.200 mm";
        assert_painted(&mut h, &[expected], if found { &[] } else { &["0.200 mm"] });
        assert_eq!(highlighted(&h, "Pin"), found);
        assert!(highlighted(&h, "Plate"));
        assert_eq!(h.app.session.doc.measurements[0].id, id);
    }
}

#[test]
fn browser_kept_measurements_share_the_editor_and_delete_only_the_record() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    let row = |i: usize| format!("row:measurement:{}", ids[i]);
    press(&mut h, "dialog:section:Kept (3)");
    h.app.dialog = None;
    h.frames(3);
    press(&mut h, "fold:measurements");
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":row(0)}, "double":true})).unwrap();
    h.frames(30);
    assert_eq!(crate::kept_measurements::chosen(&h), Some(ids[0]));
    assert!(crate::scenario::handle_at("measure:kept_pick_again").is_some());
    press(&mut h, &format!("dialog:list:kept_{}", ids[1]));
    assert_eq!(h.app.tree.picked_measurement, Some((h.app.session.uid, ids[1])));
    press(&mut h, &row(0));
    assert_eq!(crate::kept_measurements::chosen(&h), Some(ids[0]));
    assert_eq!(h.app.session.undo.len(), undo);
    press(&mut h, "measure:kept_name");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "Clearance"})).unwrap();
    press(&mut h, "measure:kept_rename");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap"], &["Clearance"]);
    h.app.run("edit.redo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Clearance"], &["Pin gap"]);
    h.app.dialog = None;
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Clearance"], &["Pin gap"]);
    assert_eq!(h.app.session.doc.measurements.len(), 3);
    assert_eq!(h.app.session.doc.measurements[0].id, ids[0]);
    assert!(!h.app.session.has_selection());
    h.step(&json!({"key":"Delete"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), undo + 2);
    assert_eq!(h.app.session.doc.measurements.len(), 2);
    assert_eq!(h.app.session.doc.measurements[0].id, ids[1]);
    assert!(h.app.highlighted().is_empty());
    assert!(crate::open_meshing::session_world(&h.app.session).body("Pin").is_some());
    h.app.run("edit.undo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_eq!(h.app.session.doc.measurements[0].id, ids[0]);
    assert_painted(&mut h, &["Clearance", "0.100 mm"], &[]);

    let file = h.dir.join("clearance.sc");
    h.app.run("file.save", json!({"path":file})).unwrap();
    h.app.run("doc.open", json!({"path":file})).unwrap();
    h.app.run("document.units", json!({"units":"cm"})).unwrap();
    h.frames(4);
    if crate::scenario::handle_at(&row(0)).is_none() {
        press(&mut h, "fold:measurements");
    }
    crate::kept_measurements::settle(&mut h);
    assert_eq!(h.app.session.doc.measurements.iter().map(|m| m.id).collect::<Vec<_>>(), ids);
    assert_painted(&mut h, &["Clearance", "0.010 cm"], &["0.100 mm"]);
}

/// Identical names and a shared component do not identify a row. The placement does.
#[test]
fn browser_kept_measurements_distinguish_two_placements() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"operation":"new_body","body_name":"Cube"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component":part["component"],"translate":[30,0,0]})).unwrap();
    let face = |body: &str, x: f64| json!({"type":"face","body":body,"at":[x,5.0,5.0]});
    for x in [20., 50.] {
        let world = h.app.session.world_state().unwrap();
        let body = world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - x).abs() < 1e-6).unwrap().name.clone();
        h.app.run("measurement.add", json!({"name":"Gap","value":"distance","items":[face("Base",10.),face(&body,x)]})).unwrap();
    }
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    h.frames(4);
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["10.00 mm", "40.00 mm"], &[]);
    press(&mut h, &format!("row:measurement:{}", ids[1]));
    let lit_at = |h: &Harness, x: f64| h.app.highlighted().iter().any(|s| matches!(s, Sel::Face {point,..} if (point.x-x).abs()<1e-6));
    assert!(lit_at(&h, 50.) && !lit_at(&h, 20.));
    h.app.run("occurrence.move", json!({"occurrence":copy["occurrence"],"translate":[7,0,0],"capture":false})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["10.00 mm", "47.00 mm"], &["40.00 mm"]);
    assert!(lit_at(&h, 57.) && !lit_at(&h, 20.));
    assert_eq!(h.app.tree.picked_measurement, Some((h.app.session.uid, ids[1])));
}

#[test]
fn browser_kept_measurements_refuse_ambiguous_ids() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[0].id;
    h.app.session.doc_mut().measurements[1].id = id;
    h.frames(3);
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Not measured", "9.800 mm"], &["0.100 mm", "0.300 mm"]);
    assert!(crate::scenario::handle_at(&format!("measure:delete:kept_{id}")).is_none());
    press(&mut h, &format!("row:measurement:{id}"));
    assert!(h.app.tree.picked_measurement.is_none());
    assert!(h.app.highlighted().is_empty());
    // Shown in the view, neither takes the other's number or drawing.
    for kept in &mut h.app.session.doc_mut().measurements {
        kept.show_callout = true;
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Pin gap · Not measured", "Pin diameter · ⌀9.800 mm"], &["0.100 mm", "0.300 mm", "Pin gap · 0.300 mm"]);
}

#[test]
fn browser_kept_measurements_menu_acts_on_its_own_row() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    h.app.dialog = None;
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    h.frames(3);
    press(&mut h, "fold:measurements");
    press(&mut h, &format!("row:measurement:{}", ids[0]));
    let menu = items(&h.app, &Target::Measurement { id: ids[1] });
    let action = |id: &str| menu.iter().find(|item| item.id == id).unwrap();
    let undo = h.app.session.undo.len();
    run_item(&mut h.app, action("measurement.delete"), egui::Pos2::ZERO);
    h.frames(3);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.measurements.iter().map(|m| m.id).collect::<Vec<_>>(), [ids[0], ids[2]]);
    assert_eq!(h.app.tree.picked_measurement, Some((h.app.session.uid, ids[0])));
    h.app.run("edit.undo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    for shown in [true, false] {
        run_item(&mut h.app, action("measurement.callout"), egui::Pos2::ZERO);
        assert_eq!(h.app.session.doc.measurements.iter().map(|m| m.show_callout).collect::<Vec<_>>(), [false, shown, false]);
    }
    run_item(&mut h.app, action("ui.editMeasurement"), egui::Pos2::ZERO);
    h.frames(5);
    assert_eq!(crate::kept_measurements::chosen(&h), Some(ids[1]));
}

/// Closing the last view must not leave a hidden Delete target or keep measuring.
#[test]
fn browser_kept_measurements_folded_rows_cannot_be_deleted_by_accident() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    let id = h.app.session.doc.measurements[0].id;
    press(&mut h, "fold:measurements");
    press(&mut h, &format!("dialog:list:kept_{id}"));
    h.app.dialog = None;
    h.frames(3);
    assert_eq!(crate::kept_measurements::editable(&h.app), Some(id));
    press(&mut h, "fold:measurements");
    h.step(&json!({"key":"Delete"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.measurements.len(), 3);
    assert!(h.app.highlighted().is_empty());
    let held = crate::kept_measurements::hold(&h);
    let _wait = held.lock().unwrap();
    h.app.run("timeline.edit", json!({"feature":"Pin","set":{"radius":"4.8"}})).unwrap();
    h.frames(6);
    assert!(!crate::kept_measurements::measuring(&h));
}

#[test]
fn browser_kept_measurements_follow_the_second_pin_in_both_views() {
    let mut h = plate_pin_and_stop();
    h.app.dialog = None;
    let made = h.app.run("component.from_bodies", json!({"bodies":["Plate","Pin"]})).unwrap();
    for component in made["components"].as_array().unwrap() {
        h.app.run("occurrence.copy", json!({"component":component["component"],"translate":[100,0,0]})).unwrap();
    }
    let world = h.app.session.world_state().unwrap();
    let at = |x: f64| world.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x - x).abs() < 1e-6).unwrap().name.clone();
    let face = |body: &str, x: f64| json!({"type":"face","body":body,"at":[x,20.,5.]});
    for x in [0., 100.] {
        let items = [face(&at(x + 15.1), x + 24.9), face(&at(x), x + 25.)];
        h.app.run("measurement.add", json!({"name":"Pin gap","value":"distance","items":items})).unwrap();
    }
    let ids: Vec<_> = h.app.session.doc.measurements.iter().map(|m| m.id).collect();
    let file = h.dir.join("two-pins.sc");
    h.app.run("file.save", json!({"path":file})).unwrap();
    h.app.run("doc.open", json!({"path":file})).unwrap();
    h.frames(5);
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    let row = format!("row:measurement:{}", ids[1]);
    h.step(&json!({"click":{"handle":row},"double":true})).unwrap();
    h.frames(30);
    let check = |h: &mut Harness, value: &str, found: bool| {
        crate::kept_measurements::settle(h);
        assert_eq!(h.app.session.doc.measurements.iter().map(|m| m.id).collect::<Vec<_>>(), ids);
        assert_eq!(crate::kept_measurements::chosen(h), Some(ids[1]));
        assert_eq!(h.app.tree.picked_measurement, Some((h.app.session.uid, ids[1])));
        let text = painted_text(h);
        assert_eq!(text.iter().filter(|s| s.as_str() == value).count(), 4, "{text:?}");
        if !found {
            assert!(!text.iter().any(|s| s == "0.200 mm"));
        }
        let lit = h.app.highlighted();
        assert!(lit.iter().all(|s| matches!(s, Sel::Face{point,..} if point.x>100.)), "{lit:?}");
        assert_eq!(lit.len(), if found { 2 } else { 1 });
    };
    check(&mut h, "0.100 mm", true);
    for (command, params, value, found) in [
        ("timeline.edit", json!({"feature":"Pin","set":{"radius":"4.8"}}), "0.200 mm", true),
        ("timeline.suppress", json!({"features":["Pin"],"suppressed":true}), "Not now", false),
        ("timeline.suppress", json!({"features":["Pin"],"suppressed":false}), "0.200 mm", true),
        ("timeline.delete", json!({"features":["Pin"]}), "Lost", false),
        ("edit.undo", json!({}), "0.200 mm", true),
    ] {
        h.app.run(command, params).unwrap();
        check(&mut h, value, found);
    }
}

/// Repair from the Browser uses the surviving wall, and updates the same record in both views.
#[test]
fn browser_kept_measurements_pick_again_and_undo() {
    let mut h = plate_pin_and_stop();
    keep_the_three(&mut h);
    h.app.dialog = None;
    let id = h.app.session.doc.measurements[0].id;
    h.app.run("timeline.delete", json!({"features":["Pin"]})).unwrap();
    h.frames(4);
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    press(&mut h, &format!("row:measurement:{id}"));
    h.step(&json!({"key":"F2"})).unwrap();
    h.frames(30);
    assert_eq!(crate::kept_measurements::chosen(&h), Some(id));
    press(&mut h, "measure:kept_pick_again");
    assert_eq!(measure_picks(&h), 1);
    pick_face(&mut h, "Stop", [60.3, 20., 5.]);
    // The live result for the two picks is independent of the two saved rows.
    let readings = |h: &mut Harness| painted_text(h).iter().filter(|s| s.as_str() == "35.300 mm").count();
    assert_eq!(readings(&mut h), 1);
    let undo = h.app.session.undo.len();
    press(&mut h, "measure:kept_use");
    crate::kept_measurements::settle(&mut h);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.measurements.len(), 3);
    assert_eq!(h.app.session.doc.measurements[0].id, id);
    assert_eq!(h.app.tree.picked_measurement, Some((h.app.session.uid, id)));
    assert_eq!(readings(&mut h), 3);
    assert!(h.app.highlighted().iter().any(|s| matches!(s, Sel::Face{body,..} if body=="Stop")));
    h.app.run("edit.undo", json!({})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_eq!(crate::kept_measurements::chosen(&h), Some(id));
    assert_eq!(readings(&mut h), 1);
    assert_eq!(painted_text(&mut h).iter().filter(|s| s.as_str() == "Lost").count(), 4);
    assert!(!h.app.highlighted().iter().any(|s| matches!(s, Sel::Face{body,..} if body=="Stop")));
}

/// A 60 × 40 × 10 plate with a ⌀10 hole through (20, 20) and the vertical corner at (60, 40)
/// rounded to R5 (#44972).
fn rounded_plate() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.length_decimals = 3;
    h.app.preferences.measure_axis_distances = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.run("solid.box", json!({"length":60,"width":40,"height":10,"corner":[0,0,0],"body_name":"Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius":5,"height":12,"base":[20,20,-1],"operation":"cut"})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[60,40,5]],"radius":5})).unwrap();
    h
}

/// The face or edge of the plate at a point, as a click there picks it.
fn plate_pick(h: &Harness, kind: &str, at: [f64; 3]) -> Sel {
    let st = crate::open_meshing::session_world(&h.app.session);
    let body = st.bodies.first().unwrap();
    let point = cad_values::Vec3::from(at);
    let index = if kind == "face" {
        solidcraft_engine::doc::appearance::face_index_at(body, point).unwrap()
    } else {
        let far = |edge: &Vec<cad_values::Vec3>| edge.windows(2).map(|w| point.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
        let mesh = body.mesh();
        mesh.edges.iter().enumerate().min_by(|a, b| far(a.1).total_cmp(&far(b.1))).unwrap().0
    };
    let body = body.name.clone();
    if kind == "face" { Sel::Face { body, index, point } } else { Sel::Edge { body, index, point } }
}

fn drawn_as(h: &Harness) -> Option<solidcraft_engine::MeasureDrawing> {
    match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { drawn, .. } => drawn.as_ref()?.drawing.clone(),
        _ => panic!("expected Measure"),
    }
}

fn label_shown() -> bool {
    crate::scenario::handle_at("measure:label").is_some()
}

const LONG_EDGE: (&str, [f64; 3]) = ("edge", [30.0, 0.0, 10.0]);
const CORNER_ARC: (&str, [f64; 3]) = ("edge", [58.535_533_905_932_74, 38.535_533_905_932_74, 10.0]);
const HOLE_WALL: (&str, [f64; 3]) = ("face", [25.0, 20.0, 5.0]);
const TOP: (&str, [f64; 3]) = ("face", [45.0, 10.0, 10.0]);
const FRONT: (&str, [f64; 3]) = ("face", [30.0, 0.0, 5.0]);

/// Every row of a result draws its own value (#44972): nothing before a click, then that value as
/// what it is, with the number of the panel, and nothing again once the row is clicked again.
#[test]
fn every_measured_value_draws_itself_and_hides_again() {
    use solidcraft_engine::MeasureDrawing as D;
    let mut h = rounded_plate();
    h.app.start("inspect.measure");
    let is: [(&str, fn(&D) -> bool); 5] = [
        ("beside", |d| matches!(d, D::Beside { .. })),
        ("across", |d| matches!(d, D::Across { .. })),
        ("arc", |d| matches!(d, D::Arc { .. })),
        ("edges", |d| matches!(d, D::Edges { .. })),
        ("face", |d| matches!(d, D::Face { .. })),
    ];
    for ((kind, at), rows) in [
        (LONG_EDGE, vec![("60.000 mm", "beside")]),
        (CORNER_ARC, vec![("⌀10.000 mm", "across"), ("R5.000 mm", "across"), ("7.854 mm", "edges"), ("90.00°", "arc")]),
        (HOLE_WALL, vec![("⌀10.000 mm", "across"), ("R5.000 mm", "across"), ("31.416 mm", "edges"), ("314.159 mm²", "face")]),
        (TOP, vec![("2316.095 mm²", "face"), ("229.270 mm", "edges"), ("197.854 mm", "edges"), ("31.416 mm", "edges")]),
    ] {
        let items = vec![plate_pick(&h, kind, at)];
        measure_only(&mut h, items);
        h.call("ui.view", json!({"view":"iso"}));
        h.call("ui.view", json!({"view":"fit"}));
        assert!(!label_shown() && drawn_as(&h).is_none(), "{kind} at {at:?}: nothing clicked, nothing drawn");
        let measured = result(&h).clone();
        let mut last = String::new();
        for (k, (label, how)) in rows.into_iter().enumerate() {
            let row = format!("measure_item_0_{k}");
            choose(&mut h, &row);
            let drawing = drawn_as(&h).unwrap_or_else(|| panic!("{label} is drawn"));
            assert!(is.iter().any(|(name, fits)| *name == how && fits(&drawing)), "{label}: {how}, not {drawing:?}");
            let text = painted_text(&mut h);
            assert!(label_shown() && text.iter().any(|s| s == label), "{label}: {text:?}");
            choose(&mut h, &row);
            assert!(!label_shown() && drawn_as(&h).is_none(), "{label}: clicked again it hides");
            // Leave it on: the next row takes its place.
            choose(&mut h, &row);
            assert!(label_shown(), "{label}: and a third click shows it");
            last = row;
        }
        choose(&mut h, &last);
        assert_eq!(*result(&h), measured, "showing a value measures nothing new");
    }
}

/// A pair shows its distance as before; the angle's row draws the angle in its place, and the
/// distance's own row hides and shows it.
#[test]
fn a_pairs_distance_and_angle_rows_take_turns() {
    let mut h = rounded_plate();
    h.app.start("inspect.measure");
    let items = vec![plate_pick(&h, TOP.0, TOP.1), plate_pick(&h, FRONT.0, FRONT.1)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    // The panel lists a pair's own values too: the label is the second place that says one.
    let says = |h: &mut Harness, what: &str| painted_text(h).iter().filter(|s| *s == what).count();
    let numbered = || crate::scenario::rect_of("measure:item:1").is_some();
    assert!(label_shown() && numbered() && drawn_as(&h).is_none(), "the distance shows without a click");
    choose(&mut h, "angle");
    assert_eq!(says(&mut h, "90.000°"), 2, "the angle's label");
    let Some(solidcraft_engine::MeasureDrawing::Arc { mark, meets: true, .. }) = drawn_as(&h) else { panic!("an arc where they meet") };
    assert!(mark.centre.y.abs() < 1e-9 && (mark.centre.z - 10.0).abs() < 1e-9, "on the common edge: {mark:?}");
    choose(&mut h, "angle");
    assert!(!label_shown() && says(&mut h, "90.000°") == 1, "clicked again it hides, and the distance does not come back by itself");
    choose(&mut h, "distance");
    assert!(label_shown() && drawn_as(&h).is_none(), "the distance's row shows it");
    choose(&mut h, "distance");
    assert!(!label_shown(), "and hides it");
    // One item's own value, of a pair.
    choose(&mut h, "measure_item_0_0");
    assert_eq!(says(&mut h, "2316.095 mm²"), 1, "the row says it with its name");
    // Other picks start as they always did, with the distance.
    let items = vec![plate_pick(&h, TOP.0, TOP.1), plate_pick(&h, "face", [30.0, 20.0, 0.0])];
    measure_only(&mut h, items);
    assert!(says(&mut h, "10.000 mm") >= 2 && drawn_as(&h).is_none(), "{:?}", painted_text(&mut h));
}

/// The labels stay in the view in a small window, close up and looking straight along what they
/// are of, not under the Measure window, and each can be dragged away and put back.
#[test]
fn every_drawn_values_label_stays_in_the_view_and_drags_away() {
    let mut h = rounded_plate();
    h.app.start("inspect.measure");
    for ((kind, at), row, along) in
        [(LONG_EDGE, 0, "right"), (CORNER_ARC, 2, "front"), (CORNER_ARC, 3, "front"), (HOLE_WALL, 0, "right"), (TOP, 0, "front"), (TOP, 1, "top")]
    {
        // A fresh window each time: the value chosen last would show already.
        h.app.dialog = None;
        let items = vec![plate_pick(&h, kind, at)];
        measure_only(&mut h, items);
        choose(&mut h, &format!("measure_item_0_{row}"));
        let label = || crate::scenario::rect_of("measure:label").unwrap();
        for view in [along, "iso"] {
            h.call("ui.view", json!({"view":view}));
            h.call("ui.view", json!({"view":"fit"}));
            let view_rect = h.app.viewport.rect.unwrap();
            assert!(view_rect.contains_rect(label()), "{kind} {row} {view}: {:?} in {view_rect:?}", label());
        }
        let own = label();
        let from = own.left_top() + egui::vec2(6.0, 4.0);
        h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 90.0, "y1": from.y - 70.0, "steps": 6}));
        h.frames(2);
        assert!((label().min - own.min - egui::vec2(90.0, -70.0)).length() < 1.0, "{kind} {row}: follows the pointer");
        assert_eq!(measure_picks(&h), 1, "{kind} {row}: dragging picks nothing");
        let end = label();
        assert!(painted_leaders(&mut h).iter().any(|[_, b]| end.expand(0.1).contains(*b)), "{kind} {row}: a leader to the label");
        let at = label().center();
        h.call("ui.click", json!({"x": at.x, "y": at.y, "double": true}));
        h.frames(2);
        assert_eq!(label(), own, "{kind} {row}: a double-click puts it back");
        h.app.cam.distance = 8.0;
        h.frames(3);
        assert!(label_shown(), "{kind} {row}: close up");
        assert!(h.app.viewport.rect.unwrap().contains_rect(label()), "{kind} {row}: close up");
    }
    h.app.dialog = None;
    let top = vec![plate_pick(&h, TOP.0, TOP.1)];
    measure_only(&mut h, top);
    choose(&mut h, "measure_item_0_0");
    h.call("ui.resize", json!({"width": 800, "height": 600}));
    // The face runs under the window here, and the label of its value would too.
    h.call("ui.camera", json!({"yaw": -1.05, "pitch": 0.62, "distance": 125, "target": [30, 18, 5]}));
    h.frames(3);
    let (label, window) = (crate::scenario::rect_of("measure:label").unwrap(), h.app.viewport.dialog_rect.unwrap());
    assert!(h.app.viewport.rect.unwrap().contains_rect(label));
    assert!(!label.intersects(window), "{label:?} is under {window:?}");
}

/// The drawn value follows the design and the units: a wider hole's line reaches the new wall.
#[test]
fn a_drawn_value_follows_the_design_and_the_units() {
    let mut h = rounded_plate();
    h.app.start("inspect.measure");
    let items = vec![plate_pick(&h, HOLE_WALL.0, HOLE_WALL.1)];
    measure_only(&mut h, items);
    choose(&mut h, "measure_item_0_0");
    let ends = |h: &Harness| match drawn_as(h) {
        Some(solidcraft_engine::MeasureDrawing::Across { from, to }) => (from, to),
        other => panic!("{other:?}"),
    };
    let (from, to) = ends(&h);
    assert!((from.dist(to) - 10.0).abs() < 1e-9 && (to.z - 5.0).abs() < 1e-9, "{from:?} {to:?}");
    let cut = h.app.session.doc.features[1].id;
    h.app.run("timeline.edit", json!({"feature":cut,"set":{"radius":6}})).unwrap();
    h.frames(4);
    let (from, to) = ends(&h);
    assert!((from.dist(to) - 12.0).abs() < 1e-9 && (to.z - 5.0).abs() < 1e-9, "on the new wall: {from:?} {to:?}");
    assert!(painted_text(&mut h).iter().any(|s| s == "⌀12.000 mm"));
    let Kind::Measure { dual_units, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
    *dual_units = true;
    h.frames(2);
    let text = painted_text(&mut h);
    assert!(text.iter().any(|s| s.starts_with("⌀12.000 mm [") && s.contains("0.47")), "{text:?}");
}

/// Whether one of the drawn lines joins these two points of the model.
fn line_joins(h: &mut Harness, a: [f64; 3], b: [f64; 3]) -> bool {
    let lines = painted_spans(h);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let [a, b] = [a, b].map(|p| proj.to_screen(p.into()).unwrap());
    let near = |p: egui::Pos2, q: egui::Pos2| p.distance(q) < 1.0;
    lines.iter().any(|[p, q]| (near(*p, a) && near(*q, b)) || (near(*p, b) && near(*q, a)))
}

fn callout_rect(id: solidcraft_engine::doc::ids::ObjectId) -> Option<egui::Rect> {
    crate::scenario::rect_of(&format!("measure:callout:{id}"))
}

/// Keep, in the open Measure window, the value of the row `row` of `items`, and close it.
fn keep_row(h: &mut Harness, items: Vec<Sel>, row: &str) -> solidcraft_engine::doc::ids::ObjectId {
    h.app.start("inspect.measure");
    measure_only(h, items);
    press(h, &format!("measure:keep:{row}"));
    h.app.dialog = None;
    crate::kept_measurements::settle(h);
    h.app.session.doc.measurements.last().unwrap().id
}

/// #44973: what Keep keeps shows at once and stays when Measure is closed, drawn as what it is with
/// its name, and follows the design. A wider hole's line reaches the new rim, a suppressed one's
/// is gone and comes back.
#[test]
fn a_kept_diameter_shows_at_once_and_follows_the_hole() {
    let mut h = plate_pin_and_stop();
    h.app.run("browser.visibility", json!({"items": ["Pin", "Stop"], "visible": false})).unwrap();
    let steps = h.app.session.undo.len();
    let wall = face_of(&h, "Plate", [25.0, 20.0, 5.0]);
    let id = keep_row(&mut h, vec![wall], "measure_item_0_0");
    assert_eq!(h.app.session.undo.len(), steps + 1, "keeping and showing are one step");
    assert_painted(&mut h, &["Diameter 1 · ⌀10.000 mm"], &[]);
    assert!(line_joins(&mut h, [15.0, 20.0, 5.0], [25.0, 20.0, 5.0]), "across the hole: {:?}", painted_spans(&mut h));
    let label = callout_rect(id).unwrap();
    let held = crate::kept_measurements::hold(&h);
    {
        let _wait = held.lock().unwrap();
        h.app.run("timeline.edit", json!({"feature": "Hole", "set": {"radius": "6"}})).unwrap();
        h.frames(4);
        assert_painted(&mut h, &["Diameter 1 · Updating"], &["10.000 mm"]);
        assert!(painted_spans(&mut h).is_empty(), "no old drawing while it is measured");
        assert_eq!(callout_rect(id).unwrap().min, label.min, "its label waits where it was");
    }
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Diameter 1 · ⌀12.000 mm"], &["10.000 mm"]);
    assert!(line_joins(&mut h, [14.0, 20.0, 5.0], [26.0, 20.0, 5.0]), "on the new wall: {:?}", painted_spans(&mut h));
    h.app.run("timeline.suppress", json!({"features": ["Hole"], "suppressed": true})).unwrap();
    crate::kept_measurements::settle(&mut h);
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    assert!(painted_spans(&mut h).is_empty(), "no old drawing");
    assert_painted(&mut h, &["Diameter 1 · Not now", "Not now"], &["12.000 mm"]);
    h.app.run("timeline.suppress", json!({"features": ["Hole"], "suppressed": false})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert!(line_joins(&mut h, [14.0, 20.0, 5.0], [26.0, 20.0, 5.0]));
    assert!(callout_rect(id).is_some());
}

fn face_of(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
    let point = cad_values::Vec3::from(at);
    let st = crate::open_meshing::session_world(&h.app.session);
    let index = solidcraft_engine::doc::appearance::face_index_at(st.body(body).unwrap(), point).unwrap();
    Sel::Face { body: body.into(), index, point }
}

/// Every kind of kept value is drawn in its own way, and no label covers another.
#[test]
fn every_kept_value_is_drawn_as_what_it_is() {
    use solidcraft_engine::MeasureDrawing as D;
    let mut h = plate_pin_and_stop();
    let edge = plate_pick(&h, "edge", LONG_EDGE.1);
    let (top, front) = (face_of(&h, "Plate", TOP.1), face_of(&h, "Plate", FRONT.1));
    let (wall, pin) = (face_of(&h, "Plate", [25.0, 20.0, 5.0]), face_of(&h, "Pin", [24.9, 20.0, 5.0]));
    let drawn: [(Vec<Sel>, &str, fn(&D) -> bool); 5] = [
        (vec![wall.clone()], "measure_item_0_0", |d| matches!(d, D::Across { .. })),
        (vec![wall, pin], "distance_mm", |d| matches!(d, D::Span { .. })),
        (vec![edge], "measure_item_0_0", |d| matches!(d, D::Beside { .. })),
        (vec![top.clone(), front], "angle", |d| matches!(d, D::Arc { meets: true, .. })),
        (vec![top], "measure_item_0_0", |d| matches!(d, D::Face { .. })),
    ];
    let mut ids = Vec::new();
    for (items, row, is) in drawn {
        let id = keep_row(&mut h, items, row);
        let drawing = crate::kept_measurements::drawing(&h, id).unwrap_or_else(|| panic!("{row} is drawn"));
        assert!(is(&drawing), "{row}: {drawing:?}");
        ids.push(id);
    }
    h.frames(2);
    let view = h.app.viewport.rect.unwrap();
    let labels: Vec<_> = ids.iter().map(|id| callout_rect(*id).unwrap()).collect();
    for (i, label) in labels.iter().enumerate() {
        assert!(view.contains_rect(*label), "{i}: {label:?} in {view:?}");
        assert!(labels.iter().skip(i + 1).all(|other| !other.shrink(0.5).intersects(*label)), "{i}: {labels:?}");
    }
    // No line runs over a label: every label is painted after the last of them.
    let t = solidcraft_theme::Tokens::get();
    let shapes = painted_shapes(&mut h);
    let line = |s: &egui::Shape| matches!(s, egui::Shape::LineSegment { stroke, .. } if stroke.color == t.manipulator);
    let name = |s: &egui::Shape| matches!(s, egui::Shape::Text(text) if text.galley.text().contains(" 1 · "));
    let (last_line, first_name) = (shapes.iter().rposition(|s| line(&s.shape)), shapes.iter().position(|s| name(&s.shape)));
    assert!(last_line.unwrap() < first_name.unwrap(), "{last_line:?} {first_name:?}");
    // In a small window the plate runs under the Browser: the labels stay beside it.
    h.call("ui.resize", json!({"width": 800, "height": 600}));
    h.call("ui.camera", json!({"yaw": -1.05, "pitch": 0.62, "distance": 125, "target": [30, 18, 5]}));
    h.frames(3);
    let cards = crate::shell::left_panels(&h.app);
    assert!(!cards.is_empty());
    for id in &ids {
        let label = callout_rect(*id).unwrap();
        assert!(cards.iter().all(|card| !card.intersects(label)), "{label:?} is under {cards:?}");
    }
    // A command keeps without showing, unless it is asked to.
    let hole = json!([{"type": "face", "body": "Plate", "at": [25.0, 20.0, 5.0]}]);
    let quiet = h.app.run("measurement.add", json!({"value": "radius", "items": hole})).unwrap();
    assert!(quiet.get("show_callout").is_none(), "{quiet}");
    let shown = h.app.run("measurement.add", json!({"value": "radius", "items": hole, "show_callout": true})).unwrap();
    assert_eq!(shown["show_callout"], true);
    crate::kept_measurements::settle(&mut h);
    assert_painted(&mut h, &["Radius 2 · R5.000 mm"], &["Radius 1"]);
}

/// The Browser's eyes: one hides one drawing, the folder's hides them all and gives back what
/// showed, each label where it was. Every click is one step, and a saved design opens the same.
#[test]
fn the_browsers_eyes_hide_kept_drawings_and_keep_their_places() {
    let mut h = plate_pin_and_stop();
    let gap = vec![face_of(&h, "Pin", [24.9, 20.0, 5.0]), face_of(&h, "Plate", [25.0, 20.0, 5.0])];
    let pin = vec![face_of(&h, "Pin", [24.9, 20.0, 14.0])];
    let ids = [keep_row(&mut h, gap, "distance_mm"), keep_row(&mut h, pin, "measure_item_0_0")];
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    h.app.run("measurement.callout", json!({"measurement": ids[0], "visible": true, "position": [0.6, 0.7]})).unwrap();
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    let places = || ids.map(callout_rect);
    let [Some(first), Some(second)] = places() else { panic!("both show: {:?}", places()) };
    let row = format!("eye:measurement:{}", ids[0]);
    let steps = h.app.session.undo.len();
    press(&mut h, &row);
    crate::kept_measurements::settle(&mut h);
    assert_eq!(places(), [None, Some(second)], "its own eye");
    press(&mut h, "eye:measurements");
    crate::kept_measurements::settle(&mut h);
    assert_eq!(places(), [None, None], "the folder's eye");
    assert!(painted_spans(&mut h).is_empty());
    assert_eq!(h.app.session.doc.measurements.len(), 2, "hiding keeps the measurements");
    press(&mut h, "eye:measurements");
    crate::kept_measurements::settle(&mut h);
    assert_eq!(places(), [None, Some(second)], "the folder gives back what showed");
    press(&mut h, &row);
    crate::kept_measurements::settle(&mut h);
    assert_eq!(places(), [Some(first), Some(second)], "each where its label was");
    assert_eq!(h.app.session.undo.len(), steps + 4);
    for expected in [[None, Some(second)], [None, None], [None, Some(second)], [Some(first), Some(second)]] {
        h.app.run("edit.undo", json!({})).unwrap();
        crate::kept_measurements::settle(&mut h);
        assert_eq!(places(), expected);
    }
    // The folder hidden, a new one still shows: the folder comes back with it.
    press(&mut h, "eye:measurements");
    let hole = vec![face_of(&h, "Plate", [25.0, 20.0, 5.0])];
    let new = keep_row(&mut h, hole, "measure_item_0_0");
    assert!(callout_rect(new).is_some() && !h.app.session.folder_hidden(solidcraft_engine::MEASUREMENTS_FOLDER));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.folder_hidden(solidcraft_engine::MEASUREMENTS_FOLDER), "one step takes both back");
    h.app.run("edit.undo", json!({})).unwrap();

    h.app.run("measurement.callout", json!({"measurement": ids[1], "visible": false})).unwrap();
    let file = h.dir.join("kept-eyes.sc");
    for hidden in [false, true] {
        if hidden {
            crate::browser::toggle_folder(&mut h.app, solidcraft_engine::MEASUREMENTS_FOLDER);
        }
        h.app.run("file.save", json!({"path": file})).unwrap();
        h.app.run("doc.open", json!({"path": file})).unwrap();
        crate::kept_measurements::settle(&mut h);
        let shown = ids.map(|id| callout_rect(id).is_some());
        assert_eq!(shown, [!hidden, false], "the same ones show after opening");
    }
}

/// Turning the view with fifty shown measurements only projects them: nothing is measured or
/// worked out again.
#[test]
fn fifty_drawn_measurements_are_only_projected_when_the_view_turns() {
    let mut h = plate_pin_and_stop();
    h.app.dialog = None;
    let hole = json!([{"type": "face", "body": "Plate", "at": [25.0, 20.0, 5.0]}]);
    for _ in 0..50 {
        h.app.run("measurement.add", json!({"value": "diameter", "items": hole, "show_callout": true})).unwrap();
    }
    crate::kept_measurements::settle(&mut h);
    assert!(line_joins(&mut h, [15.0, 20.0, 5.0], [25.0, 20.0, 5.0]));
    let runs = crate::kept_measurements::runs(&h);
    for turn in 1..=10 {
        h.app.cam.yaw += 0.05 * f64::from(turn);
        h.frames(1);
        assert!(!crate::kept_measurements::measuring(&h));
    }
    assert_eq!(crate::kept_measurements::runs(&h), runs);
    assert!(line_joins(&mut h, [15.0, 20.0, 5.0], [25.0, 20.0, 5.0]), "and they turn with it");
}

/// What a label must stay clear of to be read and grabbed.
fn over_labels(h: &Harness) -> Vec<egui::Rect> {
    let layout = h.app.viewport.layout.as_ref().unwrap();
    let mut over = crate::shell::left_panels(&h.app);
    over.extend(&h.app.shell.cards);
    over.extend([layout.axis_view, layout.navigation]);
    over.retain(|r| r.is_positive());
    assert!(!h.app.shell.cards.is_empty() && over.len() >= 4, "ribbon, Browser, navigator and navigation bar: {over:?}");
    over
}

/// A new label lies clear of the ribbon, the Browser and the navigator, with a drawing and without,
/// and dragging can't put it under them.
#[test]
fn kept_labels_can_be_read_and_grabbed_in_a_small_window() {
    for size in [[1280, 720], [900, 600]] {
        let mut h = plate_pin_and_stop();
        h.call("ui.resize", json!({"width": size[0], "height": size[1]}));
        let hole = vec![face_of(&h, "Plate", [25.0, 20.0, 5.0])];
        let drawn = keep_row(&mut h, hole, "measure_item_0_0");
        let volume = json!({"value": "volume", "items": [{"type": "body", "body": "Pin"}], "show_callout": true});
        h.app.run("measurement.add", volume).unwrap();
        let plain = h.app.session.doc.measurements[1].id;
        // The hole under the ribbon, from where its label would lie there too.
        let at = |h: &Harness| {
            let view = h.app.viewport.rect.unwrap();
            crate::viewport::projection(&h.app, view).to_screen(cad_values::Vec3::new(20.0, 20.0, 5.0)).unwrap()
        };
        let ribbon = |h: &Harness| h.app.shell.cards.iter().any(|card| card.shrink(20.0).contains(at(h)));
        for down in 0..60 {
            let target = [30.0, 18.0, 5.0 - 2.0 * f64::from(down)];
            h.call("ui.camera", json!({"yaw": -1.05, "pitch": 0.62, "distance": 150, "target": target}));
            h.frames(1);
            if ribbon(&h) {
                break;
            }
        }
        assert!(ribbon(&h), "{size:?}: {:?} under {:?}", at(&h), h.app.shell.cards);
        crate::kept_measurements::settle(&mut h);
        assert!(crate::kept_measurements::drawing(&h, drawn).is_some() && crate::kept_measurements::drawing(&h, plain).is_none());
        let view = h.app.viewport.rect.unwrap();
        let clear = |h: &Harness, id, what: &str| {
            let label = callout_rect(id).unwrap();
            let over = over_labels(h);
            assert!(view.contains_rect(label) && over.iter().all(|r| !r.intersects(label)), "{size:?} {what}: {label:?} under {over:?}");
            label
        };
        for id in [drawn, plain] {
            clear(&h, id, "new");
            for (x, y) in [(view.center().x, view.top() + 20.0), (view.left() + 40.0, view.center().y), (view.right() - 20.0, view.top() + 60.0)] {
                h.frames(20);
                let from = clear(&h, id, "before a drag").center();
                h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": x, "y1": y, "steps": 6}));
                h.frames(2);
                let to = clear(&h, id, "dragged").center();
                assert!((to - from).length() > 5.0, "{size:?}: it was grabbed");
            }
            // One saved in another window, at any edge of it.
            for position in [[0.0, 0.0], [0.82, 0.0], [1.0, 0.0], [0.0, 0.5], [1.0, 1.0]] {
                h.app.run("measurement.callout", json!({"measurement": id, "visible": true, "position": position})).unwrap();
                h.frames(2);
                clear(&h, id, "saved");
            }
        }
    }
}

/// A label keeps clear of one the user has placed, also of one that comes after it in the list, and
/// of a label with no drawing.
#[test]
fn new_kept_labels_make_way_for_placed_ones() {
    let mut h = plate_pin_and_stop();
    let hole = vec![face_of(&h, "Plate", [25.0, 20.0, 5.0])];
    let first = keep_row(&mut h, hole, "measure_item_0_0");
    let mut labels = vec![first];
    for body in ["Pin", "Stop"] {
        let volume = json!({"value": "volume", "items": [{"type": "body", "body": body}], "show_callout": true});
        h.app.run("measurement.add", volume).unwrap();
        labels.push(h.app.session.doc.measurements.last().unwrap().id);
    }
    crate::kept_measurements::settle(&mut h);
    let apart = |what: &str| {
        let rects: Vec<_> = labels.iter().map(|id| callout_rect(*id).unwrap()).collect();
        for (i, rect) in rects.iter().enumerate() {
            assert!(rects.iter().skip(i + 1).all(|other| !other.shrink(0.5).intersects(*rect)), "{what}: {rects:?}");
        }
    };
    apart("new");
    // Each of the later ones dropped on the first one's place, which makes way.
    for id in &labels[1..] {
        h.frames(20);
        let (from, to) = (callout_rect(*id).unwrap().center(), callout_rect(first).unwrap().center());
        h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 6}));
        h.frames(2);
        assert!((callout_rect(*id).unwrap().center() - to).length() < 2.0, "it stays where it was put");
        apart("placed");
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
    }
    // The first one put where the others stand by themselves.
    let to = callout_rect(labels[1]).unwrap().center();
    let from = callout_rect(first).unwrap().center();
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": to.x, "y1": to.y, "steps": 6}));
    h.frames(2);
    apart("the first one placed");
    // Another window of the view has its own labels.
    let at = callout_rect(first).unwrap().center();
    assert!(crate::kept_measurements::label_at(&h.app, h.ctx.viewport_id(), at));
    assert!(!crate::kept_measurements::label_at(&h.app, egui::ViewportId::from_hash_of("another"), at));
}

/// Two blocks of `Long` × 20 × 10 mm (40 mm long), one on the other: 62.8 g of 7.85 g/cm³ under 21.6 g
/// of 2.7 g/cm³. Their centre of mass is at Z = (62.8 · 5 + 21.6 · 15)/84.4 = 7.559 mm, in the lower one.
fn heavy_and_light() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.change", json!({"name": "Long", "expression": "40 mm"})).unwrap();
    for (z, body, material, density) in [(0, "Lower", "Heavy", 7.85), (10, "Upper", "Light", 2.7)] {
        let block =
            json!({"length": "Long", "width": 20, "height": 10, "corner": [0, 0, z], "operation": "new_body", "body_name": body, "name": body});
        h.app.run("solid.box", block).unwrap();
        h.app.run("material.create", json!({"name": material, "density_g_cm3": density})).unwrap();
        h.app.run("material.assign", json!({"bodies": [body], "material": material})).unwrap();
    }
    h.call("ui.camera", json!({"yaw": -1.05, "pitch": 0.62, "distance": 125, "target": [20, 10, 10]}));
    h
}

/// Keep `values` of the whole design with the buttons of Properties, and close it.
fn keep_in_properties(h: &mut Harness, values: &[&str]) -> Vec<solidcraft_engine::doc::ids::ObjectId> {
    let before = h.app.session.doc.measurements.len();
    h.step(&json!({"start": "component.properties"})).unwrap();
    h.frames(5);
    for value in values {
        press(h, &format!("properties:keep_{value}"));
    }
    assert!(h.app.menu.props.is_some() && h.app.menu.props_measuring.is_none(), "the card stays, measured once");
    // Each shows at once, beside the card.
    crate::kept_measurements::settle(h);
    let card = crate::design_properties::window_rect(&h.app, &h.ctx).unwrap();
    for kept in h.app.session.doc.measurements.iter().skip(before) {
        let label = callout_rect(kept.id).unwrap();
        assert!(!label.shrink(0.5).intersects(card), "{}: {label:?} under {card:?}", kept.name);
    }
    h.step(&json!({"widget": "Close"})).unwrap();
    crate::kept_measurements::settle(h);
    h.app.session.doc.measurements.iter().skip(before).map(|m| m.id).collect()
}

/// The centre marks painted in the view: a ring round each point.
fn painted_centres(h: &mut Harness) -> Vec<egui::Pos2> {
    let t = solidcraft_theme::Tokens::view();
    let ring = |s: &egui::epaint::ClippedShape| match &s.shape {
        egui::Shape::Circle(c) if c.radius == 6.0 && c.stroke == egui::Stroke::new(1.6, t.accent) => Some(c.center),
        _ => None,
    };
    painted_shapes(h).iter().filter_map(ring).collect()
}

/// That the centre `id` alone is marked in the view, at `at` of the model.
#[track_caller]
fn assert_centre(h: &mut Harness, id: solidcraft_engine::doc::ids::ObjectId, at: [f64; 3]) {
    let Some(solidcraft_engine::MeasureDrawing::Point { at: drawn }) = crate::kept_measurements::drawing(h, id) else { panic!("a point") };
    assert!((drawn - cad_values::Vec3::from(at)).len() < 1e-3, "{drawn:?}, not {at:?}");
    let marks = painted_centres(h);
    let on = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(at.into()).unwrap();
    assert!(matches!(marks.as_slice(), [one] if one.distance(on) < 1.0), "{marks:?}, not at {on:?}");
}

/// #44982: a kept centre of mass is a point on the model, although it is inside a body, with its name
/// and its coordinates. It has the eye the others have, its label drags away from it, and it follows
/// the design.
#[test]
fn a_kept_centre_of_mass_shows_as_a_point_and_follows_the_design() {
    let mut h = heavy_and_light();
    let steps = h.app.session.undo.len();
    let [id] = keep_in_properties(&mut h, &["center_of_mass"])[..] else { panic!("one is kept") };
    assert_eq!(h.app.session.undo.len(), steps + 1, "keeping and showing are one step");
    assert_centre(&mut h, id, [20.0, 10.0, 638.0 / 84.4]);
    assert_painted(&mut h, &["Centre of mass 1 · (20.00, 10.00, 7.56) mm"], &[]);
    // The label goes where it is put, and the line to it still starts at the point.
    let from = callout_rect(id).unwrap().center();
    h.frames(20);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x - 60.0, "y1": from.y - 70.0, "steps": 6}));
    h.frames(2);
    assert!((callout_rect(id).unwrap().center() - from - egui::vec2(-60.0, -70.0)).length() < 1.0);
    assert!(h.app.session.doc.measurements[0].callout_position.is_some());
    assert_centre(&mut h, id, [20.0, 10.0, 638.0 / 84.4]);
    let mark = painted_centres(&mut h)[0];
    let leaders = painted_leaders(&mut h);
    assert!(leaders.iter().any(|[start, _]| start.distance(mark) < 1.0), "{leaders:?} from {mark:?}");
    // It follows a longer design, and a lighter block moves it.
    h.app.run("parameters.change", json!({"name": "Long", "expression": "60 mm"})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_centre(&mut h, id, [30.0, 10.0, 638.0 / 84.4]);
    h.app.run("material.assign", json!({"bodies": ["Lower"], "material": "Light"})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_centre(&mut h, id, [30.0, 10.0, 10.0]);
    assert_painted(&mut h, &["Centre of mass 1 · (30.00, 10.00, 10.00) mm"], &["7.56"]);
    // Not there while a block it is of is off.
    h.app.run("timeline.suppress", json!({"features": ["Upper"], "suppressed": true})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert_centre(&mut h, id, [30.0, 10.0, 5.0]);
    h.app.run("timeline.suppress", json!({"features": ["Lower"], "suppressed": true})).unwrap();
    crate::kept_measurements::settle(&mut h);
    assert!(painted_centres(&mut h).is_empty() && callout_rect(id).is_some(), "no body, no point");
    h.app.run("timeline.suppress", json!({"features": ["Lower", "Upper"], "suppressed": false})).unwrap();
    crate::kept_measurements::settle(&mut h);
    // The eye of its row in the Browser.
    press(&mut h, "fold:measurements");
    let eye = format!("eye:measurement:{id}");
    press(&mut h, &eye);
    crate::kept_measurements::settle(&mut h);
    assert!(painted_centres(&mut h).is_empty() && callout_rect(id).is_none());
    press(&mut h, &eye);
    crate::kept_measurements::settle(&mut h);
    assert_centre(&mut h, id, [30.0, 10.0, 10.0]);
}

/// The two centres are two points. A mass and what turns have no place on the model: a label alone, as
/// a volume. The Browser names each in words, and Properties shows no second mark for its own.
#[test]
fn only_the_centres_of_what_properties_keeps_have_a_place_on_the_model() {
    let mut h = heavy_and_light();
    let values = ["mass", "surface_area", "center_of_mass", "center_of_volume", "inertia", "principal_moments", "radii_of_gyration"];
    let ids = keep_in_properties(&mut h, &values);
    assert_eq!(ids.len(), values.len());
    for (id, value) in ids.iter().zip(values) {
        let point = matches!(crate::kept_measurements::drawing(&h, *id), Some(solidcraft_engine::MeasureDrawing::Point { .. }));
        assert_eq!(point, value.starts_with("center"), "{value}");
        assert!(callout_rect(*id).is_some(), "{value} has its label");
    }
    assert_eq!(painted_centres(&mut h).len(), 2);
    let labels: Vec<_> = ids.iter().map(|id| callout_rect(*id).unwrap()).collect();
    for (i, label) in labels.iter().enumerate() {
        assert!(labels.iter().skip(i + 1).all(|other| !other.shrink(0.5).intersects(*label)), "{i}: {labels:?}");
    }
    press(&mut h, "fold:measurements");
    crate::kept_measurements::settle(&mut h);
    let words = ["Mass", "Area", "Center of mass", "Center of volume", "Moment of inertia", "Principal moments", "Radii of gyration"];
    assert_painted(&mut h, &words, &["center_of", "surface_area", "radii_of", "principal_moments"]);
}
