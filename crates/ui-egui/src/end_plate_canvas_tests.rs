use super::*;
use crate::end_plate_geom::{no_room, stayed, stopped, through};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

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
fn set(p: &mut Value, section: &[Vec<[f64; 2]>], key: &str, value: f64) -> Result<Option<String>, String> {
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
    // The whole plate moves by grid steps from where it was grabbed, its holes with it.
    let mut p = base.clone();
    let note = drag_to(&mut p, &base, false, (&Hit::Plate, [5.0, 5.0]), [17.0, -2.0], &none(), &grid);
    let outline = |p: &Value| ["x0", "x1", "y0", "y1"].map(|f| p["plate"][f].as_str().unwrap_or("").to_string());
    assert_eq!(outline(&p), ["-50 mm", "70 mm", "-85 mm", "75 mm"]);
    assert_eq!((xy(&p, 0), note), ((json!("10 mm"), json!("67 mm")), None), "the holes ride along, by the same steps");
    // New holes take the direction kept for them while there are none; after that, the holes'.
    p["holes"] = json!([]);
    assert!(vertical(&p, true));
    assert_eq!(add_hole(&mut p, [5.0, 7.0], true), Some(0));
    assert_eq!(p["holes"][0], json!({"x": "5 mm", "y": "7 mm", "vertical": true}));
    assert!(vertical(&p, false));
}

/// The Hole tool's ghost shows the distances a selected hole shows (its edge to the plate's sides
/// and to the section), measured as the hole placed there would be.
#[test]
fn end_plate_ghost_hole_shows_its_distances_to_the_plate_and_the_section() {
    let (p, s) = (params(), ibeam());
    let ghost = ghost_dims(&p, false, &s, &none(), [40.0, -30.0], false, 1.0);
    assert_eq!(ghost.iter().map(|d| d.key).collect::<Vec<_>>(), ["ex", "ey", "px", "py"]);
    let mut placed = p.clone();
    add_hole(&mut placed, [40.0, -30.0], false);
    for d in &ghost {
        assert_eq!(d, &dim_of(&placed, &s, Some(1), d.key));
    }
    // Its edge (49) is 11 from the right side (60), 41 from the bottom.
    assert_eq!((ghost[0].value, ghost[1].value), (11.0, 41.0));
}

/// Moving the whole plate (a drag, `off`, `top`, Centre Plate) takes its holes with it; a hole an
/// expression places stays where it is, and the sketch says so.
#[test]
fn end_plate_moving_the_plate_moves_its_holes() {
    let vals = Vals::from([("a".to_string(), solidcraft_engine::doc::expr::Value::length(20.0))]);
    let mut base = params();
    base["holes"] = json!([{"x": "-30 mm", "y": "40 mm"}, {"x": "a", "y": "-40 mm"}]);
    let mut p = base.clone();
    let note = drag_to(&mut p, &base, false, (&Hit::Plate, [5.0, 5.0]), [17.0, -2.0], &vals, &Snap::new(&[], 1.0, Some(5.0)));
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["y1"].as_str()), (Some("-50 mm"), Some("75 mm")));
    assert_eq!(xy(&p, 0), (json!("-20 mm"), json!("35 mm")));
    assert_eq!(xy(&p, 1), xy(&base, 1), "the expression's hole stays");
    assert!(note.is_some() && note == stayed(1), "{note:?}");
    let of = |p: &Value, key: &str| dims(p, false, &ibeam(), &vals, None, 1.0).into_iter().find(|d| d.key == key).unwrap();
    let mut p = base.clone();
    let off = of(&p, "off");
    assert_eq!(apply_dim(&mut p, false, &off, 15.0, &vals), Ok(stayed(1)));
    assert_eq!((p["plate"]["x0"].as_str(), xy(&p, 0)), (Some("-45 mm"), (json!("-15 mm"), json!("40 mm"))));
    let top = of(&p, "top");
    apply_dim(&mut p, false, &top, 30.0, &vals).unwrap();
    assert_eq!((p["plate"]["y1"].as_str(), xy(&p, 0)), (Some("90 mm"), (json!("-15 mm"), json!("50 mm"))));
    assert_eq!(centre_plate(&mut p, false, &vals), Ok(stayed(1)));
    assert_eq!((p["plate"]["x0"].as_str(), xy(&p, 0)), (Some("-60 mm"), (json!("-30 mm"), json!("50 mm"))));
    assert_eq!(p["holes"][1]["x"], "a");
}

/// The Hole Edge Limit keeps a dragged hole (and the Hole tool's ghost) that far inside every
/// plate's edge, refuses a typed move past it, refuses a hole the plates have no room for, and
/// Mirror leaves out an image that would break it.
#[test]
fn end_plate_hole_edge_limit_clamps_refuses_and_skips() {
    let mut p = params();
    p["plate"]["edge_limit"] = json!("10 mm");
    let base = p.clone();
    let free = Snap::new(&[], 1.0, None);
    // Towards the right side: the centre stops at 60 - 10 - 9; into the corner, both ways.
    let note = drag_to(&mut p, &base, false, (&Hit::Hole(0), [0.0; 2]), [58.0, 20.0], &none(), &free);
    assert_eq!((xy(&p, 0), note), ((json!("41 mm"), json!("20 mm")), None));
    drag_to(&mut p, &base, false, (&Hit::Hole(0), [0.0; 2]), [100.0, 100.0], &none(), &free);
    assert_eq!(xy(&p, 0), (json!("41 mm"), json!("61 mm")));
    // The ghost is kept the same way.
    assert_eq!(clamp_hole(&p, &none(), [58.0, -90.0], false), Some([41.0, -61.0]));
    // A limit the plate leaves no room for: no ghost place, and a drag is refused with a note.
    let mut small = p.clone();
    small["plate"]["edge_limit"] = json!("60 mm");
    assert_eq!(clamp_hole(&small, &none(), [0.0, 0.0], false), None);
    let before = small.clone();
    assert_eq!(drag_to(&mut small, &before, false, (&Hit::Hole(0), [0.0; 2]), [0.0, 0.0], &none(), &free), Some(no_room()));
    assert_eq!(small, before);
    // A typed distance past the limit is refused, and nothing moves; one inside it is taken.
    p["holes"] = json!([{"x": "41 mm", "y": "20 mm"}]);
    let ex = dim(&p, &[], "ex");
    assert_eq!(ex.value, 10.0);
    let before = p.clone();
    assert_eq!(apply_dim(&mut p, false, &ex, 5.0, &none()), Err(tr!("error.end_plate_hole_limit").to_string()));
    assert_eq!(p, before);
    set(&mut p, &[], "ex", 20.0).unwrap();
    assert_eq!(p["holes"][0]["x"], "31 mm");
    // Mirror on a plate off the centreline: the image of the hole at x 41 would be 1 from the left
    // side (-40), so it is left out; the other's is added.
    let mut k = EndPlate { params: p.clone(), ..EndPlate::default() };
    k.params["plate"]["x0"] = json!("-40 mm");
    k.params["holes"] = json!([{"x": "41 mm", "y": "20 mm"}, {"x": "10 mm", "y": "-40 mm"}]);
    mirror(&mut k, &none());
    assert_eq!(k.params["holes"].as_array().map(Vec::len), Some(3));
    assert_eq!(k.params["holes"][2], json!({"x": "-10 mm", "y": "-40 mm", "vertical": false}));
    assert_eq!(k.canvas.note, Some(tr!("error.end_plate_mirror_skipped", n = &1.to_string()).to_string()));
    // The face plate's limit counts too (the holes are both plates'): a narrower one keeps the hole
    // nearer the middle.
    crate::dialogs_end_plate::set_face_plate(&mut p, true);
    p["face_plate"]["x1"] = json!("50 mm");
    assert_eq!(clamp_hole(&p, &none(), [58.0, 0.0], false), Some([31.0, 0.0]));
}

/// An edge dragged or a size typed in pushes the holes it comes nearer than the Hole Edge Limit
/// along with it, in the same edit; where they can't go (they would overlap, or there is no room),
/// the edge stops at the last size they fit, and the sketch says so.
#[test]
fn end_plate_edges_push_holes_and_stop_where_they_cannot_fit() {
    let mut base = params();
    base["plate"]["edge_limit"] = json!("10 mm");
    base["holes"] = json!([{"x": "20 mm", "y": "0 mm"}, {"x": "-40 mm", "y": "0 mm"}]);
    let grid = Snap::new(&[], 1.0, Some(5.0));
    let edge = |to: f64| {
        let mut work = base.clone();
        let note = drag_to(&mut work, &base, false, (&Hit::Edge(Side::X1), [0.0; 2]), [to, 0.0], &none(), &grid);
        (work, note)
    };
    // In to 30: hole 1 goes to 30 - 10 - 9; hole 2 stays.
    let (p, note) = edge(30.0);
    assert_eq!((p["plate"]["x1"].as_str(), xy(&p, 0).0, xy(&p, 1).0, note), (Some("30 mm"), json!("11 mm"), json!("-40 mm"), None));
    // Dragged back out within the same drag: the hole goes back where it was.
    assert_eq!(xy(&edge(60.0).0, 0).0, json!("20 mm"));
    // In to -20 would push hole 1 onto hole 2: the edge stops where they just clear (centres 18
    // apart: hole 1 at -22, the edge at -3).
    let (p, note) = edge(-20.0);
    assert_eq!((p["plate"]["x1"].as_str(), xy(&p, 0).0, note), (Some("-3 mm"), json!("-22 mm"), Some(stopped())));
    // A typed width pushes in from both sides.
    let mut p = base.clone();
    assert_eq!(set(&mut p, &[], "w", 60.0), Ok(None));
    assert_eq!((xy(&p, 0).0, xy(&p, 1).0), (json!("11 mm"), json!("-11 mm")));
    // A typed width they can't fit stops at the last one they do: 18 + 2 × 19 = 56.
    let mut p = base.clone();
    assert_eq!(set(&mut p, &[], "w", 40.0), Ok(Some(stopped())));
    assert_eq!((p["plate"]["x0"].as_str(), p["plate"]["x1"].as_str()), (Some("-28 mm"), Some("28 mm")));
    // A corner chamfer pushes a hole in the corner along its diagonal.
    let mut p = base.clone();
    p["holes"] = json!([{"x": "41 mm", "y": "61 mm"}]);
    let cor = Dim { key: "cor", value: 0.0, from: [0.0; 2], to: [0.0; 2], line: [[0.0; 2]; 2], hole: None, away: [0.0; 2] };
    assert_eq!(apply_dim(&mut p, false, &cor, 20.0, &none()), Ok(None));
    let h = holes(&p, &none())[0].unwrap();
    // Its edge 10 from the chamfer's line x + y = 120.
    assert!(((120.0 - h.x - h.y) / std::f64::consts::SQRT_2 - 19.0).abs() < 1e-3, "{h:?}");
}

