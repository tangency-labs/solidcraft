#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::vec_geom::Vec3Geom;
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap()
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-12)
}

/// An empty folder in the system's temp folder, removed with what is in it when the test ends.
struct TempFolder(std::path::PathBuf);

impl TempFolder {
    fn new(name: &str) -> TempFolder {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempFolder(dir)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A 40 x 30 x 10 block from the origin.
const BLOCK: f64 = 40.0 * 30.0 * 10.0;

fn block() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
    s
}

fn faces(s: &Session) -> usize {
    s.model.state().body("Block").unwrap().body.face_count()
}

#[test]
fn a_corner_cut_takes_its_tetrahedron() {
    // d = 3 at the origin: d³ / 6 = 4.5 away, one triangle more.
    let mut s = block();
    let out = run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 0]], "distance": 3, "name": "Corner"}));
    assert!(out["feature"].as_u64().is_some(), "{out}");
    assert!(rel(volume(&mut s), BLOCK - 4.5) < 1e-9, "{}", volume(&mut s));
    assert_eq!(faces(&s), 7);
}

#[test]
fn unequal_distances_go_along_x_y_and_z() {
    // 1 along X, 2 along Y, 3 along Z at the far top corner: 1 · 2 · 3 / 6 = 1 away.
    let mut s = block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[40, 30, 10]], "distance": 1, "distance2": 2, "distance3": 3}));
    assert!(rel(volume(&mut s), BLOCK - 1.0) < 1e-9, "{}", volume(&mut s));
}

#[test]
fn the_four_top_corners_at_once() {
    let mut s = block();
    let top = [[0, 0, 10], [40, 0, 10], [0, 30, 10], [40, 30, 10]];
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": top, "distance": 2, "body": "Block"}));
    assert!(rel(volume(&mut s), BLOCK - 4.0 * 8.0 / 6.0) < 1e-9, "{}", volume(&mut s));
    assert_eq!(faces(&s), 6 + 4);
}

#[test]
fn the_distance_follows_its_parameter_and_an_edit() {
    let mut s = block();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "2 mm"}));
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 0]], "distance": "d", "name": "Corner"}));
    assert!(rel(volume(&mut s), BLOCK - 8.0 / 6.0) < 1e-9);
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "3 mm"}));
    assert!(rel(volume(&mut s), BLOCK - 27.0 / 6.0) < 1e-9, "{}", volume(&mut s));
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": {"distance": 6}}));
    assert!(rel(volume(&mut s), BLOCK - 216.0 / 6.0) < 1e-9, "{}", volume(&mut s));
}

/// #28148: the feature's own command redefines it, as the Vertex Chamfer window does on OK when
/// it was opened on an existing one. It was refused as a command that makes no feature.
#[test]
fn an_existing_vertex_chamfer_is_redefined_by_its_command() {
    let mut s = block();
    let made = run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 0]], "distance": 3, "name": "Corner"}));
    let features = s.doc.features.len();
    // Another corner, 1 x 2 x 3: 1 away, and the first corner is whole again.
    let params = json!({"vertices": [[40, 30, 10]], "distance": 1, "distance2": 2, "distance3": 3, "body": "Block"});
    run(&mut s, "timeline.redefine", json!({"feature": made["feature"], "command": "solid.vertex_chamfer", "params": params}));
    assert_eq!(s.doc.features.len(), features, "the feature is changed, not added again");
    assert!(rel(volume(&mut s), BLOCK - 1.0) < 1e-9, "{}", volume(&mut s));
    assert_eq!(s.doc.features.last().map(|f| f.name.as_str()), Some("Corner"));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), BLOCK - 4.5) < 1e-9, "{}", volume(&mut s));
}

