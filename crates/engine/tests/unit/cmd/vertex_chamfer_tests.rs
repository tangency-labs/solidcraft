#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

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
