use super::*;
use crate::end_plate_geom::through;
use serde_json::json;
use solidcraft_engine::Sel;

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

/// A 60 tube's outline and bore.
fn tube() -> Vec<Vec<[f64; 2]>> {
    let sq = |a: f64| vec![[-a, -a], [a, -a], [a, a], [-a, a]];
    vec![sq(30.0), sq(26.0)]
}

/// A 120 × 160 plate, M16 (Ø 18 holes), one hole at (0, 72).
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

/// Dimension `key` of `params` with hole `sel` selected, at 1 point a mm.
fn dim_of(params: &Value, section: &[Vec<[f64; 2]>], sel: Option<usize>, key: &str) -> Dim {
    let all = dims(params, false, section, &none(), sel, 1.0);
    all.iter().find(|d| d.key == key).cloned().unwrap_or_else(|| panic!("no dimension {key} in {all:?}"))
}

fn dim(params: &Value, section: &[Vec<[f64; 2]>], key: &str) -> Dim {
    dim_of(params, section, Some(0), key)
}

/// Type `value` into dimension `key` of hole 1's.
fn set(p: &mut Value, section: &[Vec<[f64; 2]>], key: &str, value: f64) -> Result<(), String> {
    let d = dim(p, section, key);
    apply_dim(p, false, &d, value, &none())
}

fn xy(p: &Value, i: usize) -> (Value, Value) {
    (p["holes"][i]["x"].clone(), p["holes"][i]["y"].clone())
}

#[test]
fn width_dimension_keeps_the_plate_centred() {
    let mut p = params();
    let w = dim(&p, &[], "w");
    assert_eq!(w.value, 120.0);
    apply_dim(&mut p, false, &w, 180.0, &none()).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-90 mm"), Some("90 mm")));
    // A width of nothing is refused, and the plate is left as it was.
    let w = dim(&p, &[], "w");
    assert!(apply_dim(&mut p, false, &w, 0.0, &none()).is_err());
    assert_eq!(p["plate"]["x1"], "90 mm");
    // The height keeps the top.
    set(&mut p, &[], "h", 100.0).unwrap();
    assert_eq!((p["plate"]["y0"].as_str(), p["plate"]["y1"].as_str()), (Some("-20 mm"), Some("80 mm")));
}

#[test]
fn end_plate_top_and_offset_move_the_whole_plate() {
    let mut p = params();
    // The plate's top is 20 above the beam's (60); its centre is on the centreline.
    let top = dim(&p, &ibeam(), "top");
    assert_eq!((top.value, top.from, top.to), (20.0, [32.0, 60.0], [60.0, 80.0]));
    apply_dim(&mut p, false, &top, 30.0, &none()).unwrap();
    assert_eq!((p["plate"]["y0"].as_str(), p["plate"]["y1"].as_str()), (Some("-70 mm"), Some("90 mm")));
    let off = dim(&p, &ibeam(), "off");
    assert_eq!(off.value, 0.0);
    apply_dim(&mut p, false, &off, 15.0, &none()).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-45 mm"), Some("75 mm")));
    // Signed: a typed value keeps the side the plate is on, a negative one goes to the other.
    p["plate"]["x0"] = json!("-75 mm");
    p["plate"]["x1"] = json!("45 mm");
    let off = dim(&p, &ibeam(), "off");
    assert_eq!(off.value, -15.0);
    apply_dim(&mut p, false, &off, 10.0, &none()).unwrap();
    assert_eq!(p["plate"]["x0"], "-70 mm");
    let off = dim(&p, &ibeam(), "off");
    apply_dim(&mut p, false, &off, -5.0, &none()).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-55 mm"), Some("65 mm")));
}

