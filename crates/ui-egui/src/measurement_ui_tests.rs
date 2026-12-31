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

/// Inspect the actual painted text, including the viewport labels (which are not widgets).
fn painted_text(h: &mut Harness) -> Vec<String> {
    // Continue the harness clock (a hair on) so egui's input history never sees time go backwards.
    let time = h.ctx.input(|i| i.time) + 1e-4;
    let raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
        time: Some(time),
        ..Default::default()
    };
    let mut output = h.ctx.run_ui(raw, |ui| h.app.ui(ui));
    output.textures_delta.clear();
    output.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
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

/// Measure of two circles on XY, radius 3 at the origin and radius 5 at (30, 40): 50 mm between the
/// centres, 42 mm at the closest and 58 mm at the farthest.
fn two_circles_measured() -> Harness {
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
    h
}

#[test]
fn measurement_axis_distances_follow_the_upstream_centre_min_and_max_choices() {
    let mut h = two_circles_measured();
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
        // Under the pointer a distance is shown without its offsets (#44920).
        h.call("ui.move", json!({"x":5,"y":5}));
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

/// The frame Measure's offsets follow, as picked.
fn frame_pick(h: &Harness) -> Option<Sel> {
    h.app.dialog.as_ref().unwrap().inputs.get(1).and_then(|i| i.items.first()).cloned()
}

/// What the rows of the panel show: each row's name with its value.
fn shown_rows(h: &mut Harness, rows: &[(&str, &str)]) {
    let texts = painted_text(h);
    for (name, value) in rows {
        assert!(texts.iter().any(|t| t == name) && texts.iter().any(|t| t == value), "{name} {value}: {texts:?}");
    }
}

/// Two faces of one placed part offer its axes as the frame (#43155, #44921). The plate is 4 mm
/// thick, and turned 30° about Y its top's middle (0, 0, 4) stands at (2, 0, 2√3).
#[test]
fn measure_offers_the_axes_of_the_part_both_faces_are_on() {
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
    h.frames(5);
    let before = result(&h).clone();
    shown_rows(&mut h, &[("ΔX", "2.000 mm"), ("ΔZ", "3.464 mm")]);
    // Drawn again at the size of the window, for the places of its buttons.
    h.frames(3);
    // Taken while the field waits for a pick: the next click measures again all the same.
    press(&mut h, "dialog:measure.offsets_along");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    press(&mut h, "measure:part_axes");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
    let path = vec![made["occurrence"].as_u64().unwrap()];
    assert_eq!(frame_pick(&h), Some(Sel::Occurrence { path: path.clone() }));
    let name = h.app.session.occurrence_placement(&path).unwrap().name;
    // The rows of the frame are reached by scrolling the panel, in a small window too.
    for size in [json!({"width":1280,"height":720}), json!({"width":960,"height":600})] {
        h.call("ui.resize", size);
        frame_rows_in_reach(&mut h, &[&format!("{name} ΔX"), "0.000 mm", &format!("{name} ΔZ"), "-4.000 mm"]);
    }
    h.call("ui.resize", json!({"width":1280,"height":720}));
    h.frames(5);
    let texts = painted_text(&mut h);
    assert!(texts.iter().any(|t| t == "X: 0.000 mm"), "a zero in the view has no sign: {texts:?}");
    assert!(!texts.iter().any(|t| t == "ΔX"), "the rows follow the frame alone: {texts:?}");
    for key in ["distance_mm", "from", "to", "delta"] {
        assert_eq!(result(&h)[key], before[key], "{key} is the world's");
    }
    assert!(crate::scenario::rect_of("measure:part_axes").is_none(), "the offer is taken");
    // The field emptied: the world again.
    h.frames(3);
    let at = crate::scenario::rect_of("dialog:body:viewport").unwrap().center();
    h.call("ui.scroll", json!({"x":at.x,"y":at.y,"delta":1000}));
    h.frames(28);
    press(&mut h, "dialog:clear:measure.offsets_along");
    assert_eq!(*result(&h), before);
    shown_rows(&mut h, &[("ΔX", "2.000 mm"), ("ΔZ", "3.464 mm")]);
}

/// The three rows of a component's axes, scrolled to in the panel, show the `labels` inside it.
fn frame_rows_in_reach(h: &mut Harness, labels: &[&str]) {
    use crate::scenario::rect_of;
    h.frames(5);
    let body = rect_of("dialog:body:viewport").unwrap();
    let cell = |key: &str| rect_of(&format!("dialog:report:{key}")).unwrap();
    let delta = body.center().y - cell("frame_0").union(cell("frame_2")).center().y;
    h.call("ui.scroll", json!({"x":body.center().x,"y":body.center().y,"delta":delta}));
    h.frames(28);
    h.call("ui.move", json!({"x":5,"y":5}));
    h.frames(3);
    let shown: Vec<_> = h
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if s.clip_rect.intersect(body).contains(t.pos + t.galley.size() * 0.5) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    for label in labels {
        assert!(shown.iter().any(|t| t == label), "{label}: {shown:?}");
    }
    assert!(!shown.iter().any(|t| t == "-0.000 mm"), "{shown:?}");
}

/// Two corners 30, 40 and 12 mm apart on one post, and an empty component `Bracket` at (10, 0, 0)
/// turned 90° about Z, with Measure open on the two corners.
fn post_and_a_turned_bracket() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.language = "en".into();
    h.app.run("solid.box", json!({"length":30,"width":40,"height":12,"corner":[0,0,0],"body_name":"Post"})).unwrap();
    let id = h.app.run("component.create", json!({"name":"Bracket","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":id,"axis":[0,0,1],"angle":"90 deg","translate":[10,0,0],"capture":true})).unwrap();
    h.app.session.selection = [[0., 0., 0.], [30., 40., 12.]].into_iter().map(|p| Sel::Vertex { body: "Post".into(), point: p.into() }).collect();
    h.app.start("inspect.measure");
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(3);
    (h, id)
}

