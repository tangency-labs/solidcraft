//! `surface.tspline` and its edits (#446): a flat grid is its rectangle; a moved control point
//! lifts the sheet by its blending function's value; refining keeps the sheet; hostile edits are
//! refused and leave the design as it was.

use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}

/// A 4 × 4 bicubic grid over 120 × 120 mm with its corner at the origin, and its feature's name.
fn grid(s: &mut Session) -> String {
    let r = run(s, "surface.tspline", json!({"size": [120, 120], "spans": [4, 4], "centred": false}));
    r["name"].as_str().unwrap_or_default().to_string()
}

#[test]
fn a_new_grid_is_its_flat_rectangle() {
    let mut s = Session::default();
    let r = run(&mut s, "surface.tspline", json!({"size": [100, 60], "spans": [4, 3]}));
    let body = r["created_bodies"][0].as_str().unwrap().to_string();
    let faces = run(&mut s, "model.faces", json!({"body": body}));
    assert_eq!(faces["faces"].as_array().map(Vec::len), Some(1), "a grid without T-junctions is one face: {faces}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((f(&m["total"]["area_mm2"]) - 6000.0).abs() < 1e-6, "{m}");
    // Centred on the XY origin.
    let (lo, hi) = (&m["bodies"][0]["bbox"]["min"], &m["bodies"][0]["bbox"]["max"]);
    for (got, want) in [(f(&lo[0]), -50.0), (f(&lo[1]), -30.0), (f(&hi[0]), 50.0), (f(&hi[1]), 30.0), (f(&lo[2]), 0.0), (f(&hi[2]), 0.0)] {
        assert!((got - want).abs() < 1e-9, "{m}");
    }
}

/// The middle control point of a 4 × 4 bicubic grid (number 24 of 7 × 7) sits at the grid's middle,
/// (60, 60). Its blending function is the uniform cubic B-spline on knots 0…4 each way, which is 2/3
/// at its middle, so lifting the point by 9 mm lifts the sheet's middle by 9 · (2/3)² = 4 mm, its
/// highest point.
#[test]
fn moving_the_middle_point_lifts_the_sheet_by_its_blending_value() {
    let mut s = Session::default();
    let name = grid(&mut s);
    let r = run(&mut s, "surface.tspline.move_points", json!({"feature": name, "points": [[60, 60, 0]], "by": [0, 0, 9]}));
    assert_eq!(r["points"], json!(49), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    let top = f(&m["bodies"][0]["bbox"]["max"][2]);
    assert!((top - 4.0).abs() < 1e-3, "the sheet's highest point is {top}, not 4: {m}");
    // `to` puts a point where it is asked to go: the same lift.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "surface.tspline.move_points", json!({"feature": name, "points": [[60, 60, 0]], "to": [[60, 60, 9]]}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((f(&m["bodies"][0]["bbox"]["max"][2]) - 4.0).abs() < 1e-3, "{m}");
    // Undo puts the flat sheet back.
    run(&mut s, "edit.undo", json!({}));
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!(f(&m["bodies"][0]["bbox"]["max"][2]).abs() < 1e-9, "{m}");
}

/// Splitting a square of the flat 120 × 120 sheet adds 5 points (its middle and one on each side)
/// and keeps the sheet flat and one face, its area within 1 % of 14400 mm² (its outline moves a
/// little near the split). Merging its four quarters gives the sheet back exactly; merging two
/// squares that make no rectangle is refused.
#[test]
fn a_split_and_a_merge_keep_a_flat_sheet_one_face() {
    let mut s = Session::default();
    let name = grid(&mut s);
    let r = run(&mut s, "surface.tspline.split", json!({"feature": name, "squares": [[1.5, 1.5]]}));
    assert_eq!(r["points"], json!(49 + 5), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((f(&m["total"]["area_mm2"]) - 14400.0).abs() < 144.0, "{m}");
    assert_eq!(m["bodies"][0]["faces"], json!(1), "the sheet is one face: {m}");
    assert!(f(&m["bodies"][0]["bbox"]["max"][2]).abs() < 1e-9, "{m}");
    let r = run(&mut s, "surface.tspline.merge", json!({"feature": name, "squares": [[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]]}));
    assert_eq!(r["points"], json!(49), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert!((f(&m["total"]["area_mm2"]) - 14400.0).abs() < 1e-6, "{m}");
    assert!(s.execute("surface.tspline.merge", &json!({"feature": name, "squares": [[0.5, 0.5], [2.5, 2.5]]})).is_err());
}

/// The net of a 4 × 4 bicubic grid: 7 × 7 control points, of which the cage shows 5 × 5 (the ring
/// round it is the hidden frame), 5 rows and 5 columns of 4 lines each, and 16 squares of 4 corners. Square (1, 2) is named by its middle, (1.5, 2.5), where the flat sheet's point
/// is (30 · 1.5, 30 · 2.5, 0) = (45, 75, 0).
#[test]
fn the_net_lists_points_lines_and_squares_in_the_world() {
    let mut s = Session::default();
    let name = grid(&mut s);
    let n = run(&mut s, "surface.tspline.net", json!({"feature": name}));
    assert_eq!(n["points"].as_array().map(Vec::len), Some(49), "{n}");
    assert_eq!(n["frame"].as_array().map(Vec::len), Some(49 - 25), "{n}");
    assert_eq!(n["lines"].as_array().map(Vec::len), Some(40), "{n}");
    let squares = n["squares"].as_array().cloned().unwrap_or_default();
    assert_eq!(squares.len(), 16);
    let sq = squares.iter().find(|q| q["at"] == json!([1.5, 2.5])).expect("square (1, 2)");
    assert_eq!(sq["outline"].as_array().map(Vec::len), Some(4), "{sq}");
    assert!((f(&sq["point"][0]) - 45.0).abs() < 1e-9 && (f(&sq["point"][1]) - 75.0).abs() < 1e-9 && f(&sq["point"][2]).abs() < 1e-9, "{sq}");
}

/// A picked face's plane is in world coordinates. In a component's second occurrence, placed
/// 80 mm along x, a 2 × 2 sheet made on a plane through (85, 5, 10) has its middle cage point
/// there, once: not 80 mm further on, as the occurrence's placement applied a second time would
/// put it. Grid lines −1…3 each way, vertex (i, j) number 5j + i: the middle is vertex 12.
#[test]
fn a_picked_plane_places_the_sheet_once_in_a_moved_occurrence() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["component"].as_u64().unwrap_or_default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let second = run(&mut s, "occurrence.copy", json!({"component": part, "translate": [80, 0, 0]}))["occurrence"].as_u64().unwrap_or_default();
    run(&mut s, "component.activate", json!({"component": part, "occurrence": second, "path": [second]}));
    run(
        &mut s,
        "surface.tspline",
        json!({"size": [20, 20], "spans": [2, 2], "plane": {"origin": [85, 5, 10], "normal": [0, 0, 1]}, "name": "Sheet"}),
    );
    let n = run(&mut s, "surface.tspline.net", json!({"feature": "Sheet"}));
    let middle = &n["points"][12];
    for (axis, want) in [(0, 85.0), (1, 5.0), (2, 10.0)] {
        assert!((f(&middle[axis]) - want).abs() < 1e-9, "the middle cage point is at {middle}, not (85, 5, 10)");
    }
}

#[test]
fn hostile_edits_are_refused_and_change_nothing() {
    let mut s = Session::default();
    let name = grid(&mut s);
    run(&mut s, "solid.box", json!({"corner": [0, 0, 50], "length": 10, "width": 10, "height": 10}));
    let before = s.doc.clone();
    for (id, p) in [
        ("surface.tspline", json!({"size": [0, 10]})),
        ("surface.tspline", json!({"size": [10, 10], "spans": [0, 4]})),
        ("surface.tspline", json!({"size": [10, 10], "spans": [65, 4]})),
        ("surface.tspline", json!({"size": [10, 10], "degree": 2})),
        ("surface.tspline", json!({"size": [10, 10], "plane": "nowhere"})),
        ("surface.tspline.move_points", json!({"feature": "Box1", "points": [[0, 0, 0]], "by": [0, 0, 1]})),
        ("surface.tspline.move_points", json!({"feature": name, "points": [[0, 0, 0]], "by": [0, 0, 1], "to": [[0, 0, 1]]})),
        ("surface.tspline.move_points", json!({"feature": name, "points": [[0, 0, 0]]})),
        ("surface.tspline.move_points", json!({"feature": name, "points": [[0, 0, 0], [0.1, 0, 0]], "by": [0, 0, 1]})),
        ("surface.tspline.move_points", json!({"feature": name, "points": [[0, 0, 0]], "to": [[0, 0, 1], [0, 0, 2]]})),
        ("surface.tspline.move_points", json!({"feature": name, "points": [[0, 0, 0]], "by": [0, 0, 1e300]})),
        ("surface.tspline.split", json!({"feature": name, "squares": [[1, 1.5]]})),
        ("surface.tspline.split", json!({"feature": name, "squares": [[9, 1.5]]})),
        ("surface.tspline.split", json!({"feature": name, "squares": []})),
        ("surface.tspline.merge", json!({"feature": name, "squares": [[0.5, 0.5]]})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p} should be refused");
        assert_eq!(s.doc, before, "{id} {p} changed the design");
    }
}