#[test]
fn end_plate_hole_dimensions_to_the_plate_and_the_section() {
    let mut p = params();
    let s = ibeam();
    // Ø 18 at (0, 72): 9 from the plate's sides at x ±60 would be 51; up, its edge (81) is past
    // the top (80).
    let ex = dim(&p, &s, "ex");
    assert_eq!((ex.value, ex.from, ex.to), (51.0, [9.0, 72.0], [60.0, 72.0]));
    assert_eq!(dim(&p, &s, "ey").value, -1.0);
    // Up or down: the flange's top (y 60) the hole's centreline meets, 3 below its edge.
    let py = dim(&p, &s, "py");
    assert!((py.value - 3.0).abs() < 1e-9, "{py:?}");
    assert_eq!((py.from, py.to), ([0.0, 63.0], [0.0, 60.0]));
    // Across: no upright edge on the hole's line, so the nearest flange tip.
    let px = dim(&p, &s, "px");
    assert!((px.value - 23.0).abs() < 1e-9, "{px:?}");
    // Its centre: from the centreline and the section's top.
    assert_eq!((dim(&p, &s, "hx").value, dim(&p, &s, "hy").value), (0.0, 12.0));
    apply_dim(&mut p, false, &py, 10.0, &none()).unwrap();
    assert_eq!(xy(&p, 0), (json!("0 mm"), json!("79 mm")));
    set(&mut p, &s, "hy", 2.0).unwrap();
    assert_eq!(p["holes"][0]["y"], "62 mm");
    set(&mut p, &s, "hx", -20.0).unwrap();
    assert_eq!(p["holes"][0]["x"], "-20 mm");
    // Nearer the left side now: 20 from it moves the hole to x -31.
    let ex = dim(&p, &s, "ex");
    assert_eq!((ex.value, ex.to), (31.0, [-60.0, 62.0]));
    apply_dim(&mut p, false, &ex, 20.0, &none()).unwrap();
    assert_eq!(p["holes"][0]["x"], "-31 mm");
    set(&mut p, &s, "ey", 10.0).unwrap();
    assert_eq!(p["holes"][0]["y"], "61 mm");
    // A hole dimension can't be negative; nothing changes.
    let before = p.clone();
    assert!(set(&mut p, &s, "ex", -1.0).is_err());
    assert_eq!(p, before);
    // No hole selected: only the first hole's size.
    let keys: Vec<&str> = dims(&p, false, &s, &none(), None, 1.0).iter().filter(|d| d.hole.is_some()).map(|d| d.key).collect();
    assert_eq!(keys, ["dia"]);
}

#[test]
fn end_plate_nearest_hole_dimensions_skip_holes_behind_the_section() {
    let mut p = params();
    p["holes"] =
        json!([{"x": "-60 mm", "y": "-100 mm"}, {"x": "60 mm", "y": "-100 mm"}, {"x": "-60 mm", "y": "100 mm"}, {"x": "60 mm", "y": "100 mm"}]);
    // Hole 1: hole 2 is nearest, 120 centre to centre, 102 edge to edge, along the line between.
    let nh = dim(&p, &[], "nh");
    assert_eq!((nh.value, nh.from, nh.to), (102.0, [-51.0, -100.0], [51.0, -100.0]));
    let nc = dim(&p, &[], "nc");
    assert_eq!((nc.value, nc.from, nc.to), (120.0, [-60.0, -100.0], [60.0, -100.0]));
    // Set off to the side away from the section (below, here).
    assert!(nc.line[0][1] < -100.0, "{nc:?}");
    apply_dim(&mut p, false, &nc, 100.0, &none()).unwrap();
    assert_eq!(xy(&p, 0), (json!("-40 mm"), json!("-100 mm")));
    set(&mut p, &[], "nh", 90.0).unwrap();
    assert_eq!(p["holes"][0]["x"], "-48 mm");
    // A section between two holes: they don't measure to each other.
    p["holes"] = json!([{"x": "-60 mm", "y": "0 mm"}, {"x": "60 mm", "y": "0 mm"}]);
    assert!(dims(&p, false, &tube(), &none(), Some(0), 1.0).iter().all(|d| d.key != "nc"));
    assert!(dims(&p, false, &[], &none(), Some(0), 1.0).iter().any(|d| d.key == "nc"));
    // Nor when the line between them only touches a corner of the section.
    assert!(through(&tube(), [0.0, 60.0], [60.0, 0.0]));
    assert!(!through(&tube(), [0.0, 61.0], [61.0, 0.0]));
    // Inside the steel counts; inside the bore doesn't.
    assert!(through(&tube(), [27.0, -1.0], [27.0, 1.0]));
    assert!(!through(&tube(), [-1.0, 0.0], [1.0, 0.0]));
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
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(200.0, 200.0), &none()), Some(Hit::Plate));
    assert_eq!(hit(&p, false, &view, &[], egui::pos2(100.0, 200.0), &none()), None);
}

