//! A sketch on a flat face that a hole behind it just touches (#24939). The kernel keeps the line of
//! touch as an edge with the face on both its sides; it is no part of the face's outline. A block of
//! 40 by 10 by 20 mm has a blind hole of radius 3 from its top, whose wall touches the front face at
//! y = 0 when its axis is at y = 3.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_sketch::LinkGeom;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// The block, its holes at `xs` with their axes at `y`.
fn block(xs: &[i32], y: f64) -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 10, "height": 20, "body_name": "Block"}));
    for (i, x) in xs.iter().enumerate() {
        let name = format!("Hole{i}");
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 20, "base": [x, y, 8], "operation": "cut", "targets": ["Block"], "name": name}));
    }
    s
}

/// The index of the block's front face.
fn front(s: &mut Session) -> usize {
    let faces = run(s, "model.faces", json!({"body": "Block"}));
    let on_front = |f: &&Value| f["surface_type"] == "plane" && f["centroid"][1].as_f64().is_some_and(|y| y.abs() < 1e-6);
    let index = faces["faces"].as_array().unwrap().iter().find(on_front).unwrap()["index"].as_u64().unwrap();
    usize::try_from(index).unwrap()
}

/// Whether the curves of the sketch are the front face's outline, 40 by 20 mm, and nothing else.
#[track_caller]
fn is_front_outline(s: &Session, what: &str) {
    let id = s.doc.find_feature("S").unwrap().id;
    let error = &s.model.result(id).unwrap().error;
    assert!(error.is_none(), "{what}: {error:?}");
    let st = s.model.state();
    let sketch = st.sketch(id).unwrap();
    let mut length = 0.0;
    for i in 0..sketch.sketch.curves.len() {
        let Some(LinkGeom::Line(a, b)) = sketch.sketch.curve_link_geom(i) else { panic!("{what}: curve {i} is no line") };
        let (p, q) = (sketch.plane.to_world(a), sketch.plane.to_world(b));
        let along = |v: f64, w: f64, ends: [f64; 2]| ends.iter().any(|e| (v - e).abs() < 1e-6 && (w - e).abs() < 1e-6);
        assert!(p.y.abs() < 1e-6 && q.y.abs() < 1e-6, "{what}: {p:?} to {q:?} is off the face");
        assert!(along(p.x, q.x, [0.0, 40.0]) || along(p.z, q.z, [0.0, 20.0]), "{what}: {p:?} to {q:?} is not on the outline");
        length += p.dist(q);
    }
    assert!((length - 120.0).abs() < 1e-6, "{what}: {length} mm of outline");
}

/// One or two holes touch the face: a sketch is made on it, with the face's outline.
#[test]
fn a_sketch_is_made_on_a_face_that_a_hole_behind_it_touches() {
    for xs in [&[20][..], &[12, 28][..]] {
        let mut s = block(xs, 3.0);
        let index = front(&mut s);
        run(&mut s, "sketch.create", json!({"plane": {"body": "Block", "face": [5, 0, 5], "index": index}, "name": "S"}));
        run(&mut s, "sketch.finish", json!({}));
        is_front_outline(&s, &format!("{} holes", xs.len()));
    }
}

/// Project and Include take the outline of such a face too.
#[test]
fn a_face_that_a_hole_behind_it_touches_is_projected_and_included() {
    for command in ["sketch.project", "sketch.include_3d"] {
        let mut s = block(&[20], 3.0);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
        run(&mut s, command, json!({"refs": [{"face": [5, 0, 5], "body": "Block"}]}));
        run(&mut s, "sketch.finish", json!({}));
        is_front_outline(&s, command);
    }
}

/// A sketch on the face stays when the hole comes to touch the face, and when it leaves it again.
#[test]
fn a_sketch_on_a_face_stays_when_a_hole_comes_to_touch_it() {
    let mut s = block(&[20], 4.0);
    let index = front(&mut s);
    run(&mut s, "sketch.create", json!({"plane": {"body": "Block", "face": [5, 0, 5], "index": index}, "name": "S"}));
    run(&mut s, "sketch.finish", json!({}));
    is_front_outline(&s, "beside the hole");
    for y in [3, 4] {
        run(&mut s, "timeline.edit", json!({"feature": "Hole0", "set": {"base": [20, y, 8]}}));
        is_front_outline(&s, &format!("hole at y = {y}"));
    }
}