/// A push never lets two slots cross: their centre lines 0 apart overlap, though their ends are
/// farther apart than the holes.
#[test]
fn end_plate_edges_never_push_a_slot_across_another() {
    let mut base = params();
    base["plate"]["edge_limit"] = json!("10 mm");
    base["plate"]["y1"] = json!("130 mm");
    base["slot"] = json!("80 mm");
    base["holes"] = json!([{"x": "0 mm", "y": "65 mm", "vertical": true}, {"x": "0 mm", "y": "0 mm", "vertical": false}]);
    let grid = Snap::new(&[], 1.0, Some(5.0));
    let mut p = base.clone();
    // Down to 59 would push the vertical slot to (0, 0), across the horizontal one.
    let note = drag_to(&mut p, &base, false, (&Hit::Edge(Side::Y1), [0.0; 2]), [0.0, 59.0], &none(), &grid);
    let y = holes(&p, &none())[0].unwrap().y;
    assert_eq!(note, Some(stopped()));
    // Its lower end stays 18 (two radii) above the horizontal slot.
    assert!(y - 40.0 >= 18.0 - 1e-3, "{y}");
}

/// A push keeps the holes clear on every plate, each with its own hole size and slot: round holes
/// on the plate being edited, slots on the face plate.
#[test]
fn end_plate_edges_keep_the_face_plates_slots_clear() {
    let mut base = params();
    base["plate"]["edge_limit"] = json!("10 mm");
    base["holes"] = json!([{"x": "20 mm", "y": "0 mm"}, {"x": "-30 mm", "y": "0 mm"}]);
    crate::dialogs_end_plate::set_face_plate(&mut base, true);
    base["face_plate"]["slot"] = json!("30 mm");
    let grid = Snap::new(&[], 1.0, Some(5.0));
    let mut p = base.clone();
    // In to 20 would push hole 1 to 1: round holes 31 apart clear, 30 slots don't (48 needed).
    let note = drag_to(&mut p, &base, false, (&Hit::Edge(Side::X1), [0.0; 2]), [20.0, 0.0], &none(), &grid);
    let h = holes(&p, &none());
    assert_eq!(note, Some(stopped()));
    assert!(h[0].unwrap().x - h[1].unwrap().x >= 48.0 - 1e-3, "{h:?}");
}

/// Hole Edge Limit 0 (or unset) is no rule at all: a hole drags past the plate's edge, an edge
/// moves through a hole, a typed move off the plate is taken and Mirror skips nothing.
#[test]
fn end_plate_hole_edge_limit_0_sets_no_rule() {
    let base = params();
    let free = Snap::new(&[], 1.0, None);
    let mut p = base.clone();
    assert_eq!(drag_to(&mut p, &base, false, (&Hit::Hole(0), [0.0; 2]), [100.0, 90.0], &none(), &free), None);
    assert_eq!(xy(&p, 0), (json!("100 mm"), json!("90 mm")));
    assert_eq!(clamp_hole(&base, &none(), [100.0, 90.0], false), Some([100.0, 90.0]));
    // The right edge in to -20, through the hole at x 0: the hole stays, the edge goes all the way.
    let mut p = base.clone();
    assert_eq!(drag_to(&mut p, &base, false, (&Hit::Edge(Side::X1), [0.0; 2]), [-20.0, 0.0], &none(), &free), None);
    assert_eq!((p["plate"]["x1"].as_str(), xy(&p, 0)), (Some("-20 mm"), xy(&base, 0)));
    let mut p = base.clone();
    assert_eq!(set(&mut p, &[], "hx", 100.0), Ok(None));
    assert_eq!(p["holes"][0]["x"], "100 mm");
    let mut k = EndPlate { params: base.clone(), ..EndPlate::default() };
    k.params["holes"] = json!([{"x": "70 mm", "y": "0 mm"}]);
    mirror(&mut k, &none());
    assert_eq!((k.params["holes"].as_array().map(Vec::len), k.canvas.note), (Some(2), None));
}

/// With Face Plate ticked, moving the plate (a drag, `off`, `top`, Centre Plate) moves both plates
/// and the holes by the same delta, whichever plate is edited; a drag is one Undo step. An
/// expression driving either plate's outline refuses the move, so they never come apart.
#[test]
fn end_plate_moving_the_plate_moves_both_plates() {
    let mut base = params();
    crate::dialogs_end_plate::set_face_plate(&mut base, true);
    base["face_plate"]["x0"] = json!("-40 mm");
    let outline = |p: &Value, key: &str| ["x0", "x1", "y0", "y1"].map(|f| p[key][f].as_str().unwrap_or("").to_string());
    let grid = Snap::new(&[], 1.0, Some(5.0));
    for face in [false, true] {
        let mut k = EndPlate { params: base.clone(), face, ..EndPlate::default() };
        let mut work = base.clone();
        assert_eq!(drag_to(&mut work, &base, face, (&Hit::Plate, [5.0, 5.0]), [17.0, -2.0], &none(), &grid), None);
        commit(&mut k, work, face);
        assert_eq!(outline(&k.params, "plate"), ["-50 mm", "70 mm", "-85 mm", "75 mm"], "face {face}");
        assert_eq!(outline(&k.params, "face_plate"), ["-30 mm", "70 mm", "-85 mm", "75 mm"], "face {face}");
        assert_eq!(xy(&k.params, 0), (json!("10 mm"), json!("67 mm")));
        assert!(step(&mut k, true));
        assert_eq!(k.params, base, "one step back puts both plates and the holes back");
    }
    // Typed `off` and `top`, and Centre Plate, from the face plate.
    let mut p = base.clone();
    let of = |p: &Value, key: &str| dims(p, true, &[], &none(), None, 1.0).into_iter().find(|d| d.key == key).unwrap();
    let off = of(&p, "off");
    apply_dim(&mut p, true, &off, 20.0, &none()).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["face_plate"]["x0"].as_str(), xy(&p, 0).0), (Some("-50 mm"), Some("-30 mm"), json!("10 mm")));
    let top = of(&p, "top");
    apply_dim(&mut p, true, &top, 90.0, &none()).unwrap();
    assert_eq!((p["plate"]["y1"].as_str(), p["face_plate"]["y1"].as_str(), xy(&p, 0).1), (Some("90 mm"), Some("90 mm"), json!("82 mm")));
    assert_eq!(centre_plate(&mut p, true, &none()), Ok(None));
    assert_eq!((p["plate"]["x0"].as_str(), p["face_plate"]["x0"].as_str(), xy(&p, 0).0), (Some("-70 mm"), Some("-50 mm"), json!("-10 mm")));
    // An expression drives the face plate's outline: the end plate's move is refused too.
    let vals = Vals::from([("a".to_string(), solidcraft_engine::doc::expr::Value::length(40.0))]);
    let mut p = base.clone();
    p["face_plate"]["x1"] = json!("a + 20 mm");
    assert!(drives_expression(&p, false, &Hit::Plate));
    let before = p.clone();
    let off = dim_of(&p, &[], None, "off");
    assert_eq!(apply_dim(&mut p, false, &off, 20.0, &vals), Err(driven()));
    assert_eq!(centre_plate(&mut p, true, &vals), Err(driven()));
    assert_eq!(p, before);
    // Edges and typed `w` still change only the plate edited.
    set(&mut p, &[], "w", 100.0).unwrap();
    assert_eq!((p["plate"]["x0"].as_str(), p["face_plate"]["x0"].as_str()), (Some("-50 mm"), Some("-40 mm")));
}

/// The other plate's holes are drawn dotted, each at that plate's own size, over this plate's
/// filled holes: a round hole inside this plate's slot (or a slot no longer than it) still shows.
#[test]
fn end_plate_sketch_draws_the_other_plates_holes_over_this_plates() {
    let mut p = params();
    p["slot"] = json!("20 mm");
    crate::dialogs_end_plate::set_face_plate(&mut p, true);
    p["face_plate"]["slot"] = json!("0 mm");
    let t = Tokens::get();
    let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
    let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0));
    // (this plate, the other's radius and slot): the end plate slotted 20, the face plate round.
    for (face, r, slot) in [(false, 9.0, 0.0), (true, 9.0, 20.0)] {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let drawn = Drawn { params: &p, face, vals: &none(), vertical: false, marks: false, mating: None, member: [None, None] };
            paint(&ui.ctx().layer_painter(egui::LayerId::background()), rect, &view, &drawn, &[], &[], None, None);
        });
        // This shape-only test has no renderer to consume the frame's font texture delta.
        out.textures_delta.clear();
        let shapes: Vec<&Shape> = out.shapes.iter().map(|c| &c.shape).collect();
        // This plate's hole, filled; the other's dots after it.
        let filled = shapes.iter().rposition(|s| matches!(s, Shape::Path(q) if q.fill == t.control_fill));
        let dots: Vec<(usize, [Pos2; 2])> = shapes
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                Shape::LineSegment { points, stroke } if stroke.width == 1.2 && stroke.color == t.text_dim => Some((i, *points)),
                _ => None,
            })
            .collect();
        assert!(filled.is_some_and(|f| !dots.is_empty() && dots.iter().all(|(i, _)| *i > f)), "face {face}: {filled:?} {:?}", dots.first());
        // On the other plate's own outline: round at (0, 72), or slotted 20 along x.
        let h = Hole { x: 0.0, y: 72.0, vertical: false };
        let [a, b] = slot_ends(&h, slot).map(|q| view.screen(q));
        for q in dots.iter().flat_map(|(_, d)| *d) {
            assert!((seg_dist(q, a, b) - r as f32).abs() < 0.5, "face {face}: {q:?} is off the other plate's hole");
        }
    }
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
    k.params["holes"] = json!([{"x": "-40 mm", "y": "50 mm"}, {"x": "10 mm", "y": "0 mm"}, {"x": "30 mm", "y": "-50 mm", "vertical": true}]);
    let vals = none();
    centre(&mut k, &vals);
    assert_eq!((k.params["plate"]["x0"].as_str(), k.params["plate"]["x1"].as_str()), (Some("-70 mm"), Some("70 mm")));
    let xs: Vec<&str> = k.params["holes"].as_array().unwrap().iter().filter_map(|h| h["x"].as_str()).collect();
    assert_eq!((xs, k.canvas.note.as_deref()), (vec!["-50 mm", "0 mm", "20 mm"], None), "the holes move with the plate");
    centre(&mut k, &vals);
    assert_eq!(k.canvas.note.as_deref(), Some(tr!("error.end_plate_centred")));
    mirror(&mut k, &vals);
    let holes = k.params["holes"].as_array().unwrap().clone();
    assert_eq!(holes.len(), 5, "the hole on the centreline has no mirror: {holes:?}");
    assert_eq!(holes[3], json!({"x": "50 mm", "y": "50 mm", "vertical": false}));
    assert_eq!(holes[4], json!({"x": "-20 mm", "y": "-50 mm", "vertical": true}));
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
    editor_on(1, [18.5, 0.0, 300.0])
}