#[test]
fn end_plate_drags_snap_to_the_grid_the_section_and_other_holes() {
    let mut p = params();
    let base = p.clone();
    let (grid, fine) = (Snap::new(&[], 1.0, Some(5.0)), Snap::new(&[], 1.0, Some(1.0)));
    let hole = |p: &mut Value, at, snap: &Snap| drag_to(p, &base, false, (&Hit::Hole(0), [0.0; 2]), at, &none(), snap);
    hole(&mut p, [12.4, -21.6], &grid);
    assert_eq!(xy(&p, 0), (json!("10 mm"), json!("-20 mm")));
    // Alt: 1 mm.
    hole(&mut p, [12.4, -21.6], &fine);
    assert_eq!(xy(&p, 0), (json!("12 mm"), json!("-22 mm")));
    // Within 7 points of the centreline.
    hole(&mut p, [4.0, -21.6], &fine);
    assert_eq!(p["holes"][0]["x"], "0 mm");
    // Another hole's centrelines.
    add_hole(&mut p, [33.0, 47.0], false);
    hole(&mut p, [35.5, 44.0], &fine);
    assert_eq!(xy(&p, 0), (json!("33 mm"), json!("47 mm")));
    // The section's sides.
    hole(&mut p, [-29.0, 57.5], &Snap::new(&ibeam(), 1.0, Some(1.0)));
    assert_eq!(xy(&p, 0), (json!("-32 mm"), json!("60 mm")));
    // An edge stops 10 mm short of the opposite one.
    drag_to(&mut p, &base, false, (&Hit::Edge(Side::X1), [0.0; 2]), [-100.0, 0.0], &none(), &grid);
    assert_eq!(p["plate"]["x1"], "-50 mm");
    // The whole plate moves by grid steps from where it was grabbed.
    let mut p = base.clone();
    drag_to(&mut p, &base, false, (&Hit::Plate, [5.0, 5.0]), [17.0, -2.0], &none(), &grid);
    let outline = |p: &Value| ["x0", "x1", "y0", "y1"].map(|f| p["plate"][f].as_str().unwrap_or("").to_string());
    assert_eq!(outline(&p), ["-50 mm", "70 mm", "-85 mm", "75 mm"]);
    assert_eq!(xy(&p, 0), xy(&base, 0), "the holes stay where they are");
    // New holes take the direction kept for them while there are none; after that, the holes'.
    p["holes"] = json!([]);
    assert!(vertical(&p, true));
    assert_eq!(add_hole(&mut p, [5.0, 7.0], true), Some(0));
    assert_eq!(p["holes"][0], json!({"x": "5 mm", "y": "7 mm", "vertical": true}));
    assert!(vertical(&p, false));
}

