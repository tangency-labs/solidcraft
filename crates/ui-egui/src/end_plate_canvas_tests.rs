use super::*;
use serde_json::json;

/// An IPE 120's section, plate mm: 120 deep, 64 wide, 6.3 flanges, 4.4 web.
fn ibeam() -> Vec<Vec<[f64; 2]>> {
    let (b, h, tf, tw) = (32.0, 60.0, 6.3, 2.2);
    vec![vec![
        [-b, -h],
        [b, -h],
        [b, -h + tf],
        [tw, -h + tf],
        [tw, h - tf],
        [b, h - tf],
        [b, h],
        [-b, h],
        [-b, h - tf],
        [-tw, h - tf],
        [-tw, -h + tf],
        [-b, -h + tf],
    ]]
}

fn params() -> Value {
    json!({
        "plate": {"x0": "-60 mm", "x1": "60 mm", "y0": "-80 mm", "y1": "80 mm", "thickness": "10 mm"},
        "holes": [{"x": "0 mm", "y": "72 mm"}],
        "bolt": "16 mm",
        "slot": "0 mm",
    })
}

/// No design parameters.
fn none() -> Vals {
    Vals::new()
}

fn dim(params: &Value, section: &[Vec<[f64; 2]>], key: &str) -> Dim {
    dims(params, false, section, &none()).into_iter().find(|d| d.key == key).unwrap_or_else(|| panic!("no dimension {key}"))
}

#[test]
fn width_dimension_moves_the_right_edge() {
    let mut p = params();
    let w = dim(&p, &[], "w");
    assert_eq!(w.value, 120.0);
    apply_dim(&mut p, false, &w, 180.0, &none()).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-60 mm"), Some("120 mm")));
    // A width of nothing is refused, and the plate is left as it was.
    let w = dim(&p, &[], "w");
    assert!(apply_dim(&mut p, false, &w, 0.0, &none()).is_err());
    assert_eq!(p["plate"]["x1"], "120 mm");
}

#[test]
fn hole_dimension_to_the_section_edge() {
    let mut p = params();
    // The hole above the top flange: measured from the flange's outer edge (y 60), not from
    // the web's line or the plate's top edge.
    let d = dim(&p, &ibeam(), "h1.y");
    assert!((d.value - 12.0).abs() < 1e-9, "{d:?}");
    assert_eq!((d.from, d.to), ([0.0, 60.0], [0.0, 72.0]));
    apply_dim(&mut p, false, &d, 20.0, &none()).unwrap();
    assert_eq!(p["holes"][0]["y"], "80 mm");
    // Across, no section edge meets the hole's line: the nearest plate edge.
    let d = dim(&p, &ibeam(), "h1.x");
    assert_eq!((d.value, d.from, d.to), (60.0, [-60.0, 80.0], [0.0, 80.0]));
}

#[test]
fn end_plate_nearest_hole_dimensions_skip_holes_behind_the_section() {
    let mut p = params();
    p["holes"] =
        json!([{"x": "-60 mm", "y": "-100 mm"}, {"x": "60 mm", "y": "-100 mm"}, {"x": "-60 mm", "y": "100 mm"}, {"x": "60 mm", "y": "100 mm"}]);
    // Hole 1: 120 across to hole 2, 200 up to hole 3 (hole 4 is further).
    let nx = dim(&p, &[], "h1.nx");
    assert_eq!((nx.value, nx.from, nx.to), (120.0, [60.0, -100.0], [-60.0, -100.0]));
    let ny = dim(&p, &[], "h1.ny");
    assert_eq!((ny.value, ny.from, ny.to), (200.0, [-60.0, 100.0], [-60.0, -100.0]));
    apply_dim(&mut p, false, &ny, 180.0, &none()).unwrap();
    assert_eq!(p["holes"][0]["y"], "-80 mm");
    // A section between two holes: they don't measure to each other.
    let mut p = params();
    p["holes"] = json!([{"x": "-60 mm", "y": "0 mm"}, {"x": "60 mm", "y": "0 mm"}]);
    let tube = vec![vec![[-30.0, -30.0], [30.0, -30.0], [30.0, 30.0], [-30.0, 30.0]]];
    assert!(dims(&p, false, &tube, &none()).iter().all(|d| d.key != "h1.nx"));
    assert!(dims(&p, false, &[], &none()).iter().any(|d| d.key == "h1.nx"));
}