/// [`editor`] on `posts` 300 mm posts 100 apart (`Post`, `Post2`, …), the end at `first` picked.
fn editor_on(posts: usize, first: [f64; 3]) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    for i in 0..posts {
        let (body, path) =
            if i == 0 { ("Post".to_string(), "Post path".to_string()) } else { (format!("Post{}", i + 1), format!("Post path {}", i + 1)) };
        let x = 100 * i;
        for (c, p) in [
            ("sketch.create", json!({"plane": "XY", "name": path})),
            ("sketch.options", json!({"sketch_3d": true})),
            ("sketch.line3d", json!({"points": [[x, 0, 0], [x, 0, 300]]})),
            ("sketch.finish", json!({})),
            ("frame.member", json!({"sketch": path, "body_name": body, "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}})),
        ] {
            let r = h.call("engine.execute", json!({"command": c, "params": p}));
            assert_eq!(r["ok"], true, "{c}: {r}");
        }
    }
    let r = h.call("engine.execute", json!({"command": "select.set", "params": {"items": [{"type": "face", "body": "Post", "point": first}]}}));
    assert_eq!(r["ok"], true, "{r}");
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

/// The sketch's values are millimetres, shown to 0.1: Enter on the text the box opened with
/// changes nothing, whatever the design's unit.
#[test]
fn accepting_an_end_plate_value_unchanged_keeps_the_plate() {
    for unit in ["in", "mm"] {
        let mut h = editor();
        std::sync::Arc::make_mut(&mut h.app.session.doc).units = unit.into();
        if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            k.params["plate"]["x1"] = json!("40.02 mm");
        }
        h.frames_after_preview(3);
        open_window(&mut h);
        let (before, c, s) = canvas(&h, unit);
        let view = View::of(&c.big.cam.unwrap(), c.big.rect.unwrap());
        let w = dims(&before, false, &s, &none(), None, f64::from(view.scale)).into_iter().find(|d| d.key == "w").unwrap();
        let at = label_rect(&w, &view).center();
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(3);
        assert_eq!(canvas(&h, unit).1.big.edit.map(|e| e.2).as_deref(), Some("80"), "{unit}");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames_after_preview(5);
        let (after, c, _) = canvas(&h, unit);
        assert!(c.big.edit.is_none(), "{unit}: Enter closes the box");
        assert_eq!(after["plate"], before["plate"], "{unit}");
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
    // The Undo and Redo buttons step through the sketch's edits too, Redo although the design has
    // none of its own.
    assert!(h.app.session.redo.is_empty());
    h.step(&json!({"click": {"handle": "titlebar:undo"}})).unwrap();
    h.frames(2);
    assert_eq!(x1(&h, "button undo"), "50 mm");
    h.step(&json!({"click": {"handle": "titlebar:redo"}})).unwrap();
    h.frames_after_preview(3);
    assert_eq!(x1(&h, "button redo"), "60 mm");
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

/// With the dialog in its own window (#12266) no card stands in the view (#34244 review): Edit
/// Plate… still opens the large sketch, against the view's right edge; docking the dialog moves it
/// beside the card, and moving the dialog out again leaves it open. Before, the window took its
/// place from the card alone, so without one the button showed nothing.
#[test]
fn end_plate_edit_plate_window_opens_with_the_dialog_in_its_own_window() {
    let mut h = editor();
    h.ctx.set_embed_viewports(false);
    h.os_windows.push(crate::dialog_window::viewport());
    let out = |h: &crate::scenario::Harness| h.app.dialog.as_ref().is_some_and(|d| crate::dialog_window::shows(&h.app.dialog_window, d));
    h.app.start("ui.dialog_pop_out");
    h.frames(4);
    assert!(out(&h), "the dialog is in its own window");
    assert_eq!(h.app.viewport.dialog_rect, None, "no card in the view");
    open_window(&mut h);
    let (_, open, _) = canvas(&h, "moved out");
    let alone = open.window_rect.expect("the window is drawn");
    assert!(open.big.rect.is_some_and(|sketch| alone.contains_rect(sketch)), "with its sketch: {alone:?} {:?}", open.big.rect);
    assert!(h.app.viewport.rect.is_some_and(|view| view.contains_rect(alone)), "inside the view: {alone:?}");
    h.app.start("ui.dialog_pop_out");
    h.frames(4);
    let (beside, card) = (canvas(&h, "docked").1.window_rect.expect("still open"), h.app.viewport.dialog_rect.expect("the card is back"));
    assert!(!out(&h) && beside.right() <= card.left(), "left of the card: {beside:?} {card:?}");
    assert!(alone.right() > beside.right() + 0.5 * card.width(), "without the card it takes the view's edge: {alone:?} {beside:?}");
    h.app.start("ui.dialog_pop_out");
    h.frames(4);
    assert!(out(&h));
    assert_eq!(canvas(&h, "moved out again").1.window_rect, Some(alone), "an open window stays open as the dialog moves out");
}

/// The Edit Plate sketch and the model view each move only for their own input: a pan in the
/// model leaves the sketch where it is, and a pan in the sketch leaves the model.
#[test]
fn end_plate_sketch_and_model_view_pan_on_their_own() {
    let mut h = editor();
    open_window(&mut h);
    let (_, c, _) = canvas(&h, "open");
    let (rect, sketch_cam) = (c.big.rect.unwrap(), c.big.cam.unwrap());
    let view = h.app.viewport.rect.unwrap();
    let nav_bar = h.app.viewport.layout.as_ref().map_or(Rect::NOTHING, |l| l.navigation);
    // A spot of the model view nothing covers.
    let free = (1..20)
        .flat_map(|i| (1..10).map(move |j| view.lerp_inside(egui::vec2(i as f32 / 20.0, j as f32 / 10.0))))
        .find(|p| !crate::shell::covered(&h.app, *p) && !nav_bar.expand(40.0).contains(*p) && !rect.expand(40.0).contains(*p))
        .expect("some of the model view shows");
    let model = h.app.cam;
    h.step(&json!({"drag": [[free.x, free.y], [free.x + 60.0, free.y + 30.0]], "button": "middle", "steps": 6})).unwrap();
    h.frames(3);
    assert_ne!(h.app.cam.target, model.target, "the middle drag pans the model");
    assert_eq!(canvas(&h, "model pan").1.big.cam.unwrap(), sketch_cam, "and leaves the sketch");
    let model = h.app.cam;
    let at = rect.center();
    h.step(&json!({"drag": [[at.x, at.y], [at.x + 40.0, at.y + 20.0]], "button": "middle", "steps": 6})).unwrap();
    h.frames(3);
    let panned = canvas(&h, "sketch pan").1.big.cam.unwrap();
    assert_ne!(panned.target, sketch_cam.target, "the middle drag pans the sketch");
    assert_eq!(h.app.cam, model, "and leaves the model");
    // A right drag mapped to Pan moves the sketch as far as the same middle drag did, not by the
    // whole way from the press again on every frame, and leaves the model.
    assert_eq!(h.call("ui.prefs", json!({"nav_button_map": {"right": "pan"}}))["ok"], true);
    h.step(&json!({"drag": [[at.x, at.y], [at.x + 40.0, at.y + 20.0]], "button": "right", "steps": 6})).unwrap();
    h.frames(3);
    let right = canvas(&h, "right pan").1.big.cam.unwrap();
    let (step, again) = (panned.target - sketch_cam.target, right.target - panned.target);
    assert!(
        again.distance(step) < 1e-6 * panned.target.distance(sketch_cam.target).max(1.0),
        "the right drag pans steadily: {step:?} then {again:?}"
    );
    assert_eq!(h.app.cam, model, "and leaves the model");
}

/// A second button pressed and let go during a pan in the sketch (a stray click, or a chord's
/// button) leaves the pan going until its own button is released.
#[test]
fn end_plate_sketch_pan_goes_on_through_another_buttons_click() {
    use egui::{Event, Modifiers, PointerButton};
    let button = |pos, button, pressed| Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE };
    let mut h = editor();
    open_window(&mut h);
    let rect = canvas(&h, "open").1.big.rect.unwrap();
    let c = rect.center();
    let target = |h: &crate::scenario::Harness| canvas(h, "pan").1.big.cam.unwrap().target;
    h.frame_with(vec![Event::PointerMoved(c)]);
    h.frame_with(vec![button(c, PointerButton::Middle, true)]);
    let start = target(&h);
    for i in 1..=4 {
        h.frame_with(vec![Event::PointerMoved(c + egui::vec2(5.0 * i as f32, 0.0))]);
    }
    let before = target(&h);
    assert_ne!(before, start, "the middle drag pans the sketch");
    let at = c + egui::vec2(20.0, 0.0);
    h.frame_with(vec![button(at, PointerButton::Primary, true)]);
    h.frame_with(vec![button(at, PointerButton::Primary, false)]);
    for i in 5..=8 {
        h.frame_with(vec![Event::PointerMoved(c + egui::vec2(5.0 * i as f32, 0.0))]);
    }
    let after = target(&h);
    assert!((after - before).distance(before - start) < 1e-6 * before.distance(start), "the pan goes on: {start:?} {before:?} {after:?}");
    h.frame_with(vec![button(c + egui::vec2(40.0, 0.0), PointerButton::Middle, false)]);
}

/// A two-finger swipe pans the sketch to its last move, also when that move and the lift arrive
/// in one frame: the model view reads the same events first and must not end the sketch's swipe.
#[test]
fn end_plate_sketch_two_finger_pan_keeps_panning_as_the_fingers_lift() {
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
    let wheel = |phase, y| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: egui::vec2(0.0, y),
        phase,
        modifiers: Modifiers::NONE,
        source: MouseWheelSource::Trackpad,
    };
    let mut h = editor();
    open_window(&mut h);
    h.app.preferences.navigation.trackpad_pan = true;
    assert!(h.app.preferences.trackpad_pans(), "the preset pans with two fingers");
    let at = canvas(&h, "open").1.big.rect.unwrap().center();
    let cam = |h: &crate::scenario::Harness| canvas(h, "swipe").1.big.cam.unwrap();
    h.frame_with(vec![Event::PointerMoved(at)]);
    let (model, start) = (h.app.cam, cam(&h));
    h.frame_with(vec![wheel(TouchPhase::Start, 0.0)]);
    h.frame_with(vec![wheel(TouchPhase::Move, 20.0)]);
    let moved = cam(&h);
    assert_ne!(moved.target, start.target, "the swipe pans the sketch");
    h.frame_with(vec![wheel(TouchPhase::Move, 20.0), wheel(TouchPhase::End, 0.0)]);
    let lifted = cam(&h);
    assert_eq!(lifted.distance, start.distance, "the last move does not zoom");
    let (first, last) = (moved.target - start.target, lifted.target - moved.target);
    assert!(last.distance(first) < 1e-6 * moved.target.distance(start.target), "the last move pans as far: {first:?} then {last:?}");
    assert_eq!(h.app.cam, model, "and the model view stays");
}

/// A pick of an end the type can't take is refused with the reason, and Member Ends stays as
/// it was.
/// The axis view moves left of the Endplate Connector dialog, which takes the view's full
/// height instead of starting below it, and left of the Edit Plate window too while it is open.
#[test]
fn end_plate_dialog_and_its_edit_plate_window_keep_the_axis_view_to_their_left() {
    let mut h = editor();
    h.frames(4);
    let dialog = h.app.viewport.dialog_rect.expect("the dialog is drawn");
    let axis = h.app.viewport.layout.as_ref().unwrap().axis_view;
    assert!(axis.is_positive(), "the axis view is shown");
    crate::viewport_layout::tests::assert_top_left_of(axis, dialog);
    let top = crate::shell::tool_drag_rect(&h.app, h.app.viewport.rect.unwrap()).top();
    assert!((dialog.top() - top).abs() <= 1.0, "the dialog starts at the top of the room below the ribbon, {top}: {dialog:?}");
    open_window(&mut h);
    h.frames(4);
    let window = canvas(&h, "window").1.window_rect.unwrap();
    let axis = h.app.viewport.layout.as_ref().unwrap().axis_view;
    assert!(axis.is_positive(), "the axis view is still shown");
    crate::viewport_layout::tests::assert_top_left_of(axis, window.union(dialog));
}

/// In a narrow window with the Browser shown, the Edit Plate window leaves room on its left for
/// the axis view, which stays at the top left of it instead of dropping below the dialog.
#[test]
fn end_plate_edit_plate_window_leaves_the_axis_view_room_in_a_narrow_window() {
    let mut h = editor();
    h.app.ui.show_browser = true;
    h.call("ui.resize", json!({"width": 1280, "height": 1024}));
    h.frames(4);
    open_window(&mut h);
    h.frames(4);
    let dialog = h.app.viewport.dialog_rect.expect("the dialog is drawn");
    let window = canvas(&h, "window").1.window_rect.expect("the Edit Plate window is drawn");
    let axis = h.app.viewport.layout.as_ref().unwrap().axis_view;
    assert!(axis.is_positive(), "the axis view is shown");
    crate::viewport_layout::tests::assert_top_left_of(axis, window.union(dialog));
}

/// Where the room between the Browser and the dialog only just takes the Edit Plate window, the
/// window still opens: the axis view's room on its left gives way to it.
#[test]
fn end_plate_edit_plate_window_still_opens_where_it_only_just_fits() {
    let mut h = editor();
    h.app.ui.show_browser = true;
    h.call("ui.resize", json!({"width": 850, "height": 1024}));
    h.frames(4);
    let dialog = h.app.viewport.dialog_rect.expect("the dialog is drawn");
    let browser = h.app.shell.browser.expect("the Browser is shown");
    let room = dialog.left() - browser.right();
    assert!((260.0..370.0).contains(&room), "the room between the Browser and the dialog takes the window but not the axis view too: {room}");
    open_window(&mut h);
}

#[test]
fn end_plate_pick_of_an_end_that_does_not_fit_is_not_added() {
    let mut h = editor();
    let before = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(before.len(), 1);
    let st = h.app.session.model.state();
    let post = st.body("Post").unwrap();
    // The post's side is no member end.
    let side = solidcraft_engine::doc::appearance::faces_within(post, solidcraft_kernel::api::Vec3::new(20.0, 0.0, 150.0), 1e-6)[0];
    let sel = Sel::Face { body: "Post".into(), index: side, point: solidcraft_kernel::api::Vec3::new(20.0, 0.0, 150.0) };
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
    // Hole Edge Limit sits directly under the hole size (Bolts on the end plate).
    let row = |label: &str| h.widget(label).unwrap_or_else(|| panic!("no {label} row"))[1];
    assert!(row("Bolts") < row("Hole Edge Limit") && row("Hole Edge Limit") < row("Slot c-c"), "under Bolts, above Slot c-c");
    let dialog = h.app.viewport.dialog_rect.unwrap();
    assert!(dialog.bottom() <= history.top(), "the dialog {dialog:?} ends above History {history:?}");
    open_window(&mut h);
    let window = canvas(&h, "window").1.window_rect.unwrap();
    assert!(window.bottom() <= history.top(), "the window {window:?} ends above History {history:?}");
    // While the window is open the button says Close Edit Plate…, keeps its size and closes it.
    let open = crate::scenario::rect_of("end_plate:edit_plate").expect("Close Edit Plate…");
    assert!(h.widget("Close Edit Plate…").is_some(), "the button says Close Edit Plate…");
    assert_eq!(open.size(), button.size(), "the button keeps its size");
    h.step(&json!({"click": [open.center().x, open.center().y]})).unwrap();
    h.frames(2);
    assert!(!canvas(&h, "closed").1.window, "Close Edit Plate… closes the window");
    assert!(h.widget("Edit Plate…").is_some(), "and says Edit Plate… again");
    open_window(&mut h);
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

/// Top Chamfer is the member side: it comes first and edits the stored `bottom` (z = 0), and
/// Bottom Chamfer edits `top`. The hole chamfers follow the same rule.
#[test]
fn end_plate_top_chamfer_is_the_member_side() {
    let mut h = editor();
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.params["plate"]["chamfer"] = json!({"top": "1.1 mm", "bottom": "2.2 mm", "hole_top": "0.3 mm", "hole_bottom": "0.4 mm"});
    }
    h.frames_after_preview(3);
    let row = |label: &str| h.widget(label).unwrap_or_else(|| panic!("no {label} row"))[1];
    assert!(row("Top Chamfer") < row("Bottom Chamfer"), "Top Chamfer first");
    assert!(row("Hole Top Chamfer") < row("Hole Bottom Chamfer"), "Hole Top Chamfer first");
    for (value, label) in [("2.2 mm", "Top Chamfer"), ("1.1 mm", "Bottom Chamfer"), ("0.4 mm", "Hole Top Chamfer"), ("0.3 mm", "Hole Bottom Chamfer")]
    {
        assert!((row(value) - row(label)).abs() < 1.0, "{label} shows {value}");
    }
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

/// The Member Ends' picks, and whether the button labelled `label` is there and enabled.
fn ends_and_button(h: &crate::scenario::Harness, label: &str) -> (Vec<Sel>, Option<bool>) {
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap_or_default();
    let tree = h.output.accesskit_update.as_ref().unwrap();
    let button = tree
        .nodes
        .iter()
        .find_map(|(_, node)| (node.role() == egui::accesskit::Role::Button && node.label() == Some(label)).then(|| !node.is_disabled()));
    (items, button)
}

/// Apply to N adds every lit end to Member Ends in one go (one Undo step); Remove from N takes
/// out all but the first. Each is disabled at 0.
#[test]
fn end_plate_apply_to_the_lit_ends_and_remove_from_all_but_the_first() {
    let mut h = editor_on(3, [18.5, 0.0, 300.0]);
    let first = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(first.len(), 1);
    // The first post's foot and both ends of the other two light.
    assert_eq!(crate::dialogs_end_plate::lit_ends(&h.app).len(), 5);
    assert_eq!(ends_and_button(&h, "Apply to 5").1, Some(true), "Apply to 5 is offered");
    assert_eq!(ends_and_button(&h, "Remove from 0").1, Some(false), "nothing to remove");
    let at = h.widget("Apply to 5").unwrap();
    h.step(&json!({"click": at})).unwrap();
    h.frames_after_preview(30);
    let (items, apply) = ends_and_button(&h, "Apply to 0");
    assert_eq!(items.len(), 6, "{items:?}");
    assert_eq!(items[0], first[0], "the first end stays first");
    assert_eq!(apply, Some(false), "nothing left to apply");
    assert!(crate::dialogs_end_plate::lit_ends(&h.app).is_empty());
    assert_eq!(ends_and_button(&h, "Remove from 5").1, Some(true));
    // One Undo step takes the five back, Redo puts them in again.
    h.step(&json!({"key": "Z", "ctrl": true})).unwrap();
    h.frames_after_preview(30);
    assert_eq!(ends_and_button(&h, "Apply to 5").0, first, "Undo takes the five back at once");
    h.step(&json!({"key": "Y", "ctrl": true})).unwrap();
    h.frames_after_preview(30);
    assert_eq!(ends_and_button(&h, "Remove from 5").0.len(), 6, "Redo applies them again");
    let at = h.widget("Remove from 5").unwrap();
    h.step(&json!({"click": at})).unwrap();
    h.frames_after_preview(30);
    let (items, remove) = ends_and_button(&h, "Remove from 0");
    assert_eq!(items, first, "only the first end is left");
    assert_eq!(remove, Some(false));
    assert_eq!(ends_and_button(&h, "Apply to 5").1, Some(true), "the five light again");
}

/// A click on a lit end of a member the preview rebuilt (its other end has the type's plate
/// already) picks it, numbered as the design numbers that face: the lit end carries the
/// preview's number, which differs there.
#[test]
fn end_plate_click_on_a_lit_end_of_a_rebuilt_member_picks_it() {
    let mut h = editor_on(1, [18.5, 0.0, 0.0]);
    assert!(h.app.preview.effective_replaced().contains(&"Post".to_string()), "the preview rebuilds the post");
    let top = solidcraft_kernel::api::Vec3::new(18.5, 0.0, 300.0);
    let design = solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Post").unwrap(), top, 1e-6)[0];
    let lit = crate::dialogs_end_plate::lit_ends(&h.app);
    assert_eq!(lit.len(), 1, "its top lights");
    assert_ne!(lit[0].1, design, "the preview numbers the top differently");
    h.app.fit_view();
    h.frames(2);
    h.step(&json!({"click": {"world": [top.x, top.y, top.z]}})).unwrap();
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2, "{items:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(matches!(&items[1], Sel::Face { body, index, .. } if body == "Post" && *index == design), "{items:?}");
    assert!(crate::dialogs_end_plate::lit_ends(&h.app).is_empty(), "nothing left to light");
}

/// While the inspect reply is from before a pick (the preview is still computing), an end picked
/// since still lights there under the preview's number for it: Apply doesn't count it, and a
/// click on Apply leaves it picked.
#[test]
fn end_plate_apply_on_a_stale_inspect_keeps_the_picked_end() {
    let mut h = editor_on(1, [18.5, 0.0, 0.0]);
    let stale = h.app.preview.report.clone();
    let top = solidcraft_kernel::api::Vec3::new(18.5, 0.0, 300.0);
    h.app.fit_view();
    h.frames(2);
    h.step(&json!({"click": {"world": [top.x, top.y, top.z]}})).unwrap();
    h.frames_after_preview(30);
    let picked = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(picked.len(), 2, "{picked:?}");
    // The reply from before the pick comes back, as it does while the next one computes.
    h.app.preview.report = stale;
    h.frames(2);
    assert_eq!(crate::dialogs_end_plate::lit_ends(&h.app).len(), 1, "the stale reply lights the top");
    let counted = ends_and_button(&h, "Apply to 0").1;
    let at = h.widget("Apply to 0").or_else(|| h.widget("Apply to 1")).expect("Apply");
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap(), picked, "the top stays picked");
    assert_eq!(counted, Some(false), "the picked top is not counted");
}

/// What lights under `at` (world) once the pointer is there, and whether it is drawn through.
fn hover_at(h: &mut crate::scenario::Harness, at: [f64; 3]) -> (Option<crate::viewport::Hit>, bool) {
    h.step(&json!({"move": {"world": at}})).unwrap();
    h.frames(3);
    (h.app.viewport.hover.clone(), h.app.viewport.hover_profile_behind)
}

/// Whether `hit` is a face of `body` (the index too, when given).
fn on_face(hit: &Option<crate::viewport::Hit>, body: &str, index: Option<usize>) -> bool {
    matches!(hit, Some(crate::viewport::Hit::Face { body: b, index: i, .. }) if b == body && index.is_none_or(|x| x == *i))
}

/// Members of a 40 tube, each on its own 3D sketch line: (body name, [start, end]).
fn add_members(h: &mut crate::scenario::Harness, members: &[(&str, [[f64; 3]; 2])]) {
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    for (name, points) in members {
        let path = format!("{name} path");
        for (c, p) in [
            ("sketch.create", json!({"plane": "XY", "name": path})),
            ("sketch.options", json!({"sketch_3d": true})),
            ("sketch.line3d", json!({"points": points})),
            ("sketch.finish", json!({})),
            ("frame.member", json!({"sketch": path, "body_name": name, "profile": tube})),
        ] {
            let r = h.call("engine.execute", json!({"command": c, "params": p}));
            assert_eq!(r["ok"], true, "{c}: {r}");
        }
    }
}

/// The column `Col` up Z at the origin, and the beam's line along +X whose end (x = 20) butts
/// against the column's side.
const COL: (&str, [[f64; 3]; 2]) = ("Col", [[0.0, 0.0, 0.0], [0.0, 0.0, 300.0]]);
const BEAM: (&str, [[f64; 3]; 2]) = ("Beam", [[20.0, 0.0, 150.0], [300.0, 0.0, 150.0]]);
/// A point on the beam's end face, on its bottom wall.
const BEAM_END: [f64; 3] = [20.0, 0.0, 131.5];

/// The view looking at [`BEAM_END`] from -x (a little from above and the side), through the column.
fn look_at_beam_end(h: &mut crate::scenario::Harness) {
    h.app.cam.target = solidcraft_kernel::api::Vec3::new(BEAM_END[0], BEAM_END[1], BEAM_END[2]);
    h.app.cam.distance = 800.0;
    h.app.cam.yaw = std::f64::consts::FRAC_PI_2 + 0.2;
    h.app.cam.pitch = 0.2;
    h.frames(2);
}

/// Open the Endplate Connector editor with the column's top picked first.
fn open_end_plate_on_column(h: &mut crate::scenario::Harness) {
    let r =
        h.call("engine.execute", json!({"command": "select.set", "params": {"items": [{"type": "face", "body": "Col", "point": [18.5, 0, 300]}]}}));
    assert_eq!(r["ok"], true, "{r}");
    h.call("ui.start", json!({"command": "frame.end_plate"}));
    h.frames_after_preview(30);
    assert!(h.app.dialog.is_some(), "{:?}", h.app.status);
}

/// The beam's end face's index.
fn beam_end_face(h: &crate::scenario::Harness) -> usize {
    let at = solidcraft_kernel::api::Vec3::new(BEAM_END[0], BEAM_END[1], BEAM_END[2]);
    solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Beam").unwrap(), at, 1e-6)[0]
}

/// A beam butted against a column has its end face behind the column: while the Endplate
/// Connector picks ends it lights and is picked through the column, and through a box in front;
/// without the dialog the same pointer is on the column, and End Cap still picks what is in front.
#[test]
fn end_plate_picks_a_member_end_through_the_bodies_in_front() {
    let mut h = crate::scenario::Harness::new();
    add_members(&mut h, &[COL, BEAM]);
    let end = BEAM_END;
    let design = beam_end_face(&h);
    look_at_beam_end(&mut h);
    let (hit, _) = hover_at(&mut h, end);
    assert!(on_face(&hit, "Col", None), "without the dialog the column is in front: {hit:?}");
    // A box in front of both.
    let r = h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20, "center": [-60, 16, 148], "operation": "new", "body_name": "Cover"}}));
    assert_eq!(r["ok"], true, "{r}");
    h.frames(2);
    let (hit, _) = hover_at(&mut h, end);
    assert!(on_face(&hit, "Cover", None), "the box is in front: {hit:?}");
    open_end_plate_on_column(&mut h);
    let (hit, through) = hover_at(&mut h, end);
    assert!(on_face(&hit, "Beam", Some(design)), "the beam's end, through the box and the column: {hit:?}");
    assert!(through, "drawn through what hides it");
    // A click takes it, as a click on an end in plain view does.
    h.step(&json!({"click": {"world": end}})).unwrap();
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2, "{items:?} {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!(matches!(&items[1], Sel::Face { body, index, .. } if body == "Beam" && *index == design), "{items:?}");
    // End Cap picks the same faces but only Endplate picks through: the box in front is its hover.
    h.app.dialog = None;
    h.frames(2);
    h.call("ui.start", json!({"command": "frame.end_cap"}));
    h.frames(3);
    assert!(h.app.dialog.is_some(), "{:?}", h.app.status);
    let (hit, through) = hover_at(&mut h, end);
    assert!(on_face(&hit, "Cover", None), "End Cap picks the nearest face: {hit:?}");
    assert!(!through, "and draws it as usual");
}