#[test]
fn end_plate_snap_steps_none_one_and_five_mm_or_tenths_of_an_inch() {
    assert_eq!([Grid::None, Grid::Fine, Grid::Coarse].map(|g| g.step(false)), [None, Some(1.0), Some(5.0)]);
    assert_eq!([Grid::None, Grid::Fine, Grid::Coarse].map(|g| g.step(true)), [None, Some(2.54), Some(12.7)]);
    assert_eq!(Grid::default(), Grid::Coarse);
    // None: no grid and nothing to line up with, the whole plate moves as far as the pointer.
    let free = Snap::new(&ibeam(), 1.0, None);
    assert_eq!((free.at(31.3, 0, [30.0]), free.at(2.0, 1, []), free.step(3.3)), (31.3, 2.0, 3.3));
    // Inches: 30 mm is 1.18", on 0.1" steps 30.48 mm, on 0.5" steps 25.4 mm.
    let tenth = Snap::new(&[], 1.0, Grid::Fine.step(true));
    let half = Snap::new(&[], 1.0, Grid::Coarse.step(true));
    assert!((tenth.at(30.0, 0, []) - 30.48).abs() < 1e-9 && (half.at(30.0, 0, []) - 25.4).abs() < 1e-9);
    assert!((half.step(20.0) - 25.4).abs() < 1e-9);
}

/// The hole's Ø and the slot's centre to centre are dimensions too: typing one sets the plate's
/// own hole or slot (an unset hole shows the bolt's clearance), the face plate's on the face plate.
#[test]
fn end_plate_hole_and_slot_dimensions_set_the_plates_hole_and_slot() {
    let mut p = params();
    let of = |p: &Value, face: bool, key: &str| dims(p, face, &[], &none(), None, 1.0).into_iter().find(|d| d.key == key);
    let dia = of(&p, false, "dia").expect("the first hole's size");
    assert_eq!((dia.value, dia.hole), (18.0, Some(0)), "M16's clearance");
    assert!(of(&p, false, "slot").is_none(), "round holes have no slot dimension");
    apply_dim(&mut p, false, &dia, 20.0, &none()).unwrap();
    assert_eq!(p["plate"]["hole"], "20 mm");
    p["slot"] = json!("20 mm");
    p["holes"][0]["vertical"] = json!(true);
    let slot = of(&p, false, "slot").expect("a slotted hole");
    assert_eq!((slot.value, slot.from, slot.to), (20.0, [0.0, 62.0], [0.0, 82.0]));
    apply_dim(&mut p, false, &slot, 30.0, &none()).unwrap();
    assert_eq!(p["slot"], "30 mm");
    // Refused, and nothing changes: nothing, less, not a number, too large, an expression.
    let before = p.clone();
    let dia = of(&p, false, "dia").unwrap();
    for v in [0.0, -1.0, f64::NAN, 2e6] {
        assert!(apply_dim(&mut p, false, &dia, v, &none()).is_err(), "{v}");
        assert!(apply_dim(&mut p, false, &slot, v, &none()).is_err(), "{v}");
    }
    assert_eq!(p, before);
    p["plate"]["hole"] = json!("bolt + 2 mm");
    let dia = of(&p, false, "dia").unwrap();
    assert_eq!(apply_dim(&mut p, false, &dia, 22.0, &none()), Err(crate::end_plate_geom::driven()));
    assert_eq!(p["plate"]["hole"], "bolt + 2 mm");
    // The face plate's own hole and slot.
    p["plate"]["hole"] = json!("20 mm");
    crate::dialogs_end_plate::set_face_plate(&mut p, true);
    p["face_plate"]["hole"] = json!("14 mm");
    let dia = of(&p, true, "dia").unwrap();
    assert_eq!(dia.value, 14.0);
    apply_dim(&mut p, true, &dia, 16.0, &none()).unwrap();
    let slot = of(&p, true, "slot").unwrap();
    apply_dim(&mut p, true, &slot, 24.0, &none()).unwrap();
    assert_eq!((p["face_plate"]["hole"].as_str(), p["face_plate"]["slot"].as_str()), (Some("16 mm"), Some("24 mm")));
    assert_eq!((p["plate"]["hole"].as_str(), p["slot"].as_str()), (Some("20 mm"), Some("30 mm")));
}