#[test]
fn hit_finds_a_hole_before_the_plate_edge() {
    let mut p = params();
    p["holes"] = json!([{"x": "-57 mm", "y": "0 mm"}]);
    let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
    // The plate's left edge is at x 140 on screen, the hole's centre 3 px in from it.
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(141.0, 200.0), &none()), Some(Hit::Hole(0)));
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(140.0, 150.0), &none()), Some(Hit::Edge(Side::X0)));
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(200.0, 120.0), &none()), Some(Hit::Edge(Side::Y1)));
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(200.0, 200.0), &none()), None);
}

/// The sketch in the open editor, as a hand drives it: a click on the width opens its value,
/// typing sets it, a drag moves the right edge, H and a click add a hole, and the wheel
/// zooms the sketch (not the model) although the dialog covers the view.
#[test]
fn end_plate_sketch_takes_clicks_typing_drags_keys_and_the_wheel() {
    let mut h = crate::scenario::Harness::new();
    for (c, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
        ("sketch.options", json!({"sketch_3d": true})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
        ("sketch.finish", json!({})),
        ("frame.member", json!({"sketch": "Post path", "body_name": "Post", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}})),
        ("select.set", json!({"items": [{"type": "face", "body": "Post", "point": [18.5, 0, 300]}]})),
    ] {
        let r = h.call("engine.execute", json!({"command": c, "params": p}));
        assert_eq!(r["ok"], true, "{c}: {r}");
    }
    let r = h.call("ui.start", json!({"command": "frame.end_plate"}));
    assert!(h.app.dialog.is_some(), "{r}");
    h.frames_after_preview(30);
    assert!(h.app.dialog.is_some(), "{:?}", h.app.status);
    let canvas = |h: &crate::scenario::Harness, at: &str| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) => (k.params.clone(), k.canvas.clone(), section(k.inspect.as_ref())),
        k => panic!("{at}: {k:?} {:?}", h.app.status),
    };
    let (p, c, s) = canvas(&h, "step 1");
    assert_eq!(p["plate"]["x1"], "40 mm", "{p}");
    let (rect, cam) = (c.rect.unwrap(), c.cam.unwrap());
    let view = View::of(&cam, rect);
    let w = dims(&p, false, &s, &none()).into_iter().find(|d| d.key == "w").unwrap();
    let at = label_rect(&w, &view).center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(canvas(&h, "step 2").1.edit.is_some(), "the click opens the width's value");
    h.step(&json!({"key": "A", "ctrl": true})).unwrap();
    h.step(&json!({"text": "100"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames_after_preview(5);
    let (p, ..) = canvas(&h, "step 3");
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-40 mm"), Some("60 mm")), "{p}");
    assert!(h.app.dialog.is_some(), "Enter in the value doesn't also run OK");
    // Drag the right edge 10 mm further out.
    let (from, to) = (view.screen([60.0, 0.0]), view.screen([70.0, 0.0]));
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]]})).unwrap();
    h.frames_after_preview(5);
    assert_eq!(canvas(&h, "step 4").0["plate"]["x1"], "70 mm");
    // Undo takes the drag back, Redo does it again; a second Undo takes the typed width back too.
    let x1 = |h: &crate::scenario::Harness, at: &str| canvas(h, at).0["plate"]["x1"].clone();
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "undo drag"), "60 mm");
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "redo drag"), "70 mm");
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "undo typed"), "40 mm");
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(x1(&h, "redo both"), "70 mm");
    // H, then a click on the plate: a hole there.
    let spot = view.screen([-30.0, 30.0]);
    h.step(&json!({"move": [spot.x, spot.y]})).unwrap();
    h.step(&json!({"key": "H"})).unwrap();
    h.step(&json!({"click": [spot.x, spot.y]})).unwrap();
    h.frames(3);
    assert_eq!(canvas(&h, "step 5").0["holes"], json!([{"x": "-30 mm", "y": "30 mm", "vertical": false}]));
    // With a face plate, Select | Hole and End Plate | Face Plate are separate switches.
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        crate::dialogs_end_plate::set_face_plate(&mut k.params, true);
        k.canvas.hole_tool = false;
    }
    h.frames_after_preview(3);
    let at = h.widget("Hole").expect("the Hole tool");
    h.step(&json!({"click": at})).unwrap();
    h.frames(3);
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) => assert!(k.canvas.hole_tool && !k.face, "Hole picks the tool, not the face plate"),
        k => panic!("step 5b: {k:?}"),
    }
    // The wheel zooms the sketch and leaves the model's camera.
    let model = h.app.cam;
    h.call("ui.scroll", json!({"x": spot.x, "y": spot.y, "delta": 120}));
    h.frames(5);
    assert_ne!(canvas(&h, "step 6").1.cam.unwrap().distance, cam.distance, "the wheel zooms the sketch");
    assert_eq!(h.app.cam, model);
}

