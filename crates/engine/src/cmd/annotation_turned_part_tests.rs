//! #43408: a dimension on an annotation plane that lies on a face of a part standing moved or turned.
#![allow(clippy::unwrap_used)]

use crate::Session;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A plate 60 x 40 x 8 mm, body `P`, in component `Plate` of `parent`: the component's id and its placement's. The design's
/// root is active.
fn plate(s: &mut Session, parent: u64) -> (u64, u64) {
    let made = run(s, "component.create", json!({"name": "Plate", "parent": parent, "grounded": false}));
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 8, "body_name": "P", "operation": "new"}));
    run(s, "component.activate", json!({"component": 0}));
    (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap())
}

fn shift(s: &mut Session, occurrence: u64, by: [i32; 3]) {
    run(s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": by}));
}

/// Turn a placement about an axis through the design's origin: 90 degrees about x takes (x, y, z) to (x, -z, y).
fn turn(s: &mut Session, occurrence: u64, axis: [i32; 3], angle: &str) {
    run(s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "axis": axis, "angle": angle, "origin": [0, 0, 0]}));
}

fn plane(s: &mut Session, component: u64, face: Value) -> u64 {
    run(s, "annotation.plane.add", json!({"component": component, "name": "Top", "on": {"face": face}}))["plane"].as_u64().unwrap()
}

/// The dimension between two corners of the plate.
fn corners(s: &mut Session, plane: u64, a: [f64; 3], b: [f64; 3]) {
    let ends = json!([{"vertex": a, "body": "P"}, {"vertex": b, "body": "P"}]);
    run(s, "sketch.dimension", json!({"sketch": plane, "entities": ends, "type": "aligned", "text_at": [10, 10]}));
}

/// What the dimensions of `plane` read.
fn texts(s: &mut Session, plane: u64) -> Vec<String> {
    let listed = run(s, "annotation.list", json!({}));
    let items = listed["items"].as_array().unwrap().iter().filter(|i| i["plane"] == plane);
    items.map(|i| i["text"].as_str().unwrap().to_string()).collect()
}

/// The ends of the first dimension of `plane` where they are drawn are `want`.
fn ends(s: &Session, plane: u64, want: [[f64; 3]; 2]) {
    let plane = s.doc.annotations.plane(plane).unwrap();
    let sketch = super::plane_now(s, plane).sketch;
    let frame = s.doc.annotation_plane_frame(&s.doc.evaluation_values(), &s.model.state(), plane).unwrap();
    for (i, [x, y, z]) in want.into_iter().enumerate() {
        let at = frame.to_world(sketch.point(i + 1).unwrap());
        assert!(at.dist(Vec3::new(x, y, z)) < 1e-6, "end {i}: {at:?}, not {:?}", [x, y, z]);
    }
}

/// Nothing is wrong with the annotations, and a reopened design reads the same.
fn sound(s: &mut Session, plane: u64) {
    assert_eq!(run(s, "annotation.check", json!({}))["findings"], json!([]));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert_eq!(reopened.doc.annotations, s.doc.annotations);
    assert_eq!(texts(&mut reopened, plane), texts(s, plane));
}

/// Lying on its side: the edge of 40 mm, the diagonal, and what a STEP file says of the edge.
#[test]
fn a_dimension_on_a_face_of_a_turned_part_measures_the_face() {
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, 0);
    turn(&mut s, placed, [1, 0, 0], "90 deg");
    let top = plane(&mut s, part, json!([30, -8, 20]));
    corners(&mut s, top, [0.0, -8.0, 0.0], [0.0, -8.0, 40.0]);
    corners(&mut s, top, [0.0, -8.0, 0.0], [60.0, -8.0, 40.0]);
    assert_eq!(texts(&mut s, top), ["40", "72.111"]);
    ends(&s, top, [[0.0, -8.0, 0.0], [0.0, -8.0, 40.0]]);
    sound(&mut s, top);

    let path = std::env::temp_dir().join(format!("solidcraft-turned-part-pmi-{}.step", std::process::id()));
    let reply = run(&mut s, "file.export_step", json!({"path": path, "bodies": ["P"], "pmi": true}));
    assert_eq!(reply["pmi"]["dimensions"], 2, "{reply}");
    let step = std::fs::read_to_string(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    let nominal = step.split(';').filter(|record| record.contains("'nominal value'"));
    let mut values: Vec<f64> =
        nominal.map(|record| record.split("LENGTH_MEASURE(").nth(1).unwrap().split(')').next().unwrap().trim().parse().unwrap()).collect();
    values.sort_by(f64::total_cmp);
    assert!(values.len() == 2 && (values[0] - 40.0).abs() < 1e-6 && (values[1] - 72.111_025_509_279_78).abs() < 1e-6, "{values:?}");
}