#[test]
fn end_plate_mirror_holes_and_centre_plate() {
    let mut k = EndPlate { params: params(), ..EndPlate::default() };
    k.params["plate"]["x1"] = json!("80 mm");
    k.params["holes"] = json!([{"x": "-40 mm", "y": "50 mm"}, {"x": "0 mm", "y": "0 mm"}, {"x": "30 mm", "y": "-50 mm", "vertical": true}]);
    let vals = none();
    centre(&mut k, &vals);
    assert_eq!((k.params["plate"]["x0"].as_str(), k.params["plate"]["x1"].as_str()), (Some("-70 mm"), Some("70 mm")));
    centre(&mut k, &vals);
    assert_eq!(k.canvas.note.as_deref(), Some(tr!("error.end_plate_centred")));
    mirror(&mut k, &vals);
    let holes = k.params["holes"].as_array().unwrap().clone();
    assert_eq!(holes.len(), 5, "the hole on the centreline has no mirror: {holes:?}");
    assert_eq!(holes[3], json!({"x": "40 mm", "y": "50 mm", "vertical": false}));
    assert_eq!(holes[4], json!({"x": "-30 mm", "y": "-50 mm", "vertical": true}));
    // Again: every hole has its mirror, and the sketch says so.
    mirror(&mut k, &vals);
    assert_eq!(k.params["holes"].as_array().map(Vec::len), Some(5));
    assert_eq!(k.canvas.note.as_deref(), Some(tr!("error.end_plate_mirrored")));
    // Each was one step back.
    assert!(step(&mut k, true));
    assert_eq!(k.params["holes"].as_array().map(Vec::len), Some(3));
    assert!(step(&mut k, true));
    assert_eq!(k.params["plate"]["x1"], "80 mm");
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
    // Undo takes back the delete, both R and F, one at a time.
    assert!(step(&mut k, true));
    assert_eq!(k.params["holes"][0]["y"], "72 mm");
    assert!(step(&mut k, true));
    assert_eq!(k.params["holes"][0]["vertical"], true);
    assert!(step(&mut k, true) && step(&mut k, true));
    assert!(!k.face);
    assert!(!step(&mut k, true), "nothing more to take back");
    // A hole added with the Hole tool goes back too.
    let mut p = k.params.clone();
    add_hole(&mut p, [10.0, 10.0], false);
    let face = k.face;
    commit(&mut k, p, face);
    assert!(step(&mut k, true));
    assert_eq!(k.params["holes"].as_array().map(Vec::len), Some(1));
    // With no holes, R turns the direction new holes take.
    k.params["holes"] = json!([]);
    act(&mut k, Key::R);
    assert!(k.canvas.vertical);
    // Escape: the Hole tool goes back to Select, then the hole is let go, then the window closes.
    (k.canvas.window, k.canvas.hole_tool, k.canvas.sel) = (true, true, Some(0));
    act(&mut k, Key::Escape);
    assert!(!k.canvas.hole_tool && k.canvas.sel == Some(0) && k.canvas.window);
    act(&mut k, Key::Escape);
    assert!(k.canvas.sel.is_none() && k.canvas.window);
    act(&mut k, Key::Escape);
    assert!(!k.canvas.window);
}

/// While a drag is under way R, Delete and the Escape that would close the window wait (the drag
/// would put back what they did when it ends); closing the window drops its drag and typed value.
#[test]
fn end_plate_keys_wait_for_a_drag_and_closing_the_window_drops_its_drag() {
    let mut k = EndPlate { params: params(), ..EndPlate::default() };
    (k.canvas.window, k.canvas.sel) = (true, Some(0));
    k.canvas.big.drag = Some(Drag { hit: Hit::Hole(0), work: k.params.clone(), grab: [0.0, 72.0] });
    let before = k.params.clone();
    for key in [Key::R, Key::Delete, Key::Escape, Key::Escape] {
        act(&mut k, key);
    }
    assert_eq!(k.params, before);
    assert!(k.canvas.window && k.canvas.sel.is_none() && k.canvas.big.drag.is_some());
    // The close button.
    k.canvas.big.edit = Some(("w", None, "100".into(), true));
    close_window(&mut k.canvas);
    assert!(!k.canvas.window && k.canvas.big.drag.is_none() && k.canvas.big.edit.is_none());
    // Escape, once no drag is under way.
    k.canvas.window = true;
    k.canvas.big.edit = Some(("w", None, "100".into(), true));
    act(&mut k, Key::Escape);
    assert!(!k.canvas.window && k.canvas.big.edit.is_none());
}