/// The end faces the view picks through are read again when the design changes: a beam added
/// after the editor first picked is picked through the column the next time.
#[test]
fn end_plate_picks_the_ends_of_a_member_added_since() {
    let mut h = crate::scenario::Harness::new();
    add_members(&mut h, &[COL]);
    look_at_beam_end(&mut h);
    open_end_plate_on_column(&mut h);
    let (hit, _) = hover_at(&mut h, BEAM_END);
    assert!(!matches!(hit, Some(crate::viewport::Hit::Face { .. })), "no end there yet: {hit:?}");
    h.app.dialog = None;
    h.frames(2);
    add_members(&mut h, &[BEAM]);
    let design = beam_end_face(&h);
    open_end_plate_on_column(&mut h);
    let (hit, _) = hover_at(&mut h, BEAM_END);
    assert!(on_face(&hit, "Beam", Some(design)), "the new beam's end: {hit:?}");
}

/// Hovering a Member Ends row lights its end's plate in the view: the plate covers the end face
/// the row lights. No hover, no plate.
#[test]
fn end_plate_hovered_member_end_lights_its_plate() {
    let mut h = editor_on(2, [18.5, 0.0, 300.0]);
    let top = solidcraft_kernel::api::Vec3::new(118.5, 0.0, 300.0);
    let index = solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Post2").unwrap(), top, 1e-6)[0];
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Face { body: "Post2".into(), index, point: top });
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2);
    let opaque = |h: &crate::scenario::Harness| -> usize {
        let scene = crate::viewport::build_highlight(&h.app);
        scene.blocks.iter().flat_map(|b| b.bytes.opaque.iter()).map(|r| r.len()).sum()
    };
    assert_eq!(crate::dialogs_end_plate::hovered_plate(&h.app), None);
    let unlit = opaque(&h);
    h.app.dialog.as_mut().unwrap().list_hover = Some((0, items[1].clone()));
    assert_eq!(crate::dialogs_end_plate::hovered_plate(&h.app), Some("EP-1.2"));
    let lit = opaque(&h);
    assert!(lit > unlit, "the hovered end's plate lights: {lit} > {unlit}");
    h.app.preview.plates.retain(|(name, _)| name != "EP-1.2");
    assert!(opaque(&h) < lit, "what lit is the plate's mesh");
}

