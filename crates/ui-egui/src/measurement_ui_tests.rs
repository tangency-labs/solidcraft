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

/// The arrowheads painted in the view: each one's tip and the middle of its back, on screen.
fn painted_arrows(h: &mut Harness) -> Vec<[egui::Pos2; 2]> {
    painted_arrows_in(h, solidcraft_theme::Tokens::get().manipulator)
}

/// The arrowheads painted in the colour `ink`.
fn painted_arrows_in(h: &mut Harness, ink: egui::Color32) -> Vec<[egui::Pos2; 2]> {
    let arrow = |s: &egui::epaint::ClippedShape| match &s.shape {
        egui::Shape::Path(path) if path.closed && path.fill == ink => match path.points.as_slice() {
            [tip, left, right] => Some([*tip, *left + (*right - *left) * 0.5]),
            _ => None,
        },
        _ => None,
    };
    painted_shapes(h).iter().filter_map(arrow).collect()
}

/// Whether the label or number `handle` lies over one of `arrows`, whose heads are 12 long and 8 wide.
fn covers_an_arrowhead(handle: &str, arrows: &[[egui::Pos2; 2]]) -> bool {
    let rect = crate::scenario::rect_of(handle).unwrap();
    arrows.iter().any(|[tip, back]| egui::Rect::from_two_pos(*tip, *back).expand(4.0).intersects(rect))
}

/// The dots painted at the ends of measured lines, on screen.
fn painted_dots(h: &mut Harness) -> Vec<egui::Pos2> {
    let ink = solidcraft_theme::Tokens::get().manipulator;
    let dot = |s: &egui::epaint::ClippedShape| match &s.shape {
        egui::Shape::Circle(c) if c.fill == ink && c.radius == 3.5 => Some(c.center),
        _ => None,
    };
    painted_shapes(h).iter().filter_map(dot).collect()
}