/// A tube post with the editor open on its top, preview done.
fn editor() -> crate::scenario::Harness {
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
    h
}

/// Click Edit Plate…: the window opens beside the dialog.
fn open_window(h: &mut crate::scenario::Harness) {
    let at = h.widget("Edit Plate…").expect("the Edit Plate button");
    h.step(&json!({"click": at})).unwrap();
    h.frames(4);
    assert!(canvas(h, "open").1.window_rect.is_some(), "the window opens");
}

fn canvas(h: &crate::scenario::Harness, at: &str) -> (Value, Canvas, Vec<Vec<[f64; 2]>>) {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) => (k.params.clone(), k.canvas.clone(), section(k.inspect.as_ref())),
        k => panic!("{at}: {k:?} {:?}", h.app.status),
    }
}

/// The Edit Plate window's sketch, as a hand drives it: a click on the width opens its value,
/// typing sets it, a drag moves the right edge, H and a click add a hole, and the wheel
/// zooms the sketch (not the model) although the window covers the view.
#[test]
fn end_plate_sketch_takes_clicks_typing_drags_keys_and_the_wheel() {
    let mut h = editor();
    open_window(&mut h);
    let (p, c, s) = canvas(&h, "step 1");
    assert_eq!(p["plate"]["x1"], "40 mm", "{p}");
    let (rect, cam) = (c.big.rect.unwrap(), c.big.cam.unwrap());
    let view = View::of(&cam, rect);
    let w = dims(&p, false, &s, &none(), None, f64::from(view.scale)).into_iter().find(|d| d.key == "w").unwrap();
    let at = label_rect(&w, &view).center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(canvas(&h, "step 2").1.big.edit.is_some(), "the click opens the width's value");
    h.step(&json!({"key": "A", "ctrl": true})).unwrap();
    h.step(&json!({"text": "100"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames_after_preview(5);
    let (p, ..) = canvas(&h, "step 3");
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-50 mm"), Some("50 mm")), "{p}");
    assert!(h.app.dialog.is_some(), "Enter in the value doesn't also run OK");
    // Drag the right edge 10 mm further out.
    let (from, to) = (view.screen([50.0, 0.0]), view.screen([60.0, 0.0]));
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]]})).unwrap();
    h.frames_after_preview(5);
    assert_eq!(canvas(&h, "step 4").0["plate"]["x1"], "60 mm");
    // Undo takes the drag back, Redo does it again; a second Undo takes the typed width back too.
    let x1 = |h: &crate::scenario::Harness, at: &str| canvas(h, at).0["plate"]["x1"].clone();
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "undo drag"), "50 mm");
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "redo drag"), "60 mm");
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "undo typed"), "40 mm");
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(x1(&h, "redo both"), "60 mm");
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
    assert_ne!(canvas(&h, "step 6").1.big.cam.unwrap().distance, cam.distance, "the wheel zooms the sketch");
    assert_eq!(h.app.cam, model);
}