/// The pointer over an end's plate in the view lights that end's Member Ends row, and the plate
/// itself, as hovering the row lights it.
#[test]
fn end_plate_plate_under_the_pointer_lights_its_row() {
    let mut h = editor_on(2, [18.5, 0.0, 300.0]);
    let top = solidcraft_kernel::api::Vec3::new(118.5, 0.0, 300.0);
    let index = solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Post2").unwrap(), top, 1e-6)[0];
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Face { body: "Post2".into(), index, point: top });
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2);
    let label = h.app.dialog.as_ref().unwrap().inputs[0].label;
    h.step(&json!({"click": {"handle": format!("dialog:list_toggle:{label}")}})).unwrap();
    h.frames(2);
    // Straight down on the posts' tops.
    h.app.cam.target = solidcraft_kernel::api::Vec3::new(50.0, 0.0, 300.0);
    h.app.cam.distance = 800.0;
    h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
    h.frames(2);
    let mesh = h.app.preview.plates.iter().find(|(name, _)| name == "EP-1.2").map(|(_, m)| m.clone()).expect("the second end's plate");
    let c = solidcraft_engine::geom::MeshGeom::bounds(&*mesh).center();
    h.step(&json!({"move": {"world": [c.x, c.y, c.z]}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().view_hover, Some((0, items[1].clone())));
    assert!(crate::scenario::rect_of(&format!("dialog:lit:{label}:1")).is_some(), "its row is lit");
    let opaque = |h: &crate::scenario::Harness| -> usize {
        let scene = crate::viewport::build_highlight(&h.app);
        scene.blocks.iter().flat_map(|b| b.bytes.opaque.iter()).map(|r| r.len()).sum()
    };
    let lit = opaque(&h);
    h.app.preview.plates.retain(|(name, _)| name != "EP-1.2");
    assert!(opaque(&h) < lit, "the plate under the pointer stays lit");
}

/// A plain click on a picked end's plate keeps the end picked and marks its Member Ends row;
/// Ctrl+click takes the end out.
#[test]
fn end_plate_click_on_a_picked_end_marks_its_row_and_ctrl_click_takes_it_out() {
    let mut h = editor_on(2, [18.5, 0.0, 300.0]);
    let top = solidcraft_kernel::api::Vec3::new(118.5, 0.0, 300.0);
    let index = solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Post2").unwrap(), top, 1e-6)[0];
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Face { body: "Post2".into(), index, point: top });
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2);
    let label = h.app.dialog.as_ref().unwrap().inputs[0].label;
    h.app.cam.target = solidcraft_kernel::api::Vec3::new(50.0, 0.0, 300.0);
    h.app.cam.distance = 800.0;
    h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
    h.frames(2);
    let mesh = h.app.preview.plates.iter().find(|(name, _)| name == "EP-1.2").map(|(_, m)| m.clone()).expect("the second end's plate");
    let c = solidcraft_engine::geom::MeshGeom::bounds(&*mesh).center();
    h.step(&json!({"click": {"world": [c.x, c.y, c.z]}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, items, "still picked");
    assert_eq!(d.marked, Some((0, items[1].clone())));
    assert!(crate::scenario::rect_of(&format!("dialog:lit:{label}:1")).is_some(), "its row is marked");
    // Ctrl hides the preview to pick what it covers: the end face itself.
    h.step(&json!({"click": {"world": [top.x, top.y, top.z]}, "ctrl": true})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, items[..1], "Ctrl+click takes it out");
}

/// Shift+click on a picked end's plate (a toggle by default) takes the end out, as the row's ✕
/// does; the first end stays.
#[test]
fn end_plate_shift_click_on_a_plate_takes_its_end_out() {
    let mut h = editor_on(2, [18.5, 0.0, 300.0]);
    let top = solidcraft_kernel::api::Vec3::new(118.5, 0.0, 300.0);
    let index = solidcraft_engine::doc::appearance::faces_within(h.app.session.model.state().body("Post2").unwrap(), top, 1e-6)[0];
    h.app.dialog.as_mut().unwrap().inputs[0].items.push(Sel::Face { body: "Post2".into(), index, point: top });
    h.frames_after_preview(30);
    let items = h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap();
    assert_eq!(items.len(), 2);
    h.app.cam.target = solidcraft_kernel::api::Vec3::new(50.0, 0.0, 300.0);
    h.app.cam.distance = 800.0;
    h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
    h.frames(2);
    let mesh = h.app.preview.plates.iter().find(|(name, _)| name == "EP-1.2").map(|(_, m)| m.clone()).expect("the second end's plate");
    let c = solidcraft_engine::geom::MeshGeom::bounds(&*mesh).center();
    h.step(&json!({"move": {"world": [c.x, c.y, c.z]}})).unwrap();
    h.frames(3);
    h.step(&json!({"click": {"world": [c.x, c.y, c.z]}, "shift": true})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, items[..1]);
}

/// The open editor's state.
fn editing(h: &crate::scenario::Harness) -> EndPlate {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) => k.clone(),
        k => panic!("{k:?} {:?}", h.app.status),
    }
}