/// A plate 90 x 55 x 12 mm turned by 30 degrees, as the issue was confirmed with: its edge of 55 mm read 47.6314 and the
/// diagonal of the face, √(90² + 55²) = 105.4751, read 101.8271.
#[test]
fn a_dimension_on_a_face_of_a_tilted_part_measures_the_face() {
    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Plate", "parent": 0, "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 90, "width": 55, "height": 12, "body_name": "P", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    turn(&mut s, made["occurrence"].as_u64().unwrap(), [1, 0, 0], "30 deg");
    // Where the turn takes (x, y, 12), on the plate's top.
    let (cos, sin) = (0.866_025_403_784_438_6, 0.5);
    let on_top = |x: f64, y: f64| [x, y * cos - 12.0 * sin, y * sin + 12.0 * cos];
    let top = plane(&mut s, made["component"].as_u64().unwrap(), json!(on_top(45.0, 27.5)));
    corners(&mut s, top, on_top(0.0, 0.0), on_top(0.0, 55.0));
    corners(&mut s, top, on_top(0.0, 0.0), on_top(90.0, 55.0));
    assert_eq!(texts(&mut s, top), ["55", "105.4751"]);
    ends(&s, top, [on_top(0.0, 0.0), on_top(0.0, 55.0)]);
    sound(&mut s, top);
}

/// Moved, and turned about the face's own normal: the dimension is on the part.
#[test]
fn a_dimension_on_a_face_of_a_moved_part_is_drawn_on_it() {
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, 0);
    shift(&mut s, placed, [100, 0, 0]);
    let top = plane(&mut s, part, json!([130, 20, 8]));
    corners(&mut s, top, [100.0, 0.0, 8.0], [100.0, 40.0, 8.0]);
    assert_eq!(texts(&mut s, top), ["40"]);
    ends(&s, top, [[100.0, 0.0, 8.0], [100.0, 40.0, 8.0]]);
    sound(&mut s, top);

    // A quarter turn takes (x, y) to (-y, x): the edge lies along x.
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, 0);
    turn(&mut s, placed, [0, 0, 1], "90 deg");
    let top = plane(&mut s, part, json!([-20, 30, 8]));
    corners(&mut s, top, [0.0, 0.0, 8.0], [-40.0, 0.0, 8.0]);
    assert_eq!(texts(&mut s, top), ["40"]);
    ends(&s, top, [[0.0, 0.0, 8.0], [-40.0, 0.0, 8.0]]);
    sound(&mut s, top);
}

/// The plane is on the second placement of a part, which lies on its side 100 mm up; and a part in a unit that was turned.
#[test]
fn the_placement_the_face_was_picked_on_counts() {
    let mut s = Session::default();
    let (part, _) = plate(&mut s, 0);
    let second = run(&mut s, "occurrence.copy", json!({"component": part}))["occurrence"].as_u64().unwrap();
    turn(&mut s, second, [1, 0, 0], "90 deg");
    shift(&mut s, second, [0, 0, 100]);
    let top = plane(&mut s, part, json!({"point": [30, -8, 120], "path": [second]}));
    corners(&mut s, top, [0.0, 0.0, 8.0], [0.0, 40.0, 8.0]);
    assert_eq!(texts(&mut s, top), ["40"]);
    ends(&s, top, [[0.0, -8.0, 100.0], [0.0, -8.0, 140.0]]);
    sound(&mut s, top);

    let mut s = Session::default();
    let made = run(&mut s, "component.create", json!({"name": "Unit", "parent": 0, "grounded": false}));
    let (unit, unit_placed) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
    let (part, placed) = plate(&mut s, unit);
    turn(&mut s, unit_placed, [1, 0, 0], "90 deg");
    shift(&mut s, placed, [5, 0, 0]);
    let top = plane(&mut s, part, json!([35, -8, 20]));
    corners(&mut s, top, [5.0, -8.0, 0.0], [5.0, -8.0, 40.0]);
    assert_eq!(texts(&mut s, top), ["40"]);
    ends(&s, top, [[5.0, -8.0, 0.0], [5.0, -8.0, 40.0]]);
    sound(&mut s, top);
}