#[test]
fn undo_takes_the_cut_away_and_a_saved_design_keeps_it() {
    let mut s = block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 0], [40, 30, 10]], "distance": 2, "distance3": 4, "name": "Corners"}));
    let cut = BLOCK - 2.0 * (2.0 * 2.0 * 4.0) / 6.0;
    assert!(rel(volume(&mut s), cut) < 1e-9, "{}", volume(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(rel(volume(&mut s), BLOCK) < 1e-12);
    run(&mut s, "edit.redo", json!({}));
    assert!(rel(volume(&mut s), cut) < 1e-9);
    let dir = TempFolder::new("solidcraft-vertex-chamfer");
    let path = dir.0.join("corners.sc");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut back = crate::session();
    run(&mut back, "doc.open", json!({"path": path}));
    assert!(rel(volume(&mut back), cut) < 1e-9);
    let kinds = |s: &Session| s.doc.features.iter().map(|f| f.kind.clone()).collect::<Vec<_>>();
    assert_eq!(kinds(&back), kinds(&s));
    let saved = crate::io::read_design(&std::fs::read(&path).unwrap()).unwrap();
    assert!(saved.to_json().contains("\"vertex_chamfer\""), "the design names the feature kind");
}

#[test]
fn what_cannot_be_cut_is_refused_and_leaves_the_block() {
    let mut s = block();
    let refused = |s: &mut Session, p: Value| s.execute("solid.vertex_chamfer", &p).unwrap_err().to_string();
    for (p, why) in [
        (json!({"vertices": [[20, 15, 5]], "distance": 1}), "no vertex"),
        (json!({"vertices": [[0, 0, 0]], "distance": 11}), "longer than"),
        (json!({"vertices": [[0, 0, 0], [0, 0, 0]], "distance": 1}), "twice"),
        (json!({"vertices": [[0, 0, 0], [40, 0, 0]], "distance": 21, "distance2": 1, "distance3": 1}), "overlap on the edge"),
        // Refused by the contract or the handler, whichever reads it first.
        (json!({"vertices": [[0, 0, 0]], "distance": 0}), ""),
        (json!({"vertices": [[0, 0, 0]], "distance": -1}), ""),
        (json!({"vertices": [], "distance": 1}), ""),
        (json!({"vertices": [[0, 0]], "distance": 1}), ""),
        (json!({"distance": 1}), ""),
        (json!({"vertices": [[0, 0, 0]]}), ""),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(why), "{p}: {e}");
    }
    // Unknown keys are refused under strict contract checking.
    s.param_check = crate::schema::ParamCheck::Strict;
    let e = refused(&mut s, json!({"vertices": [[0, 0, 0]], "distance": 1, "angle": 30}));
    assert!(e.contains("angle"), "unknown key should be refused under strict mode: {e}");
    assert!(rel(volume(&mut s), BLOCK) < 1e-12);
}

#[test]
fn non_string_body_is_refused_even_with_param_check_off() {
    let mut s = block();
    s.param_check = crate::schema::ParamCheck::Off;
    for bad_body in [json!(123), json!(true), json!([]), json!({})] {
        let err = s.execute("solid.vertex_chamfer", &json!({"vertices": [[0, 0, 0]], "distance": 1, "body": bad_body})).unwrap_err().to_string();
        assert!(err.contains("`body` must be a body name"), "{bad_body}: {err}");
    }
    assert!(rel(volume(&mut s), BLOCK) < 1e-12);
}

#[test]
fn distance_equal_to_edge_length_cuts_to_far_vertex() {
    // #32077: a 60 x 40 x 25 block with d = [6, 4, 25] at [60, 40, 25] removes 6 * 4 * 25 / 6 = 100.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 25, "body_name": "A"}));
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[60, 40, 25]], "distance": 6, "distance2": 4, "distance3": 25, "body": "A"}));
    assert!(rel(volume(&mut s), 60.0 * 40.0 * 25.0 - 100.0) < 1e-9, "{}", volume(&mut s));
    assert_eq!(s.model.state().body("A").unwrap().body.face_count(), 7);
}

/// A block whose sizes are the parameters `L` (40), `W` (30) and `H` (10).
fn sized_block() -> Session {
    let mut s = crate::session();
    for (name, size) in [("L", "40 mm"), ("W", "30 mm"), ("H", "10 mm")] {
        run(&mut s, "parameters.add", json!({"name": name, "expression": size}));
    }
    run(&mut s, "solid.box", json!({"length": "L", "width": "W", "height": "H", "name": "Base", "body_name": "Block"}));
    s
}

fn set(s: &mut Session, name: &str, size: &str) {
    run(s, "parameters.change", json!({"name": name, "expression": size}));
}

/// The error and the warning of feature `name`, empty where it has neither.
fn said(s: &Session, name: &str) -> String {
    let r = s.model.result(s.doc.find_feature(name).unwrap().id).unwrap();
    [&r.error, &r.warning].into_iter().flatten().cloned().collect::<Vec<_>>().join("; ")
}

fn names(s: &Session, name: &str) -> Vec<String> {
    s.doc.find_feature(name).unwrap().edge_names.clone()
}