/// Click the dialog's widget `label` of `role` (a tick box and the segment beside it can show the
/// same words).
/// A widget scrolled out of the dialog's body (typing in a field lower down scrolls it there) is
/// scrolled back into view first, as a person would.
fn click(h: &mut crate::scenario::Harness, role: egui::accesskit::Role, label: &str) {
    let bounds = |h: &crate::scenario::Harness| {
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let b = tree
            .nodes
            .iter()
            .find_map(|(_, n)| (n.role() == role && n.label() == Some(label)).then(|| n.bounds()).flatten())
            .unwrap_or_else(|| panic!("no {role:?} {label}"));
        egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
    };
    let mut at = bounds(h);
    for _ in 0..8 {
        let Some(body) = crate::scenario::rect_of("dialog:body:viewport").filter(|body| !body.contains(at)) else { break };
        let delta = if at.y < body.top() { body.top() - at.y + 40.0 } else { body.bottom() - at.y - 40.0 };
        h.call("ui.scroll", json!({"x": body.center().x, "y": body.center().y, "delta": delta}));
        h.frames(30);
        at = bounds(h);
    }
    h.step(&json!({"click": [at.x, at.y]})).unwrap();
    h.frames_after_preview(5);
}

/// Click the dialog's tick box `label`.
fn tick(h: &mut crate::scenario::Harness, label: &str) {
    click(h, egui::accesskit::Role::CheckBox, label);
}

/// The End Plate | `other` switch shows its two segments side by side, never a dropdown.
fn side_by_side(h: &crate::scenario::Harness, other: &str) {
    use egui::accesskit::Role;
    let tree = h.output.accesskit_update.as_ref().unwrap();
    let has = |role: Role, label: &str| tree.nodes.iter().any(|(_, n)| n.role() == role && n.label() == Some(label));
    for label in ["End Plate", other] {
        assert!(has(Role::Button, label), "{label} is a segment");
        assert!(!has(Role::ComboBox, label), "{label} is not a dropdown");
    }
}

/// What OK sends.
fn sent(h: &crate::scenario::Harness) -> Value {
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::EndPlate(k) = &d.kind else { panic!("not the Endplate Connector") };
    crate::dialogs_end_plate::commands(&h.app, k, &d.inputs, &d.extra).unwrap()[0].1.clone()
}

/// Face Plate and Mating Surface: ticking one unticks the other and switches the segment to it;
/// both may be off. OK sends the one ticked, and `mating: null` once it is unticked (an edited
/// type's would stay otherwise).
#[test]
fn end_plate_face_plate_and_mating_surface_untick_each_other() {
    let mut h = editor();
    tick(&mut h, "Mating Surface");
    let k = editing(&h);
    assert!(k.mating && !k.face, "the segment shows the Mating Surface");
    side_by_side(&h, "Mating Surface");
    // Its holes start as the end plate's: M16's clearance, its slot, no chamfers.
    assert_eq!(k.params["mating"], json!({"hole": "18 mm", "slot": "0 mm", "hole_top": "0 mm", "hole_bottom": "0 mm"}));
    assert!(k.params.get("face_plate").is_none());
    assert_eq!(sent(&h)["mating"], k.params["mating"]);
    tick(&mut h, "Face Plate");
    let k = editing(&h);
    assert!(k.face && !k.mating, "the segment shows the Face Plate");
    side_by_side(&h, "Face Plate");
    assert!(k.params["face_plate"].is_object() && !crate::dialogs_end_plate::mating_on(&k.params), "{}", k.params);
    tick(&mut h, "Mating Surface");
    let k = editing(&h);
    assert!(k.mating && !k.face && k.params.get("face_plate").is_none(), "{}", k.params);
    let p = sent(&h);
    assert!(p["mating"].is_object() && p.get("face_plate").is_none(), "{p}");
    // Unticked: neither, and OK takes the Mating Surface off.
    tick(&mut h, "Mating Surface");
    let k = editing(&h);
    assert!(!k.mating && !k.face && k.params.get("face_plate").is_none(), "{}", k.params);
    assert_eq!(sent(&h).get("mating"), Some(&Value::Null));
}

/// With the Mating Surface shown, the dialog has its hole fields (Hole Ø, Slot c-c, Slot
/// Direction, the hole chamfers) and not the plate's; a value typed there is the Mating
/// Surface's, not the end plate's. End Plate in the segment goes back to the plate's fields.
#[test]
fn end_plate_mating_segment_shows_mating_fields() {
    let mut h = editor();
    let plate = ["Thickness", "Corner Chamfer", "Top Chamfer", "Bottom Chamfer", "Bolts", "Hole Edge Limit"];
    let holes = ["Hole ⌀", "Slot c-c", "Slot Direction", "Hole Top Chamfer", "Hole Bottom Chamfer"];
    assert!(h.widget("Hole ⌀").is_none() && h.widget("Bolts").is_some());
    tick(&mut h, "Mating Surface");
    for label in holes {
        assert!(h.widget(label).is_some(), "{label} is shown");
    }
    for label in plate {
        assert!(h.widget(label).is_none(), "{label} is the plate's");
    }
    h.step(&json!({"widget": "18 mm", "near": "Hole ⌀"})).unwrap();
    h.step(&json!({"key": "A", "ctrl": true})).unwrap();
    h.step(&json!({"text": "22 mm"})).unwrap();
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames_after_preview(3);
    let k = editing(&h);
    assert_eq!(k.params["mating"]["hole"], "22 mm", "{}", k.params);
    assert!(k.params["plate"].get("hole").is_none(), "the end plate keeps its bolt's clearance: {}", k.params);
    // The segment's End Plate side: the plate's fields, the Mating Surface still ticked.
    click(&mut h, egui::accesskit::Role::Button, "End Plate");
    let k = editing(&h);
    assert!(!k.mating && crate::dialogs_end_plate::mating_on(&k.params));
    assert!(h.widget("Bolts").is_some() && h.widget("Hole ⌀").is_none());
}

/// The Mating Faces line counts the inspect reply's kinds, their ends and the kinds in conflict;
/// Showing names the kind shown and its ends, and Thickness is its wall (both walls of a tube).
#[test]
fn end_plate_mating_faces_line_counts_conflicts() {
    let mut h = editor();
    tick(&mut h, "Mating Surface");
    let kind = |label: &str, ends: Value, thickness: f64, tube: bool, conflicts: u64| {
        json!({"label": label, "ends": ends, "thickness": thickness, "tube": tube, "taper": false, "gap": 0.0, "outline": [], "lines": [],
               "holes": [], "plate": [], "conflicts": conflicts})
    };
    let mut report = h.app.preview.report.clone().expect("the preview's reply");
    report["mating"] = json!([
        kind("UC 203×203×46 flange", json!([1, 3]), 11.0, false, 0),
        kind("SHS 250×250×10 face", json!([2]), 10.0, true, 2),
        kind("UB 457×191×67 web", json!([4]), 8.5, false, 1),
    ]);
    h.app.preview.report = Some(report);
    h.frames(2);
    // Kinds in conflict: the line is a warning.
    let line = "Mating Faces: 3 kinds · 4 ends · 2 in conflict";
    assert!(h.widget(line).is_some(), "the Mating Faces line");
    assert!(h.widget("EP-1.1, EP-1.3 · UC 203×203×46 flange").is_some(), "Showing the first kind");
    assert!(h.widget("11 mm (from the member)").is_some(), "its wall");
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.mating_kind = 1;
    }
    h.frames(2);
    assert!(h.widget("EP-1.2 · SHS 250×250×10 face").is_some(), "Showing the tube");
    assert!(h.widget("2 walls × 10 mm (from the member)").is_some(), "both its walls");
    // A kind the reply no longer has (after a split): the first is shown.
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.mating_kind = 5;
    }
    h.frames(2);
    assert!(h.widget("EP-1.1, EP-1.3 · UC 203×203×46 flange").is_some(), "back to the first kind");
    // None of it on the End Plate side.
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.mating = false;
    }
    h.frames(2);
    assert!(h.widget(line).is_none());
    // One kind on one end, clear: no conflict count, and no plural.
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (k.mating, k.mating_kind) = (true, 0);
    }
    let mut report = h.app.preview.report.clone().expect("the preview's reply");
    report["mating"] = json!([kind("UC 203×203×46 flange", json!([1]), 11.0, false, 0)]);
    h.app.preview.report = Some(report);
    h.frames(2);
    assert!(h.widget("1 kind · 1 end").is_some(), "the Mating Faces line, clear");
    assert!(h.widget("Mating Faces: 1 kind · 1 end").is_none() && h.widget("1 kind · 1 end · 0 in conflict").is_none());
}

/// An edited type saved with a Mating Surface opens with it ticked; Face Plate ticked and unticked
/// again leaves neither, and OK takes the type's Mating Surface off (left out, a redefine would
/// keep it).
#[test]
fn end_plate_edited_mating_surface_stays_off_after_face_plate_on_and_off() {
    let mut h = editor();
    tick(&mut h, "Mating Surface");
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames_after_preview(5);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    let mating = |h: &crate::scenario::Harness| match &h.app.session.doc.features.last().unwrap().kind {
        solidcraft_engine::doc::FeatureKind::FrameEndPlate { mating, face, .. } => (mating.is_some(), face.is_some()),
        k => panic!("{k:?}"),
    };
    assert_eq!(mating(&h), (true, false), "saved with its Mating Surface");
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames_after_preview(5);
    assert!(crate::dialogs_end_plate::mating_on(&editing(&h).params), "it opens ticked");
    tick(&mut h, "Face Plate");
    tick(&mut h, "Face Plate");
    let k = editing(&h);
    assert!(!crate::dialogs_end_plate::mating_on(&k.params) && k.params.get("face_plate").is_none(), "{}", k.params);
    h.step(&json!({"widget": "OK"})).unwrap();
    h.frames_after_preview(5);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(mating(&h), (false, false), "neither after OK");
}

// ---- Mating Surface: the Edit Plate window's Mating Faces strip and the member face ----