/// Offsets along a frame picked in the Browser or in the view (#44921): the rows and the path in
/// the view follow it, the distance stays, and the next click measures again.
#[test]
fn measure_offsets_follow_a_frame_picked_in_the_browser_and_in_the_view() {
    let (mut h, id) = post_and_a_turned_bracket();
    let labels = |h: &mut Harness| painted_text(h);
    let texts = labels(&mut h);
    assert!(texts.contains(&"World".into()) && texts.contains(&"X: 30.00 mm".into()), "{texts:?}");
    press(&mut h, "dialog:measure.offsets_along");
    press(&mut h, &format!("row:occurrence:{id}"));
    h.frames(3);
    assert_eq!(frame_pick(&h), Some(Sel::Occurrence { path: vec![id] }));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the next click measures again");
    let texts = labels(&mut h);
    for text in ["Bracket:1 ΔX", "X: 40.00 mm", "Y: -30.00 mm", "Z: 12.00 mm", "51.42 mm"] {
        assert!(texts.iter().any(|t| t == text), "{text}: {texts:?}");
    }
    assert!(crate::scenario::handle_at("measure:frame").is_some(), "the view shows the frame");
    // The top of the post, picked in the view: 12 mm square to it and 50 mm along it.
    h.call("ui.view", json!({"view":"top"}));
    h.frames(3);
    press(&mut h, "dialog:measure.offsets_along");
    h.step(&json!({"click":{"world":[20, 10, 12]}})).unwrap();
    h.frames(3);
    assert!(matches!(frame_pick(&h), Some(Sel::Face { .. })), "{:?}", frame_pick(&h));
    let texts = labels(&mut h);
    for text in ["Square: 12.00 mm", "Along: 50.00 mm", "51.42 mm"] {
        assert!(texts.iter().any(|t| t == text), "{text}: {texts:?}");
    }
}