/// The body `name` has a vertex `d` along each edge from the cut corner `at`, and none at `at`.
fn cut_at(s: &Session, name: &str, at: [f64; 3], d: f64) -> bool {
    let st = s.model.state();
    let body = &st.body(name).unwrap().body;
    let has = |p: [f64; 3]| (0..body.vertex_count()).filter_map(|v| body.vertex_point(v)).any(|v| v.dist(p.into()) < 1e-9);
    let along = (0..3).all(|k| {
        let (mut less, mut more) = (at, at);
        less[k] -= d;
        more[k] += d;
        has(less) || has(more)
    });
    along && !has(at)
}

/// #46527: the cut stays on its corner when the part changes size. It failed with "no vertex at"
/// the point the corner was picked at, and the corner was sharp again.
#[test]
fn the_cut_follows_its_corner_when_the_part_changes_size() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10], [40, 30, 10]], "distance": 3, "name": "Corners"}));
    for (l, w, h) in [(40.0, 30.0, 12.0), (40.0, 30.0, 8.0), (55.0, 21.0, 8.0), (40.0, 30.0, 10.0)] {
        set(&mut s, "L", &format!("{l} mm"));
        set(&mut s, "W", &format!("{w} mm"));
        set(&mut s, "H", &format!("{h} mm"));
        assert_eq!(said(&s, "Corners"), "", "{l} x {w} x {h}");
        // Each corner loses 3³ / 6 = 4.5.
        assert!(rel(volume(&mut s), l * w * h - 9.0) < 1e-9, "{l} x {w} x {h}: {}", volume(&mut s));
        assert!(cut_at(&s, "Block", [0.0, 0.0, h], 3.0) && cut_at(&s, "Block", [l, w, h], 3.0), "{l} x {w} x {h}");
    }
}

/// The corner is found by its name before its point: with no body given, another body's corner
/// that comes to lie where the corner was picked is left alone.
#[test]
fn another_bodys_corner_at_the_picked_point_is_not_cut() {
    let mut s = sized_block();
    run(&mut s, "parameters.add", json!({"name": "Z", "expression": "20 mm"}));
    let other = json!({"length": 10, "width": 10, "height": 10, "corner": [-10, -10, "Z"], "operation": "new", "body_name": "Other"});
    run(&mut s, "solid.box", other);
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 3, "name": "Corner"}));
    set(&mut s, "H", "12 mm");
    set(&mut s, "Z", "10 mm");
    assert_eq!(said(&s, "Corner"), "");
    assert!(cut_at(&s, "Block", [0.0, 0.0, 12.0], 3.0));
    assert_eq!(s.model.state().body("Other").unwrap().body.face_count(), 6, "the other body is whole");
    assert!(rel(volume(&mut s), 40.0 * 30.0 * 12.0 - 4.5 + 1000.0) < 1e-9, "{}", volume(&mut s));
}

/// A saved design keeps the names, and one saved before them opens as it did: its corner is found by
/// its point until it is picked again.
#[test]
fn a_design_saved_without_corner_names_finds_its_corner_by_its_point() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 3, "name": "Corner"}));
    let saved = s.doc.to_json();
    let kept = names(&s, "Corner");
    assert!(kept.len() == 1 && kept[0].split('|').count() == 3, "the three faces at the corner: {kept:?}");
    let mut back = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert_eq!(names(&back, "Corner"), kept);
    set(&mut back, "H", "12 mm");
    assert!(cut_at(&back, "Block", [0.0, 0.0, 12.0], 3.0));

    let mut old: Value = serde_json::from_str(&saved).unwrap();
    let removed = old["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.as_object_mut()?.remove("edge_names")).count();
    assert_eq!(removed, 1);
    let mut old = crate::session_new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!((names(&old, "Corner"), said(&old, "Corner")), (vec![], String::new()));
    assert!(rel(volume(&mut old), BLOCK - 4.5) < 1e-9);
    set(&mut old, "H", "12 mm");
    assert!(said(&old, "Corner").contains("no vertex at [0, 0, 10]"), "{}", said(&old, "Corner"));
    run(&mut old, "timeline.edit", json!({"feature": "Corner", "set": {"vertices": [[0, 0, 12]]}}));
    assert_eq!(names(&old, "Corner"), kept);
    set(&mut old, "H", "9 mm");
    assert_eq!(said(&old, "Corner"), "");
    assert!(cut_at(&old, "Block", [0.0, 0.0, 9.0], 3.0));
}