/// Two kinds of mating face, as inspect gives them: a column flange two ends bolt to, its web
/// behind (hole 1 on it), and a beam web one end bolts to, clear.
fn mating_answer() -> Value {
    json!([
        {"label": "Column flange", "ends": [1, 2], "thickness": 11.0, "tube": false, "taper": false, "gap": 0.0,
         "outline": [[[-100.0, -500.0], [100.0, -500.0], [100.0, 500.0], [-100.0, 500.0]]],
         "lines": [{"from": [-120.0, 72.0], "to": [120.0, 72.0], "runs": [
             {"at": 0.0, "verdict": "off"}, {"at": 0.0833, "verdict": "flat"}, {"at": 0.45, "verdict": "behind"},
             {"at": 0.55, "verdict": "flat"}, {"at": 0.9167, "verdict": "off"}]}],
         "holes": [{"state": "behind", "clearance": null}], "plate": ["flat"], "conflicts": 1},
        {"label": "Beam web", "ends": [3], "thickness": 8.5, "tube": false, "taper": false, "gap": 0.0,
         "outline": [], "lines": [], "holes": [{"state": "clear", "clearance": 26.5}], "plate": ["flat"], "conflicts": 0},
    ])
}

/// An inspect reply of EP-1 on three ends with [`mating_answer`].
fn mating_inspect() -> Value {
    json!({"mark": "EP-1", "variant": "", "ends": [{"number": 1}, {"number": 2}, {"number": 3}], "mating": mating_answer()})
}

#[test]
fn end_plate_mating_strip_has_one_chip_per_kind_with_counts() {
    let inspect = mating_inspect();
    let faces = mating_faces(Some(&inspect));
    let chips: Vec<String> = faces.iter().map(chip_text).collect();
    // The ends (×n), then the conflicts, or ✓ for none.
    assert_eq!(chips, ["Column flange ×2  1", "Beam web ×1  ✓"]);
    assert_eq!(faces[0].ends, [1, 2]);
    // No Mating Surface: no strip.
    assert!(mating_faces(Some(&json!({"mark": "EP-1", "mating": []}))).is_empty());
    assert!(mating_faces(None).is_empty());
}

#[test]
fn end_plate_split_button_shows_only_on_a_face_in_conflict() {
    crate::i18n::install();
    let inspect = mating_inspect();
    // The flange is in conflict: its two ends can go to a new type.
    let (ends, label) = split_offer(&inspect, 0, "EP-2").expect("the flange's button");
    assert_eq!((ends, label.as_str()), (vec![1, 2], "Make EP-2 for these 2 ends…"));
    // The web is clear: no button.
    assert!(split_offer(&inspect, 1, "EP-2").is_none());
    // One end in conflict says so.
    let mut one = inspect.clone();
    one["mating"][1]["conflicts"] = json!(2);
    assert_eq!(split_offer(&one, 1, "EP-3").map(|o| o.1).as_deref(), Some("Make EP-3 for this end…"));
    // Every end of the type on the face in conflict: nothing would stay, so no button.
    let mut all = inspect.clone();
    all["mating"] = json!([all["mating"][0].clone()]);
    all["ends"] = json!([{"number": 1}, {"number": 2}]);
    assert!(split_offer(&all, 0, "EP-2").is_none());
    // A kind that isn't there: none.
    assert!(split_offer(&inspect, 7, "EP-2").is_none());
}

#[test]
fn end_plate_mating_holes_in_conflict_paint_red() {
    let t = Tokens::get();
    let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
    let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0));
    let mut p = params();
    p["mating"] = json!({"hole": "22 mm", "slot": "0 mm", "hole_top": "0 mm", "hole_bottom": "0 mm"});
    let reds = |state: &str| {
        let kind = json!({"label": "Column flange", "ends": [1], "thickness": 11.0, "outline": [], "lines": [],
                          "holes": [{"state": state, "clearance": null}], "plate": ["flat"], "conflicts": 0});
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let drawn = Drawn { params: &p, face: false, vals: &none(), vertical: false, marks: true, mating: Some(&kind), member: [None, None] };
            paint(&ui.ctx().layer_painter(egui::LayerId::background()), rect, &view, &drawn, &[], &[], None, None);
        });
        out.textures_delta.clear();
        // The hole's outline at the Mating Surface's Ø22, in the error red.
        let h = Hole { x: 0.0, y: 72.0, vertical: false };
        let centre = view.screen([h.x, h.y]);
        out.shapes
            .iter()
            .filter(|c| match &c.shape {
                Shape::Path(q) => {
                    q.stroke.color == egui::epaint::ColorMode::Solid(t.error) && q.points.iter().all(|pt| ((pt.distance(centre)) - 11.0).abs() < 0.5)
                }
                _ => false,
            })
            .count()
    };
    assert_eq!(reds("on_root"), 1, "a hole on the root radius is red");
    assert_eq!(reds("behind"), 1, "a hole on structure behind is red");
    assert_eq!(reds("clear"), 0, "a clear hole is not");
    assert_eq!(reds("shared"), 0, "a shared bolt is not");
}

/// The strip shows the preview's last answer: inspect is asked for the scan lines of the kind shown
/// only, stepping to another kind asks again, and while the next answer is out (none yet, or a
/// failed preview) the last one stays.
#[test]
fn end_plate_mating_window_keeps_the_last_answer_while_waiting() {
    let mut h = editor();
    open_window(&mut h);
    mating_side(&mut h);
    // Two kinds of mating face, given as the last answer, and the preview off from here: its next
    // real answer (one post, no mating face) would otherwise replace them as soon as its worker
    // is done, and send the face shown back to the first.
    let mut answer = h.app.preview.report.clone().unwrap_or_default();
    answer["mating"] = mating_answer();
    if let Some(d) = h.app.dialog.as_mut() {
        d.preview_enabled = false;
        if let Kind::EndPlate(k) = &mut d.kind {
            k.inspect = Some(answer);
        }
    }
    h.frames(3);
    assert!(h.widget("Column flange ×2  1").is_some(), "the flange's chip");
    assert!(h.widget("Beam web ×1  ✓").is_some(), "the web's chip");
    let cmds = |h: &crate::scenario::Harness| h.app.dialog.as_ref().and_then(|d| crate::dialogs::preview_commands(&h.app, d).ok());
    let kind_asked = |h: &crate::scenario::Harness| {
        let cmds = cmds(h).unwrap_or_default();
        cmds.iter().find(|(c, _)| c == "frame.end_plate.inspect").map(|(_, p)| p.get("mating_kind").cloned())
    };
    assert_eq!(kind_asked(&h), Some(Some(json!(0))), "the kind shown's lines");
    let asked = cmds(&h);
    // › shows the next kind, and asks inspect for its lines.
    let next = h.widget("Next face").expect("the next face arrow");
    h.step(&json!({"click": next})).unwrap();
    h.frames(2);
    let shown = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::EndPlate(k)) => shown_kind(k),
        k => panic!("{k:?}"),
    };
    assert_eq!(shown(&h), 1, "› shows the web");
    assert_eq!(kind_asked(&h), Some(Some(json!(1))), "the web's lines");
    assert_ne!(cmds(&h), asked, "stepping faces asks inspect again");
    let asked = cmds(&h);
    // No answer (the preview off, as while it computes or after it failed): the last one stays.
    assert!(h.app.preview.report.is_none());
    h.frames(2);
    assert!(h.widget("Beam web ×1  ✓").is_some(), "the last answer stays");
    assert_eq!(shown(&h), 1);
    // A hole moved: inspect is asked again (its commands change).
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.params["holes"] = json!([{"x": "5 mm", "y": "5 mm"}]);
    }
    assert_ne!(cmds(&h), asked, "a hole moved asks again");
    // No lines asked for on the End Plate side, nor with the window closed.
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.mating = false;
    }
    assert_eq!(kind_asked(&h), Some(None), "the End Plate side");
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (k.mating, k.canvas.window) = (true, false);
    }
    assert_eq!(kind_asked(&h), Some(None), "the window closed");
}

#[test]
fn end_plate_mating_other_faces_in_conflict_line() {
    crate::i18n::install();
    let mut inspect = mating_inspect();
    // The flange shown is the only face in conflict: nothing else to say.
    assert_eq!(others_in_conflict(Some(&inspect), 0), None);
    // The web shown: the flange is the other one.
    assert_eq!(others_in_conflict(Some(&inspect), 1).as_deref(), Some("1 other mating face in conflict"));
    // A third kind in conflict: two others.
    let mut third = inspect["mating"][0].clone();
    third["label"] = json!("Rafter web");
    inspect["mating"].as_array_mut().unwrap().push(third);
    assert_eq!(others_in_conflict(Some(&inspect), 1).as_deref(), Some("2 other mating faces in conflict"));
    assert_eq!(others_in_conflict(None, 0), None);
}

/// [`editor_on`] two posts, both tops picked (ends 1 and 2), with the window open on the
/// Mating Surface of a preview's answer where end 2's face is in conflict and shown.
fn two_ends_on_the_mating_surface() -> crate::scenario::Harness {
    let mut h = editor_on(2, [18.5, 0.0, 300.0]);
    h.app.fit_view();
    h.frames(2);
    h.step(&json!({"click": {"world": [118.5, 0.0, 300.0]}})).unwrap();
    h.frames_after_preview(30);
    assert_eq!(h.app.dialog.as_ref().map(|d| d.inputs[0].items.len()), Some(2), "both tops picked");
    open_window(&mut h);
    mating_side(&mut h);
    let mut kinds = mating_answer();
    kinds[0]["ends"] = json!([2]);
    kinds[1]["ends"] = json!([1]);
    match h.app.preview.report.as_mut() {
        Some(r) => r["mating"] = kinds,
        None => panic!("no preview reply"),
    }
    h.frames(3);
    h
}

/// Tick Mating Surface and show its side, then let the preview answer.
fn mating_side(h: &mut crate::scenario::Harness) {
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        crate::dialogs_end_plate::set_mating(&mut k.params, true);
        k.mating = true;
    }
    h.frames_after_preview(10);
    assert!(h.app.preview.report.is_some(), "the preview answers: {:?}", h.app.preview.error);
}

/// The design's Endplate Connectors: (id, mark, number of ends).
fn types(h: &crate::scenario::Harness) -> Vec<(u64, String, usize)> {
    let features = &h.app.session.doc.features;
    features
        .iter()
        .filter_map(|f| match &f.kind {
            solidcraft_engine::doc::FeatureKind::FrameEndPlate { mark, ends, .. } => Some((f.id, mark.clone(), ends.len())),
            _ => None,
        })
        .collect()
}