/// [`post_and_a_turned_bracket`]'s frames of each kind: the turned component, the post's flat top and
/// its top edge along X, each with the ends of its offsets' handles in the order of their rows.
fn frames_of_the_post(h: &Harness, id: u64) -> [(Sel, &'static [&'static str]); 3] {
    let world = crate::open_meshing::session_world(&h.app.session);
    let post = world.body("Post").unwrap();
    let top = cad_values::Vec3::new(20., 10., 12.);
    let face = solidcraft_engine::doc::appearance::face_index_at(post, top).unwrap();
    let edge = cad_values::Vec3::new(15., 0., 12.);
    let index = post.mesh().edges.iter().position(|e| e.windows(2).any(|w| edge.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap();
    [
        (Sel::Occurrence { path: vec![id] }, &["x", "y", "z"]),
        (Sel::Face { body: "Post".into(), index: face, point: top }, &["square", "along"]),
        (Sel::Edge { body: "Post".into(), index, point: edge }, &["along", "across"]),
    ]
}

/// The labels in the view with the pointer on a row, or on none: the distance's, then those of `keys`.
fn frame_labels_at(h: &mut Harness, row: Option<&str>, keys: &[&str]) -> Vec<Option<egui::Rect>> {
    let _ = point_at(h, row);
    let handles = keys.iter().map(|key| format!("measure:label:{key}"));
    std::iter::once("measure:label".to_owned()).chain(handles).map(|handle| crate::scenario::rect_of(&handle)).collect()
}

/// `all` as the view has it with the offset `i` alone beside the distance, or with none.
fn alone(all: &[Option<egui::Rect>], i: Option<usize>) -> Vec<Option<egui::Rect>> {
    all.iter().enumerate().map(|(k, rect)| rect.filter(|_| k == 0 || Some(k) == i.map(|i| i + 1))).collect()
}

/// Pointing at a row works along a picked frame as along the world (#44920, #44921): Distance hides
/// the offsets and an offset's row hides the others, with three of them and with two.
#[test]
fn pointing_at_a_row_shows_that_offset_of_a_picked_frame() {
    let (mut h, id) = post_and_a_turned_bracket();
    h.call("ui.resize", json!({"width":1600,"height":1000}));
    for (pick, keys) in frames_of_the_post(&h, id) {
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![pick.clone()];
        h.frames(4);
        let all = frame_labels_at(&mut h, None, keys);
        assert!(all.iter().all(Option::is_some), "{pick:?}: {all:?}");
        assert_eq!(frame_labels_at(&mut h, Some("distance"), keys), alone(&all, None), "{pick:?}");
        for i in 0..keys.len() {
            assert_eq!(frame_labels_at(&mut h, Some(&format!("frame_{i}")), keys), alone(&all, Some(i)), "{pick:?}: {}", keys[i]);
        }
        assert_eq!(frame_labels_at(&mut h, None, keys), all, "{pick:?}");
    }
}

/// **Show offsets in view** hides a picked frame's offsets too (#44920, #44921); their rows stay, and
/// pointing at one still shows it.
#[test]
fn the_offsets_switch_in_measure_holds_for_a_picked_frame() {
    let (mut h, id) = post_and_a_turned_bracket();
    h.call("ui.resize", json!({"width":1600,"height":1000}));
    for (pick, keys) in frames_of_the_post(&h, id) {
        h.app.dialog.as_mut().unwrap().inputs[1].items = vec![pick.clone()];
        h.frames(4);
        let all = frame_labels_at(&mut h, None, keys);
        press(&mut h, "measure:axis_distances");
        assert!(!h.app.preferences.measure_axis_distances);
        assert_eq!(frame_labels_at(&mut h, None, keys), alone(&all, None), "{pick:?}");
        for i in 0..keys.len() {
            assert_eq!(frame_labels_at(&mut h, Some(&format!("frame_{i}")), keys), alone(&all, Some(i)), "{pick:?}: {}", keys[i]);
        }
        press(&mut h, "measure:axis_distances");
        assert_eq!(frame_labels_at(&mut h, None, keys), all, "{pick:?}");
    }
}

/// #44921: a frame that is gone is said, and the offsets don't go back to the world's unasked.
#[test]
fn measure_says_that_its_frame_is_gone() {
    let (mut h, id) = post_and_a_turned_bracket();
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Occurrence { path: vec![id] }];
    h.frames(3);
    h.app.run("component.delete", json!({"component":"Bracket"})).unwrap();
    h.frames(3);
    let texts = painted_text(&mut h);
    assert!(texts.iter().any(|t| t.starts_with("No offsets: ")), "{texts:?}");
    assert!(!texts.iter().any(|t| t == "ΔX" || t.starts_with("X: ")), "{texts:?}");
    assert!(texts.iter().any(|t| t == "51.42 mm"), "the distance is still there: {texts:?}");
    assert_eq!(frame_pick(&h), Some(Sel::Occurrence { path: vec![id] }));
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

/// The labels in the view: the distance's, then X, Y and Z's.
fn drawn_labels() -> [Option<egui::Rect>; 4] {
    ["measure:label", "measure:label:x", "measure:label:y", "measure:label:z"].map(crate::scenario::rect_of)
}

/// Puts the pointer on a row of the panel, or away from all of them, and returns the labels then
/// drawn in the view.
fn point_at(h: &mut Harness, row: Option<&str>) -> [Option<egui::Rect>; 4] {
    let at = row.map_or(egui::pos2(5., 5.), |row| crate::scenario::rect_of(&format!("dialog:report:{row}")).unwrap().center());
    h.call("ui.move", json!({"x": at.x, "y": at.y}));
    h.frames(3);
    drawn_labels()
}

/// With the pointer on Distance the view shows the distance alone (#44920); every label is back in
/// its place, a dragged one too, when the pointer leaves.
#[test]
fn hovering_the_distance_row_hides_its_offsets_until_the_pointer_leaves() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 12.]);
    h.frames(4);
    let from = drawn_labels()[2].unwrap().left_top() + egui::vec2(6., 4.);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 90., "y1": from.y - 70., "steps": 6}));
    let all = point_at(&mut h, None);
    assert!(all.iter().all(Option::is_some), "{all:?}");
    assert_eq!(point_at(&mut h, Some("distance")), [all[0], None, None, None]);
    let texts = painted_text(&mut h);
    assert!(!texts.iter().any(|t| ["X: ", "Y: ", "Z: "].iter().any(|axis| t.starts_with(axis))), "{texts:?}");
    assert_eq!(point_at(&mut h, Some("ΔY")), [all[0], None, all[2], None]);
    assert_eq!(point_at(&mut h, None), all);
}