/// An edit keeps the corner it does not change, also where its saved point is sent again after the
/// corner has moved, and follows a corner picked anew.
#[test]
fn an_edit_keeps_its_corner_and_follows_a_new_one() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 3, "name": "Corner"}));
    let first = names(&s, "Corner");
    set(&mut s, "H", "12 mm");
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": {"distance": 2}}));
    assert!(names(&s, "Corner") == first && cut_at(&s, "Block", [0.0, 0.0, 12.0], 2.0));
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": {"vertices": [[0, 0, 10], [40, 0, 12]]}}));
    assert_eq!(names(&s, "Corner").first(), first.first());
    set(&mut s, "H", "14 mm");
    assert_eq!(said(&s, "Corner"), "");
    assert!(cut_at(&s, "Block", [0.0, 0.0, 14.0], 2.0) && cut_at(&s, "Block", [40.0, 0.0, 14.0], 2.0));
    // The command given to the feature, as its window does on OK, takes the corners at its points.
    let corner = s.doc.find_feature("Corner").unwrap().id;
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": corner, "command": "solid.vertex_chamfer", "params": {"vertices": [[40, 30, 14]], "distance": 3, "body": "Block"}}),
    );
    set(&mut s, "L", "50 mm");
    assert_eq!(said(&s, "Corner"), "");
    assert!(rel(volume(&mut s), 50.0 * 30.0 * 14.0 - 4.5) < 1e-9 && cut_at(&s, "Block", [50.0, 30.0, 14.0], 3.0));
}

/// Naming the body of a chamfer made without one, after its corner has moved, keeps the corner.
#[test]
fn naming_the_body_keeps_the_corner() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 3, "name": "Corner"}));
    set(&mut s, "H", "12 mm");
    run(&mut s, "timeline.edit", json!({"feature": "Corner", "set": {"body": "Block"}}));
    assert_eq!(said(&s, "Corner"), "");
    assert!(cut_at(&s, "Block", [0.0, 0.0, 12.0], 3.0));
}

/// A name takes in no point that was refused: the block is 51 mm across, so a pick may be 0.051 mm
/// off its corner, and one 0.07 mm off is at no corner.
#[test]
fn a_point_beside_a_corner_is_still_refused() {
    let mut s = block();
    for body in [Value::Null, json!("Block")] {
        let e = s.execute("solid.vertex_chamfer", &json!({"vertices": [[0.07, 0, 10]], "distance": 3, "body": body})).unwrap_err().to_string();
        assert!(e.contains("no vertex at"), "{e}");
    }
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0.04, 0, 10]], "distance": 3, "name": "Corner"}));
    assert!(rel(volume(&mut s), BLOCK - 4.5) < 1e-9, "{}", volume(&mut s));
}

/// A corner an earlier change took away is asked for again; no other corner is cut in its place.
#[test]
fn a_corner_that_is_gone_is_asked_for_again() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 1, "name": "Corner"}));
    run(&mut s, "timeline.rollback", json!({"feature": "Base"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, 0, 5]], "distance": 4, "name": "Edge"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    assert!(said(&s, "Corner").contains("no longer exists as it was picked; reselect it"), "{}", said(&s, "Corner"));
    // The chamfer along the upright edge alone: 4² / 2 x 10 = 80 away.
    assert!(rel(volume(&mut s), BLOCK - 80.0) < 1e-9, "{}", volume(&mut s));
}

/// A pasted copy follows its own corner.
#[test]
fn a_pasted_copy_follows_its_own_corner() {
    let mut s = sized_block();
    run(&mut s, "solid.vertex_chamfer", json!({"vertices": [[0, 0, 10]], "distance": 3, "body": "Block", "name": "Corner"}));
    run(&mut s, "timeline.copy", json!({"features": ["Base", "Corner"]}));
    run(&mut s, "timeline.paste", json!({"translate": [100, 0, 0]}));
    let copy = s.doc.features.last().unwrap().name.clone();
    assert!(names(&s, &copy).len() == 1 && names(&s, &copy) != names(&s, "Corner"), "{:?}", names(&s, &copy));
    set(&mut s, "H", "12 mm");
    assert_eq!((said(&s, "Corner"), said(&s, &copy)), (String::new(), String::new()));
    assert!(rel(volume(&mut s), 2.0 * (40.0 * 30.0 * 12.0 - 4.5)) < 1e-9, "{}", volume(&mut s));
}