/// Edit Plate opens the large sketch beside the dialog: a drag there changes the type (so the
/// small sketch, of the same parameters, follows), the view under it takes no wheel, and Escape
/// steps back out of it: the Hole tool, the hole, then the window, leaving the dialog open.
#[test]
fn end_plate_edit_plate_window_edits_the_same_plate() {
    let mut h = editor();
    open_window(&mut h);
    let (p, c, s) = canvas(&h, "open");
    let (window, dialog) = (c.window_rect.expect("the window is drawn"), h.app.viewport.dialog_rect.unwrap());
    assert!(window.right() <= dialog.left(), "left of the dialog: {window:?} {dialog:?}");
    assert!(window.height() > dialog.height() * 0.5 || window.height() > 400.0, "{window:?}");
    assert!(window.width() <= window.height(), "no wider than it is high: {window:?}");
    let (rect, cam) = (c.big.rect.unwrap(), c.big.cam.unwrap());
    // The sketch takes the window's spare height: the caption, summary and edge profile sit at
    // its bottom.
    let spare = window.bottom() - rect.bottom() - c.below.unwrap();
    assert!((0.0..24.0).contains(&spare), "{spare} spare under the edge profile: {window:?} {rect:?}");
    let view = View::of(&cam, rect);
    let preview = c.preview.unwrap();
    assert!(view.scale > View::of(&fitted(preview, &p, &s, &none()), preview).scale, "the large sketch is larger");
    // Drag the whole plate 20 mm up in the large sketch.
    let (from, to) = (view.screen([0.0, 30.0]), view.screen([0.0, 50.0]));
    h.step(&json!({"drag": [[from.x, from.y], [to.x, to.y]], "steps": 6})).unwrap();
    h.frames_after_preview(5);
    let (moved, ..) = canvas(&h, "dragged");
    assert_eq!((moved["plate"]["y0"].as_str(), moved["plate"]["y1"].as_str()), (Some("-20 mm"), Some("60 mm")), "{p} → {moved}");
    // The view under the window takes no wheel.
    let model = h.app.cam;
    let over = view.screen([0.0, 0.0]);
    h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": 120}));
    h.frames(3);
    assert_eq!(h.app.cam, model);
    assert!(crate::shell::covered(&h.app, over), "the window covers the view");
    // Escape, with the pointer over the sketch: Select, then no hole, then the window closes.
    h.step(&json!({"move": [over.x, over.y]})).unwrap();
    h.step(&json!({"key": "H"})).unwrap();
    h.frames(2);
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        assert!(k.canvas.hole_tool);
        k.canvas.sel = Some(0);
        k.params["holes"] = json!([{"x": "0 mm", "y": "0 mm"}]);
    }
    let state = |h: &crate::scenario::Harness| canvas(h, "escape").1;
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!state(&h).hole_tool && state(&h).sel.is_some());
    h.step(&json!({"key": "S"})).unwrap();
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(state(&h).sel.is_none() && state(&h).window);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.frames(2);
    assert!(!state(&h).window, "the third Escape closes the window");
    assert!(h.app.dialog.is_some(), "and leaves the dialog open");
    assert!(!crate::shell::covered(&h.app, over));
}

/// A pick of an end the type can't take is refused with the reason, and Member Ends stays as
/// it was.
#[test]
fn end_plate_pick_of_an_end_that_does_not_fit_is_not_added() {
    let mut h = editor();
    let before = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(before.len(), 1);
    let st = h.app.session.model.state();
    let post = st.body("Post").unwrap();
    // The post's side is no member end.
    let side = solidcraft_engine::doc::appearance::faces_within(post, solidcore_record::Vec3::new(20.0, 0.0, 150.0), 1e-6)[0];
    let sel = Sel::Face { body: "Post".into(), index: side, point: solidcore_record::Vec3::new(20.0, 0.0, 150.0) };
    let session = &h.app.session;
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(session, sel);
    assert_eq!(d.inputs[0].items, before);
    assert!(d.error.as_deref().is_some_and(|e| e.contains("not an end of the member")), "{:?}", d.error);
}

/// A value typed for a hole's dimension is that hole's: when another hole is selected before the
/// value is taken, the value is dropped, not put on the other hole.
#[test]
fn end_plate_typed_hole_dimension_stays_with_its_hole() {
    let mut h = editor();
    let two = json!([{"x": "-30 mm", "y": "30 mm"}, {"x": "30 mm", "y": "-30 mm"}]);
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.params["holes"] = two.clone();
        k.canvas.sel = Some(0);
    }
    h.frames_after_preview(3);
    open_window(&mut h);
    let (p, c, s) = canvas(&h, "two holes");
    let view = View::of(&c.big.cam.unwrap(), c.big.rect.unwrap());
    let ex = dims(&p, false, &s, &none(), Some(0), f64::from(view.scale)).into_iter().find(|d| d.key == "ex").unwrap();
    let at = label_rect(&ex, &view).center();
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames(3);
    assert!(canvas(&h, "typing").1.big.edit.is_some(), "the click opens hole 1's value");
    h.step(&json!({"key": "A", "ctrl": true})).unwrap();
    h.step(&json!({"text": "5"})).unwrap();
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.canvas.sel = Some(1);
    }
    h.frames(2);
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames_after_preview(3);
    let (p, ..) = canvas(&h, "after");
    assert_eq!(p["holes"], two, "neither hole moves");
}