/// Pointing at Center distance, Min or Max shows that distance alone without choosing it (#44920).
#[test]
fn hovering_a_distance_of_two_circles_shows_it_while_another_stays_chosen() {
    let mut h = two_circles_measured();
    let [x, y] = h.widget("Min").unwrap();
    h.call("ui.click", json!({"x": x, "y": y}));
    let chosen = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Measure { show, .. } => *show,
        _ => panic!("expected the Measure dialog"),
    };
    let own = |h: &mut Harness| {
        let texts = painted_text(h);
        // The view's label is painted with the panel's rows, so count what is painted twice.
        [50., 42., 58.].map(|mm| texts.iter().filter(|t| **t == crate::prefs::show_mm(&h.app, mm, 1)).count())
    };
    let all = point_at(&mut h, None);
    assert!(all.iter().all(Option::is_some));
    assert_eq!(own(&mut h), [1, 2, 1], "Min is chosen and in the view");
    for (row, painted) in [("center_distance", [2, 1, 1]), ("distance_mm", [1, 2, 1]), ("max", [1, 1, 2])] {
        let drawn = point_at(&mut h, Some(row));
        assert!(drawn[0].is_some() && drawn[1..].iter().all(Option::is_none), "{row}: {drawn:?}");
        assert_eq!(own(&mut h), painted, "{row}");
        assert_eq!(chosen(&h), Some(crate::dialogs::Shown::Min), "{row}: pointing chooses nothing");
    }
    assert_eq!(point_at(&mut h, None), all);
}