#[test]
fn end_plate_keys_turn_the_slots_switch_plate_and_delete_the_hole() {
    let mut k = EndPlate { params: params(), ..EndPlate::default() };
    // F does nothing without a face plate.
    act(&mut k, Key::F);
    assert!(!k.face);
    crate::dialogs_end_plate::set_face_plate(&mut k.params, true);
    act(&mut k, Key::F);
    assert!(k.face);
    act(&mut k, Key::R);
    assert_eq!(k.params["holes"][0]["vertical"], true);
    act(&mut k, Key::R);
    assert_eq!(k.params["holes"][0]["vertical"], false);
    k.canvas.sel = Some(0);
    act(&mut k, Key::Delete);
    assert_eq!(k.params["holes"], json!([]));
    // With no holes, R turns the direction new holes take.
    act(&mut k, Key::R);
    assert!(k.canvas.vertical);
}

#[test]
fn end_plate_drags_snap_to_whole_mm_and_new_holes_take_the_shown_direction() {
    let mut p = params();
    drag_to(&mut p, false, &Hit::Hole(0), [10.4, -20.6], &none());
    assert_eq!((&p["holes"][0]["x"], &p["holes"][0]["y"]), (&json!("10 mm"), &json!("-21 mm")));
    // An edge stops 10 mm short of the opposite one.
    drag_to(&mut p, false, &Hit::Edge(Side::X1), [-100.0, 0.0], &none());
    assert_eq!(p["plate"]["x1"], "-50 mm");
    // With no holes, a new hole takes the direction kept for it; after that, the holes'.
    p["holes"] = json!([]);
    assert!(vertical(&p, true));
    assert_eq!(add_hole(&mut p, [5.2, 7.0], true), Some(0));
    assert_eq!(p["holes"][0], json!({"x": "5 mm", "y": "7 mm", "vertical": true}));
    assert!(vertical(&p, false));
}

/// A type whose right edge is an expression of a design parameter: the sketch draws it at the
/// parameter's value, and neither a drag nor a typed dimension writes over the expression.
#[test]
fn end_plate_sketch_draws_parameter_driven_sizes_and_leaves_their_expressions() {
    let mut s = solidcraft_engine::Session::default();
    s.execute("parameters.change", &json!({"name": "W", "expression": "200 mm"})).unwrap();
    let vals = s.doc.evaluation_values();
    let mut p = params();
    p["plate"]["x1"] = json!("W / 2");
    p["plate"]["hole"] = json!("22 mm");
    let w = dims(&p, false, &[], &vals).into_iter().find(|d| d.key == "w").unwrap();
    assert_eq!(w.value, 160.0);
    let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(300.0, 200.0), &vals), Some(Hit::Edge(Side::X1)));
    assert!(drives_expression(&p, false, &Hit::Edge(Side::X1)));
    drag_to(&mut p, false, &Hit::Edge(Side::X1), [150.0, 0.0], &vals);
    assert_eq!(p["plate"]["x1"], "W / 2");
    let before = p.clone();
    let e = apply_dim(&mut p, false, &w, 180.0, &vals).unwrap_err();
    assert_eq!(e, driven());
    assert_eq!(p, before);
    // A plain edge still moves.
    let x0 = dims(&p, false, &ibeam(), &vals).into_iter().find(|d| d.key == "x0").unwrap();
    apply_dim(&mut p, false, &x0, 40.0, &vals).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-72 mm"), Some("W / 2")));
    // The face plate's hole is the end plate's when it has none of its own, as the engine makes it.
    crate::dialogs_end_plate::set_face_plate(&mut p, true);
    if let Some(fp) = p.get_mut("face_plate").and_then(Value::as_object_mut) {
        fp.remove("hole");
    }
    assert_eq!(hole_size(&p, true, &vals).0, 11.0);
}