/// A dimension measures the part and not where it stands: turned afterwards, twice, it reads the same, and so does one
/// added then. One made on a turned part reads the same when the part is put back.
#[test]
fn a_dimension_reads_the_same_when_the_part_is_turned_afterwards() {
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, 0);
    let top = plane(&mut s, part, json!([30, 20, 8]));
    assert_eq!(s.doc.annotations.plane(top).unwrap().sketch, solidcraft_sketch::Sketch::new(), "nothing new is saved");
    corners(&mut s, top, [0.0, 0.0, 8.0], [0.0, 40.0, 8.0]);
    turn(&mut s, placed, [1, 0, 0], "90 deg");
    assert_eq!(texts(&mut s, top), ["40"]);
    corners(&mut s, top, [0.0, -8.0, 0.0], [60.0, -8.0, 40.0]);
    sound(&mut s, top);
    // A second plane, made now.
    let turned = plane(&mut s, part, json!([30, -8, 20]));
    corners(&mut s, turned, [0.0, -8.0, 0.0], [0.0, -8.0, 40.0]);
    for (axis, angle) in [([0, 1, 0], "30 deg"), ([0, 1, 0], "-30 deg"), ([1, 0, 0], "-90 deg")] {
        turn(&mut s, placed, axis, angle);
        assert_eq!((texts(&mut s, top), texts(&mut s, turned)), (vec!["40".into(), "72.111".into()], vec!["40".to_string()]), "{axis:?} {angle}");
    }
    sound(&mut s, turned);
}

/// The copy of a turned part has the plane too, and a dimension put on it measures the copy.
#[test]
fn a_dimension_on_the_plane_of_a_copied_turned_part_measures_it() {
    let mut s = Session::default();
    let (part, placed) = plate(&mut s, 0);
    turn(&mut s, placed, [1, 0, 0], "90 deg");
    plane(&mut s, part, json!([30, -8, 20]));
    let copy = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 0, 60]}));
    let copied = s.doc.annotations.planes.last().unwrap();
    assert_eq!(copied.component, copy["component"].as_u64().unwrap());
    let top = copied.id;
    let ends_on = |body: &str| json!([{"vertex": [0, -8, 60], "body": body}, {"vertex": [0, -8, 100], "body": body}]);
    let params = json!({"sketch": top, "entities": ends_on("P (2)"), "type": "aligned", "text_at": [10, 10]});
    run(&mut s, "sketch.dimension", params);
    assert_eq!(texts(&mut s, top), ["40"]);
    ends(&s, top, [[0.0, -8.0, 60.0], [0.0, -8.0, 100.0]]);
}

/// SolidCraft 0.76.0 saved `annotation-plane-on-turned-part-0.76.0.sc`: the plate with a plane and a dimension of 40 mm,
/// then turned, then a second plane with that edge, which read 0, and the diagonal, which read 60. No value changes;
/// the check names the second plane, and one made again measures.
#[test]
fn a_plane_saved_on_a_turned_part_by_0_76_0_reads_as_it_did_and_is_named() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/annotation-plane-on-turned-part-0.76.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let [before, after] = [0, 1].map(|i| s.doc.annotations.planes[i].id);
    assert_eq!((texts(&mut s, before), texts(&mut s, after)), (vec!["40".to_string()], vec!["0".into(), "60".into()]));
    let checked = run(&mut s, "annotation.check", json!({}));
    let findings: Vec<_> = checked["findings"].as_array().unwrap().iter().map(|f| (f["kind"].as_str().unwrap(), f["object"].clone())).collect();
    assert_eq!(findings, [("turned_part", json!({"kind": "plane", "id": after}))], "{checked}");

    let part = s.doc.annotations.planes[1].component;
    let again = plane(&mut s, part, json!([30, -8, 20]));
    corners(&mut s, again, [0.0, -8.0, 0.0], [0.0, -8.0, 40.0]);
    run(&mut s, "annotation.plane.delete", json!({"plane": after}));
    assert_eq!(texts(&mut s, again), ["40"]);
    sound(&mut s, again);
}