/// The switch in Measure is the one in Preferences (#44920): it hides the three offsets in the view,
/// not their rows, and a row still shows its own while the pointer is on it.
#[test]
fn the_offsets_switch_in_measure_is_the_preference_and_keeps_the_rows() {
    let mut h = vertex_measurement([0., 0., 0.], [3., 4., 12.]);
    let all = point_at(&mut h, None);
    press(&mut h, "measure:axis_distances");
    assert!(!h.app.preferences.measure_axis_distances);
    assert_eq!(point_at(&mut h, None), [all[0], None, None, None]);
    assert_eq!(point_at(&mut h, Some("ΔZ")), [all[0], None, None, all[3]], "the rows stay, and Z shows in its own place");
    assert_eq!(point_at(&mut h, Some("distance")), [all[0], None, None, None]);
    assert_eq!(point_at(&mut h, None), [all[0], None, None, None]);
    let mut restarted = crate::SolveApp::new(Default::default(), Default::default());
    restarted.load_prefs(&h.app.prefs());
    assert!(!restarted.preferences.measure_axis_distances, "the choice is remembered");
    // Turned on in Preferences, it is on in Measure, where the next click turns it off again.
    h.call("ui.prefs", json!({"open": "Tools", "measure_axis_distances": true}));
    h.call("ui.prefs", json!({"button": "ok"}));
    assert_eq!(point_at(&mut h, None), all);
    press(&mut h, "measure:axis_distances");
    assert!(!h.app.preferences.measure_axis_distances);
    // Turned on in Measure while Preferences is open: a save then writes it, and Cancel keeps it.
    h.call("ui.prefs", json!({"open": "Tools"}));
    h.frames(3);
    press(&mut h, "measure:axis_distances");
    assert!(h.app.preferences.measure_axis_distances);
    let held = crate::prefs::held_overlay(&h.app).expect("Preferences is open");
    assert_eq!(held["preferences"]["measure_axis_distances"], json!(true));
    h.call("ui.prefs", json!({"button": "cancel"}));
    assert!(h.app.preferences.measure_axis_distances);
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
    let mut text = painted_text(&mut h);
    // The last rows, below the table, are reached by scrolling the panel.
    h.frames(3);
    let body = crate::scenario::rect_of("dialog:body:viewport").unwrap().center();
    h.call("ui.scroll", json!({"x":body.x,"y":body.y,"delta":-1000}));
    h.frames(28);
    text.extend(painted_text(&mut h));
    for want in ["1654.10 mm⁴", "6654.10 mm⁴", "Centroid  10.00 mm, 5.00 mm, 5.00 mm", "X axis  1.0000, 0.0000, 0.0000"] {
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
        if row == "max" {
            // The last row of the distances' own list is reached by scrolling it.
            let at = crate::scenario::handle_at("measure:keep:distance_mm").unwrap();
            h.call("ui.scroll", json!({"x":at[0],"y":at[1],"delta":-200}));
            h.frames(28);
        }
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
    let index = {
        let st = crate::open_meshing::session_world(&h.app.session);
        let mesh = st.body("Plate").unwrap().mesh();
        mesh.edges.iter().position(|e| e.windows(2).any(|w| point.dist_to_segment(w[0], w[1]) < 1e-6)).unwrap()
    };
    pick(&mut h, Sel::Edge { body: "Plate".into(), index, point });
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