/// Where points in space are on screen.
fn on_screen<const N: usize>(h: &mut Harness, points: [cad_values::Vec3; N]) -> [egui::Pos2; N] {
    points.map(|p| {
        let r = h.call("ui.at", json!({"world":[p.x, p.y, p.z]}))["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    })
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
    assert!(measured["distance_mm"].as_f64().unwrap() < 50. && measured["max"].as_f64().unwrap() > 50.);

    for (label, distance, from, to) in [
        ("Center to center", "center_distance", "center_from", "center_to"),
        ("Min", "distance_mm", "from", "to"),
        ("Max", "max", "max_from", "max_to"),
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

/// The arrowheads' tips are on `a` and `b` as the view has them now, and no dot is left there.
fn assert_arrows_at(h: &mut Harness, a: cad_values::Vec3, b: cad_values::Vec3, what: &str) {
    let want = on_screen(h, [a, b]);
    let arrows = painted_arrows(h);
    let [first, second] = arrows.as_slice() else { panic!("{what}: two arrowheads, not {arrows:?}") };
    for ([tip, back], end) in [first, second].into_iter().zip(want) {
        assert!(tip.distance(end) < 0.1, "{what}: the tip {tip:?} is on the measured point {end:?}");
        assert!((tip.distance(*back) - 12.0).abs() < 0.01, "{what}: {tip:?} {back:?}");
    }
    assert!(painted_dots(h).is_empty(), "{what}: arrowheads instead of dots");
}

/// Measure's "Arrowheads at the ends" option (#37701): the measured line has dots until it is
/// ticked, then an arrowhead whose tip stays on each measured point from every side, with the
/// label dragged away and in other units, and dots again once it is cleared. The picks, the
/// measurement and the design stay as they are.
#[test]
fn arrowheads_mark_the_ends_of_a_measured_distance() {
    let (a, b) = (cad_values::Vec3::new(0., 0., 0.), cad_values::Vec3::new(-3., 4., -12.));
    let mut h = vertex_measurement(a.into(), b.into());
    h.call("ui.view", json!({"view":"iso"}));
    h.frames(3);
    let (dots, texts) = (painted_dots(&mut h), painted_text(&mut h));
    assert!(on_screen(&mut h, [a, b]).iter().zip(&dots).all(|(p, q)| p.distance(*q) < 0.1) && dots.len() == 2, "{dots:?}");
    assert!(painted_arrows(&mut h).is_empty(), "dots at first");
    let (measured, picks) = (result(&h).clone(), h.call("ui.selection", json!({}))["result"].clone());
    let design = serde_json::to_string(&*h.app.session.doc).unwrap();

    h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
    h.frames(3);
    for view in ["iso", "front", "right", "top", "bottom"] {
        h.call("ui.view", json!({"view":view}));
        assert_arrows_at(&mut h, a, b, view);
        assert_span_joins(&mut h, a, b, view);
    }
    h.call("ui.view", json!({"view":"iso"}));
    let [pa, pb] = on_screen(&mut h, [a, b]);
    let arrows = painted_arrows(&mut h);
    assert!(arrows[0][1].distance(pb) < pa.distance(pb) && arrows[1][1].distance(pa) < pa.distance(pb), "between the points, pointing out");

    let from = crate::scenario::rect_of("measure:label").unwrap().left_top() + egui::vec2(6.0, 4.0);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x + 180.0, "y1": from.y - 130.0, "steps": 6}));
    h.frames(2);
    assert_arrows_at(&mut h, a, b, "label dragged away");
    h.call("ui.view", json!({"view":"front"}));
    assert_arrows_at(&mut h, a, b, "label dragged away, view turned");
    h.call("ui.view", json!({"view":"iso"}));
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    h.frames(3);
    assert!(painted_text(&mut h).iter().any(|s| s.contains("mm") && s.contains("in")), "both units");
    assert_arrows_at(&mut h, a, b, "both units");
    h.step(&json!({"click":{"handle":"measure:dual_units"}})).unwrap();
    assert_eq!(*result(&h), measured, "arrowheads measure nothing new");
    assert_eq!(h.call("ui.selection", json!({}))["result"], picks, "and pick nothing");
    assert_eq!(serde_json::to_string(&*h.app.session.doc).unwrap(), design, "and are no part of the design");

    let label = crate::scenario::rect_of("measure:label").unwrap().center();
    h.call("ui.click", json!({"x": label.x, "y": label.y, "double": true}));
    h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
    h.frames(3);
    assert_eq!((painted_dots(&mut h), painted_text(&mut h)), (dots, texts), "cleared, the view is as it was");
    assert!(painted_arrows(&mut h).is_empty());
}

/// A span too short on screen for two arrowheads takes them from outside, pointing in, with the
/// pick numbers past them. A span with no length on screen, seen end-on or measured as 0, keeps
/// its dots.
#[test]
fn arrowheads_of_a_short_distance_point_in_from_outside() {
    let (a, b) = (cad_values::Vec3::new(0., 0., 0.), cad_values::Vec3::new(-3., 0., 0.));
    let mut h = vertex_measurement(a.into(), b.into());
    h.call("ui.view", json!({"view":"front"}));
    h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
    h.app.preferences.measure_axis_distances = false;
    // 3 mm on `span` pixels, either side of the shortest that holds both arrowheads (30 px).
    for (span, outside) in [(60.0, false), (32.0, false), (28.0, true), (12.0, true), (3.0, true)] {
        let [pa, pb] = on_screen(&mut h, [a, b]);
        h.app.cam.distance *= f64::from(pa.distance(pb)) / span;
        h.frames(3);
        let what = format!("{span} px");
        assert_arrows_at(&mut h, a, b, &what);
        let [pa, pb] = on_screen(&mut h, [a, b]);
        assert!((f64::from(pa.distance(pb)) - span).abs() < 0.5, "{what}: {pa:?} {pb:?}");
        let arrows = painted_arrows(&mut h);
        let line = painted_spans(&mut h)[0];
        for ([tip, back], (own, other, drawn)) in arrows.iter().zip([(pa, pb, line[0]), (pb, pa, line[1])]) {
            assert_eq!(back.distance(other) > tip.distance(other), outside, "{what}: {tip:?} {back:?}");
            let past = if outside { 21.6 } else { 0.0 };
            assert!((drawn.distance(own) - past).abs() < 0.1, "{what}: the line runs {} past its end", drawn.distance(own));
        }
        for (n, k) in [("1", 0), ("2", 1)] {
            let number = crate::scenario::rect_of(&format!("measure:item:{n}")).unwrap();
            assert!(
                !number.contains(arrows[k][0]) && !number.contains(arrows[k][1]) && !number.contains(line[k]),
                "{what}: {n} covers its arrowhead"
            );
        }
        for handle in ["measure:label", "measure:item:1", "measure:item:2"] {
            assert!(!covers_an_arrowhead(handle, &arrows), "{what}: {handle} covers an arrowhead");
        }
    }
    // Dragged from where it rests, clear of the arrowheads, the label follows the pointer and then
    // stays there with the arrowheads on or off.
    let rest = crate::scenario::rect_of("measure:label").unwrap();
    let from = rest.left_top() + egui::vec2(6.0, 4.0);
    h.call("ui.drag", json!({"x0": from.x, "y0": from.y, "x1": from.x - 90.0, "y1": from.y - 70.0, "steps": 6}));
    h.frames(2);
    let moved = crate::scenario::rect_of("measure:label").unwrap();
    assert!((moved.min - rest.min - egui::vec2(-90.0, -70.0)).length() < 1.0, "{rest:?} {moved:?}");
    for _ in 0..2 {
        h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
        h.frames(3);
        assert_eq!(crate::scenario::rect_of("measure:label").unwrap(), moved, "a label moved by hand stays");
    }
    h.call("ui.view", json!({"view":"right"}));
    h.frames(3);
    assert!(painted_arrows(&mut h).is_empty(), "seen end-on");
    assert_eq!(painted_dots(&mut h).len(), 2, "seen end-on");

    let vertex = |body: &str| Sel::Vertex { body: body.into(), point: a };
    h.app.run("solid.box", json!({"length":3,"width":4,"height":2,"corner":[0,0,0],"operation":"new","body_name":"Next"})).unwrap();
    measure_only(&mut h, vec![vertex("Box"), vertex("Next")]);
    h.call("ui.view", json!({"view":"iso"}));
    assert_eq!(result(&h)["distance_mm"], json!(0.0));
    assert!(painted_arrows(&mut h).is_empty(), "no length, no arrowheads");
    assert_eq!(painted_dots(&mut h).len(), 2, "no length, the dots stay");
}

/// The same option draws a circle's diameter with an arrowhead on each side of the rim and its
/// radius with one on the rim (ISO 129-1), whose centre keeps the dot. With no size chosen there
/// is no line and no option.
#[test]
fn arrowheads_mark_a_circles_diameter_and_radius_on_the_rim() {
    let mut h = plate_with_a_hole(false);
    let items = vec![rim(&h, cad_values::Vec3::new(10.0, 5.0, 5.0), 2.0)];
    measure_only(&mut h, items);
    h.call("ui.view", json!({"view":"iso"}));
    h.call("ui.view", json!({"view":"fit"}));
    assert!(crate::scenario::handle_at("measure:arrows").is_none(), "nothing drawn, nothing to choose");
    choose(&mut h, "diameter");
    let label = crate::scenario::rect_of("measure:label").unwrap();
    h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
    h.frames(3);
    let (_, a, b) = circle_ends(&h).unwrap();
    assert_arrows_at(&mut h, a, b, "diameter");
    assert_eq!(crate::scenario::rect_of("measure:label").unwrap(), label, "the label keeps its place");
    choose(&mut h, "radius");
    let (_, centre, on_rim) = circle_ends(&h).unwrap();
    let [at_centre, at_rim] = on_screen(&mut h, [centre, on_rim]);
    let (arrows, dots) = (painted_arrows(&mut h), painted_dots(&mut h));
    assert!(arrows.len() == 1 && arrows[0][0].distance(at_rim) < 0.1, "{arrows:?}, rim {at_rim:?}");
    assert!(dots.len() == 1 && dots[0].distance(at_centre) < 0.1, "{dots:?}, centre {at_centre:?}");
    // Far away the circle is too small: the arrowheads point in from outside, the label past them.
    h.app.cam.distance *= 8.0;
    h.frames(3);
    let (_, centre, on_rim) = circle_ends(&h).unwrap();
    let [at_centre, at_rim] = on_screen(&mut h, [centre, on_rim]);
    let [tip, back] = painted_arrows(&mut h)[0];
    assert!(tip.distance(at_rim) < 0.1 && back.distance(at_centre) > tip.distance(at_centre), "{tip:?} {back:?}");
    assert!(!crate::scenario::rect_of("measure:label").unwrap().contains(back), "the label keeps clear of the arrowhead");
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
    assert!(text.iter().any(|s| s == "Item 2  ⌀  4.00 mm"), "a pair's items are listed as before: {text:?}");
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

    // The arrowheads option marks both ends of every gap; a differing gap's keep its colour.
    assert!(painted_arrows(&mut h).is_empty());
    h.step(&json!({"click":{"handle":"measure:arrows"}})).unwrap();
    h.frames(3);
    let tokens = solidcraft_theme::Tokens::get();
    let holes = [22.5, 111.25, 200.0, 377.5].map(|x| cad_values::Vec3::new(x, 20.0, 5.0));
    // Along the screen, down it and up it, from far to near: a row's numbers and labels keep clear of
    // every gap's arrowheads.
    let (roll, distance) = (h.app.cam.roll, h.app.cam.distance);
    for turn in [0.0, 0.5, -0.5, 0.25] {
        for zoom in [8.0, 4.0, 2.0, 1.0] {
            h.app.cam.roll = roll + turn * std::f64::consts::PI;
            h.app.cam.distance = distance * zoom;
            h.frames(3);
            let what = format!("turned {turn}, {zoom} times as far");
            let [first, second, third, last] = on_screen(&mut h, holes);
            let (even, odd) = (painted_arrows(&mut h), painted_arrows_in(&mut h, tokens.warning));
            for (arrows, ends) in [(&even, vec![first, second, second, third]), (&odd, vec![third, last])] {
                assert!(arrows.len() == ends.len() && arrows.iter().zip(ends).all(|([tip, _], p)| tip.distance(p) < 0.1), "{what}: {arrows:?}");
            }
            let arrows = [even, odd].concat();
            for handle in ["measure:item:1", "measure:item:2", "measure:item:3", "measure:item:4", "measure:gap:2", "measure:gap:3"] {
                assert!(!covers_an_arrowhead(handle, &arrows), "{what}: {handle} covers an arrowhead");
            }
        }
    }
    (h.app.cam.roll, h.app.cam.distance) = (roll, distance);
    h.frames(3);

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