/// Edit Plate… sits above the preview, centred, as large as OK; neither the dialog nor the Edit
/// Plate window reaches over History; the window's Snap switch picks the step, in inches in an
/// inch design.
#[test]
fn end_plate_dialog_and_window_keep_clear_of_history() {
    let mut h = editor();
    let history = h.app.shell.history.expect("History is shown");
    let (_, c, _) = canvas(&h, "open");
    let (button, preview) = (crate::scenario::rect_of("end_plate:edit_plate").expect("Edit Plate…"), c.preview.unwrap());
    assert!(button.bottom() <= preview.top(), "above the preview: {button:?} {preview:?}");
    assert!((button.center().x - preview.center().x).abs() < 1.0, "centred: {button:?} {preview:?}");
    let ok = crate::scenario::rect_of("dialog:ok").expect("OK");
    assert_eq!(button.height(), ok.height(), "as high as OK");
    let dialog = h.app.viewport.dialog_rect.unwrap();
    assert!(dialog.bottom() <= history.top(), "the dialog {dialog:?} ends above History {history:?}");
    open_window(&mut h);
    let window = canvas(&h, "window").1.window_rect.unwrap();
    assert!(window.bottom() <= history.top(), "the window {window:?} ends above History {history:?}");
    assert_eq!(canvas(&h, "snap").1.snap, Grid::Coarse);
    let at = h.widget("1 mm").expect("the Snap switch");
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    let c = canvas(&h, "fine").1;
    assert!(c.snap == Grid::Fine && !c.hole_tool, "{:?}", c.snap);
    std::sync::Arc::make_mut(&mut h.app.session.doc).units = "in".into();
    h.frames(2);
    assert!(h.widget("0.5\"").is_some() && h.widget("5 mm").is_none(), "inch steps in an inch design");
}

/// The dialog's preview only shows the plate: a drag and the wheel over it change neither the
/// type nor its fit (nor the model's camera), and a click opens Edit Plate.
#[test]
fn end_plate_preview_ignores_drags_and_the_wheel() {
    let mut h = editor();
    let (p, c, s) = canvas(&h, "before");
    let rect = c.preview.expect("the preview is drawn");
    let fit = View::of(&fitted(rect, &p, &s, &none()), rect);
    let model = h.app.cam;
    // Drag the plate's right edge and the middle of the plate.
    for (from, to) in [([40.0, 0.0], [60.0, 0.0]), ([0.0, 10.0], [0.0, 40.0])] {
        let (a, b) = (fit.screen(from), fit.screen(to));
        h.step(&json!({"drag": [[a.x, a.y], [b.x, b.y]], "steps": 6})).unwrap();
        h.frames_after_preview(3);
    }
    let over = fit.screen([0.0, 0.0]);
    h.call("ui.scroll", json!({"x": over.x, "y": over.y, "delta": 120}));
    h.frames(3);
    let (after, c, _) = canvas(&h, "after");
    assert_eq!(after, p, "the preview edits nothing");
    assert!(!c.window, "a drag opens nothing");
    let rect = c.preview.unwrap();
    assert_eq!(View::of(&fitted(rect, &after, &s, &none()), rect), fit, "still fitted where it was");
    assert_eq!(h.app.cam, model);
    // A click opens Edit Plate.
    h.step(&json!({"click": [over.x, over.y]})).unwrap();
    h.frames(3);
    assert!(canvas(&h, "click").1.window);
}