/// Frames, each once the preview's worker has answered, until `done`, for at most about 5 s: OK
/// computing off the window thread is not waited for by a frame, so a count of frames alone
/// can run out before it ends.
fn frames_until(h: &mut crate::scenario::Harness, done: impl Fn(&crate::scenario::Harness) -> bool) {
    for _ in 0..500 {
        if done(h) {
            return;
        }
        h.frames_after_preview(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Make EP-2 applies the type as edited (OK), then moves the face's end to EP-2 and opens EP-2's
/// editor.
#[test]
fn end_plate_make_type_applies_then_splits_then_opens_the_new_type() {
    let mut h = two_ends_on_the_mating_surface();
    let at = h.widget("Make EP-2 for this end…").expect("the Make button on the face in conflict");
    assert!(types(&h).is_empty(), "nothing applied yet");
    h.step(&json!({"click": at})).unwrap();
    for _ in 0..120 {
        h.frames_after_preview(1);
        if types(&h).len() == 2 && h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()) {
            break;
        }
    }
    let made = types(&h);
    assert_eq!(made.iter().map(|(_, m, n)| (m.as_str(), *n)).collect::<Vec<_>>(), [("EP-1", 1), ("EP-2", 1)], "{made:?} {:?}", h.app.status);
    let editing = h.app.dialog.as_ref().and_then(|d| d.editing).map(|e| e.0);
    assert_eq!(editing, made.iter().find(|t| t.1 == "EP-2").map(|t| t.0), "EP-2's editor is open");
}

/// #34244 review: Make EP-2 clicked in the frame in which Ctrl+Z reaches the dialog's own window waits for
/// that Undo, as the dialog's OK does, and still moves the end afterwards. Fails when the click runs
/// OK at once.
#[test]
fn end_plate_make_type_waits_for_the_undo_pressed_before_it() {
    let sent = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let events = std::rc::Rc::clone(&sent);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let info = egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(true), ..Default::default() };
        let raw = egui::RawInput {
            viewport_id: id,
            viewports: std::iter::once((id, info)).collect(),
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 900.0))),
            events: events.take(),
            ..Default::default()
        };
        ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
    });
    let mut h = two_ends_on_the_mating_surface();
    h.ctx.set_embed_viewports(false);
    h.os_windows.push(crate::dialog_window::viewport());
    h.app.start("ui.dialog_pop_out");
    h.frames(2);
    let boxes = |h: &crate::scenario::Harness| {
        h.app.session.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Box { .. })).count()
    };
    h.app.run("solid.box", json!({"corner": [900, 900, 0], "length": 5, "width": 5, "height": 5})).expect("a box to undo");
    assert_eq!(boxes(&h), 1);
    h.frames_after_preview(10);
    let mut kinds = mating_answer();
    kinds[0]["ends"] = json!([2]);
    kinds[1]["ends"] = json!([1]);
    h.app.preview.report.as_mut().expect("the preview answers")["mating"] = kinds;
    h.frames(3);
    let at = h.widget("Make EP-2 for this end…").expect("the Make button on the face in conflict");
    let pos = egui::pos2(at[0] as f32, at[1] as f32);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.frame_with(vec![egui::Event::PointerMoved(pos)]);
    h.frame_with(vec![button(true)]);
    let modifiers = egui::Modifiers::COMMAND;
    sent.replace(vec![egui::Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers }]);
    h.frame_with(vec![button(false)]);
    assert!(h.app.applying.is_none() && boxes(&h) == 1, "OK waits for the Undo, which has not run yet");
    frames_until(&mut h, |h| types(h).len() == 2 && h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some()));
    let made = types(&h);
    assert_eq!(made.iter().map(|(_, m, n)| (m.as_str(), *n)).collect::<Vec<_>>(), [("EP-1", 1), ("EP-2", 1)], "{made:?} {:?}", h.app.status);
    assert_eq!(boxes(&h), 0, "the box was undone first");
}

/// After an Undo the next feature's id is past the ones given out before, not the design's own counter: the
/// preview still answers, and Make EP-2 splits the type that OK made (#46702).
#[test]
fn end_plate_preview_and_make_type_work_after_an_undo() {
    let mut h = two_ends_on_the_mating_surface();
    for _ in 0..2 {
        h.app.session.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [0, 200, 0]})).unwrap();
    }
    for _ in 0..2 {
        h.app.session.execute("edit.undo", &json!({})).unwrap();
    }
    assert!(h.app.session.next_item_id().unwrap() > h.app.session.doc.next_id, "the ids given out stay given out");
    h.frames_after_preview(30);
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    let kinds = match h.app.preview.report.as_mut() {
        Some(r) => &mut r["mating"],
        None => panic!("no preview reply"),
    };
    *kinds = mating_answer();
    (kinds[0]["ends"], kinds[1]["ends"]) = (json!([2]), json!([1]));
    h.frames(3);
    let at = h.widget("Make EP-2 for this end…").expect("the Make button");
    h.step(&json!({"click": at})).unwrap();
    frames_until(&mut h, |h| types(h).len() == 2);
    let made = types(&h);
    assert_eq!(made.iter().map(|(_, m, n)| (m.as_str(), *n)).collect::<Vec<_>>(), [("EP-1", 1), ("EP-2", 1)], "{made:?} {:?}", h.app.status);
}

/// Make EP-2 on an OK that is refused applies nothing and moves no ends: the split is
/// forgotten, so the OK that later applies the type keeps both ends in it. OK is held computing
/// while the inputs stop making a type (a saved end not found, not yet left out): it is refused.
#[test]
fn end_plate_make_type_on_a_refused_ok_moves_no_ends() {
    let mut h = two_ends_on_the_mating_surface();
    let at = h.widget("Make EP-2 for this end…").expect("the Make button");
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    h.step(&json!({"click": at})).unwrap();
    assert!(h.app.applying.is_some(), "the click runs OK");
    if let Some(Kind::EndPlate(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        k.unresolved = vec![9];
    }
    finish.send(()).unwrap();
    frames_until(&mut h, |h| h.app.applying.is_none());
    h.app.apply_gate = None;
    assert!(types(&h).is_empty(), "nothing applied: {:?}", types(&h));
    match h.app.dialog.as_mut().map(|d| (&mut d.kind, d.editing, d.error.clone())) {
        Some((Kind::EndPlate(k), editing, error)) => {
            assert!(error.is_some(), "OK was refused");
            assert!(editing.is_none(), "still the new type's editor");
            assert!(k.canvas.split.is_none(), "the split is forgotten");
            k.unresolved.clear();
        }
        k => panic!("{k:?}"),
    }
    // Put right and applied with OK: one type, both ends.
    h.frames_after_preview(30);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    frames_until(&mut h, |h| !types(h).is_empty() && h.app.dialog.is_none());
    assert_eq!(types(&h).into_iter().map(|t| (t.1, t.2)).collect::<Vec<_>>(), [("EP-1".to_string(), 2)], "{:?}", h.app.status);
}

/// On the Mating Surface side the end plate is dashed over the member's face, its solid outline
/// gone, even before the preview has found any face.
#[test]
fn end_plate_mating_side_draws_the_end_plate_dashed() {
    let t = Tokens::get();
    let view = View { scale: 1.0, pan: egui::vec2(200.0, 200.0) };
    let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 400.0));
    let p = params();
    let solid = |mating: Option<&Value>| {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let drawn = Drawn { params: &p, face: false, vals: &none(), vertical: false, marks: false, mating, member: [None, None] };
            paint(&ui.ctx().layer_painter(egui::LayerId::background()), rect, &view, &drawn, &[], &[], None, None);
        });
        out.textures_delta.clear();
        out.shapes
            .iter()
            .any(|c| matches!(&c.shape, Shape::Path(q) if q.stroke.color == egui::epaint::ColorMode::Solid(t.accent) && q.stroke.width == 1.5))
    };
    assert!(solid(None), "the end plate's own side: solid");
    assert!(!solid(Some(&NO_FACES)), "the Mating Surface side: dashed");
}

/// With the Mating Surface ticked, the End Plate side draws the member's face as well: its outline
/// only, in the mating face's ink; the hatching and scan lines stay on the Mating Surface side.
#[test]
fn end_plate_side_draws_the_mating_members_outline() {
    let t = Tokens::get();
    let mut h = crate::scenario::Harness::new();
    let mut p = params();
    crate::dialogs_end_plate::set_mating(&mut p, true);
    let mut k = EndPlate { params: p, inspect: Some(mating_inspect()), ..EndPlate::default() };
    // (the member's outline, the hatching) the Edit Plate window's sketch paints.
    let mut painted = |k: &mut EndPlate| {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| sketch(&mut h.app, ui, k, egui::vec2(400.0, 400.0)));
        out.textures_delta.clear();
        let outline = out.shapes.iter().any(|c| {
            matches!(&c.shape, Shape::Path(q) if q.closed && q.stroke.width == 2.0 && q.stroke.color == egui::epaint::ColorMode::Solid(t.end_plate_mating))
        });
        let hatch = out.shapes.iter().any(|c| {
            matches!(&c.shape, Shape::LineSegment { stroke, .. }
                if stroke.width == 1.0 && [t.error, t.text_dim].iter().any(|i| stroke.color == i.gamma_multiply(0.7)))
        });
        (outline, hatch)
    };
    assert_eq!(painted(&mut k), (true, false), "the End Plate side: the outline only");
    k.mating = true;
    assert_eq!(painted(&mut k), (true, true), "the Mating Surface side: the outline and the hatching");
    // No Mating Surface: no member face.
    k.mating = false;
    crate::dialogs_end_plate::set_mating(&mut k.params, false);
    assert_eq!(painted(&mut k), (false, false), "no Mating Surface");
}

/// The member outlines the Edit Plate window's sketch of `k` paints: closed 2-wide paths in the
/// mating face's ink.
fn member_outlines(k: &mut EndPlate) -> usize {
    let t = Tokens::get();
    let mut h = crate::scenario::Harness::new();
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| sketch(&mut h.app, ui, k, egui::vec2(400.0, 400.0)));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter(|c| matches!(&c.shape, Shape::Path(q) if q.closed && q.stroke.width == 2.0 && q.stroke.color == egui::epaint::ColorMode::Solid(t.end_plate_mating)))
        .count()
}

/// A face plate with no Mating Surface: both sides draw what the plate faces (inspect's `beside`,
/// here a web 96 behind and the two flange tips beside the plate); with nothing beside, nothing.
/// With the Mating Surface ticked its face is drawn over them.
#[test]
fn end_plate_and_face_plate_sides_draw_the_faces_beside_the_plate() {
    let mut p = params();
    crate::dialogs_end_plate::set_face_plate(&mut p, true);
    let strip = |x0: f64, x1: f64| json!([[x0, -300.0], [x1, -300.0], [x1, 300.0], [x0, 300.0]]);
    let beside = json!([strip(-80.0, 80.0), strip(88.0, 100.0), strip(-100.0, -88.0)]);
    let mut k = EndPlate { params: p, inspect: Some(json!({"mark": "EP-1", "variant": "", "beside": beside, "mating": []})), ..EndPlate::default() };
    for face in [false, true] {
        k.face = face;
        assert_eq!(member_outlines(&mut k), 3, "face {face}");
    }
    k.inspect = Some(json!({"mark": "EP-1", "variant": "", "beside": [], "mating": []}));
    assert_eq!(member_outlines(&mut k), 0, "nothing beside");
    // The three beside, and the Mating Surface's face (one loop) over them.
    let mut inspect = mating_inspect();
    inspect["beside"] = beside;
    k = EndPlate { params: params(), inspect: Some(inspect), ..EndPlate::default() };
    crate::dialogs_end_plate::set_mating(&mut k.params, true);
    let mating = k.inspect.as_ref().unwrap()["mating"][0]["outline"].as_array().unwrap().len();
    assert_eq!(member_outlines(&mut k), 3 + mating, "beside, then the mating face's loops");
}
