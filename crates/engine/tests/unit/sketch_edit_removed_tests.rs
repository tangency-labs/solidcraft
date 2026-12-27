//! Edit Sketch rolls the timeline back to the sketch. A body made before the sketch and deleted
//! after it is then part of the model again, but it must not be shown while the sketch is edited
//! (#1167): the history is rolled back, the view of it is not. A body the sketch is built on stays.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_sketch::LinkSource;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A 10 x 10 x 5 block `name`, drawn on the XY plane at `x`.
fn block(s: &mut Session, name: &str, x: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "name": format!("{name}Sketch")}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 10.0, 10]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": format!("{name}Sketch"), "distance": 5, "body_name": name}));
}

/// Whether `inspect` lists the body, and what it says of it.
fn inspected(s: &mut Session, body: &str) -> Value {
    let r = run(s, "document.inspect", json!({"measure": false, "sketches": false}));
    r["bodies"].as_array().and_then(|bodies| bodies.iter().find(|b| b["name"] == body)).cloned().unwrap_or(Value::Null)
}

/// `Kept` and `Gone` (removed after the sketch `Edited`), then Edit Sketch on `Edited`.
fn edit_with_a_later_removal(s: &mut Session) {
    block(s, "Kept", 0.0);
    block(s, "Gone", 20.0);
    run(s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(s, "sketch.edit", json!({"sketch": "Edited"}));
}

#[test]
fn a_body_deleted_later_is_not_shown_while_a_sketch_is_edited() {
    let mut s = crate::session();
    edit_with_a_later_removal(&mut s);
    // The rolled-back history still has the body: commands and measurements see it.
    assert!(s.model.state().body("Gone").is_some());
    assert!(!s.body_visible("Gone"));
    assert!(s.body_removed_later("Gone"));
    let gone = inspected(&mut s, "Gone");
    assert_eq!(gone["visible"], json!(false), "{gone}");
    assert_eq!(gone["removed_later"], json!(true), "{gone}");
    // What is not deleted is shown as before.
    assert!(s.body_visible("Kept"));
    let kept = inspected(&mut s, "Kept");
    assert_eq!(kept["visible"], json!(true), "{kept}");
    assert!(kept.get("removed_later").is_none(), "{kept}");
}

#[test]
fn the_body_is_shown_again_when_the_sketch_is_finished() {
    let mut s = crate::session();
    edit_with_a_later_removal(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    // Rolled back and not editing: the history as it was, which has the body.
    assert!(s.body_visible("Gone"));
    assert!(inspected(&mut s, "Gone").get("removed_later").is_none());
    // Rolled forward, it is gone.
    run(&mut s, "timeline.roll_to", json!({}));
    assert!(s.model.state().body("Gone").is_none());
}

#[test]
fn rolling_back_by_hand_shows_the_history() {
    let mut s = crate::session();
    block(&mut s, "Gone", 0.0);
    run(&mut s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(&mut s, "timeline.roll_to", json!({"position": 2}));
    assert!(s.body_visible("Gone"));
}

#[test]
fn a_suppressed_removal_does_not_hide_the_body() {
    let mut s = crate::session();
    edit_with_a_later_removal(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    let removal = s.doc.features.iter().find(|f| f.kind.type_name() == "RemoveFeature").map(|f| f.id).unwrap_or(0);
    run(&mut s, "timeline.suppress", json!({"feature": removal, "suppressed": true}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_visible("Gone"));
}

#[test]
fn a_body_the_sketch_projects_stays_shown() {
    let mut s = crate::session();
    block(&mut s, "Gone", 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "5 mm", "name": "Edited"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [10, 5, 5], "body": "Gone"}]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_visible("Gone"));
}

#[test]
fn a_body_the_sketch_sits_on_stays_shown() {
    let mut s = crate::session();
    block(&mut s, "Gone", 0.0);
    let top = {
        let world = s.world_state().unwrap();
        let face = world
            .body("Gone")
            .and_then(|body| body.body.faces(0.01).ok())
            .and_then(|faces| faces.into_iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Z) > 0.999)))
            .unwrap();
        json!({"face": [face.centroid.x, face.centroid.y, face.centroid.z], "body": "Gone", "index": face.index})
    };
    run(&mut s, "sketch.create", json!({"plane": top, "name": "Edited"}));
    let anchored = match s.doc.find_feature("Edited").map(|f| &f.kind) {
        Some(solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Face { anchor, .. }, .. }) => anchor.is_some(),
        other => panic!("not attached to a face: {other:?}"),
    };
    assert!(anchored, "the face attachment names its body");
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_visible("Gone"));
}

#[test]
fn every_placement_of_a_component_body_is_left_out() {
    let mut s = crate::session();
    let component = run(&mut s, "component.create", json!({"name": "Block"}))["component"].as_u64().unwrap_or(0);
    block(&mut s, "Gone", 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.remove", json!({"bodies": ["Gone"]}));
    run(&mut s, "occurrence.copy", json!({"component": component, "translate": [50, 0, 0]}));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    let world = s.world_state().unwrap();
    assert_eq!(world.bodies.len(), 2, "one body, placed twice");
    for body in &world.bodies {
        assert!(!s.body_visible(&body.name), "{} is deleted later", body.name);
    }
}

#[test]
fn a_link_reads_the_bodies_of_its_sources() {
    let at = Vec3::ZERO;
    let edge = LinkSource::Edge { body: "A".into(), at };
    let face = LinkSource::Face { body: "B".into(), at };
    assert_eq!(edge.bodies(), ["A"]);
    assert_eq!(LinkSource::Intersection { a: Box::new(edge), b: Box::new(face) }.bodies(), ["A", "B"]);
    assert!(LinkSource::Origin.bodies().is_empty());
}

/// Remove History leaves a `Remove` feature and, right after it, a base import that builds the
/// same body again: at the end of the timeline the body is there, so editing a sketch before the
/// `Remove` must not hide it (#1167 only hides a body the end of the timeline does not have).
#[test]
fn a_body_the_base_import_of_remove_history_builds_again_is_not_hidden() {
    let mut s = crate::session();
    block(&mut s, "Kept", 0.0);
    block(&mut s, "Gone", 20.0);
    // A feature both bodies share, so Remove History keeps it and adds a Remove feature.
    run(&mut s, "solid.move", json!({"bodies": ["Kept", "Gone"], "translate": [0, 0, 5]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    // A feature only Gone's history has, after the shared one: removable, so a Remove goes in.
    run(&mut s, "solid.fillet", json!({"body": "Gone", "edges": [[30, 5, 10]], "radius": 1}));
    let out = run(&mut s, "body.remove_history", json!({"body": "Gone"}));
    assert!(out["remove"].is_string(), "a Remove feature was added: {out}");
    assert!(s.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Remove { .. })));
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    // The rolled-back history still has the body, and the base import builds it again at the end.
    assert!(s.model.state().body("Gone").is_some());
    assert!(!s.body_removed_later("Gone"), "the base import builds Gone again at the end of the timeline");
    assert!(s.body_visible("Gone"));
    let gone = inspected(&mut s, "Gone");
    assert_eq!(gone["visible"], json!(true), "{gone}");
    assert!(gone.get("removed_later").is_none(), "{gone}");
    run(&mut s, "sketch.finish", json!({}));
}

/// The Remove History scenario of the test above, ending in a Combine: with `keep_tools` off the
/// tool body is consumed at the end of the timeline, so it is hidden again while the sketch is
/// edited; with `keep_tools` on it stays in the design and stays shown.
#[test]
fn a_body_consumed_after_its_rebuild_is_hidden_again_but_not_when_the_combine_keeps_tools() {
    let setup = |s: &mut Session| {
        block(s, "Kept", 0.0);
        block(s, "Gone", 5.0);
        run(s, "solid.move", json!({"bodies": ["Kept", "Gone"], "translate": [0, 0, 5]}));
        run(s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.fillet", json!({"body": "Gone", "edges": [[15, 5, 10]], "radius": 1}));
        let out = run(s, "body.remove_history", json!({"body": "Gone"}));
        assert!(out["remove"].is_string(), "a Remove feature was added: {out}");
    };
    let edit_edited = |s: &mut Session| {
        run(s, "timeline.roll_to", json!({"feature": "Edited"}));
        run(s, "sketch.edit", json!({"sketch": "Edited"}));
    };
    // Consumed by the combine at the end of the timeline: hidden again while editing the sketch.
    let mut s = crate::session();
    setup(&mut s);
    run(&mut s, "solid.combine", json!({"target": "Kept", "tools": ["Gone"], "operation": "cut"}));
    edit_edited(&mut s);
    assert!(s.body_removed_later("Gone"), "the combine consumes Gone at the end of the timeline");
    assert!(!s.body_visible("Gone"));
    run(&mut s, "sketch.finish", json!({}));
    // Kept as a tool: still in the design at the end, so it stays shown.
    let mut t = crate::session();
    setup(&mut t);
    run(&mut t, "solid.combine", json!({"target": "Kept", "tools": ["Gone"], "operation": "cut", "keep_tools": true}));
    edit_edited(&mut t);
    assert!(!t.body_removed_later("Gone"));
    assert!(t.body_visible("Gone"));
    run(&mut t, "sketch.finish", json!({}));
}

/// An import whose `skip` lists a body does not build it, so it must not clear that body's removal:
/// the body stays hidden while the sketch is edited.
#[test]
fn an_import_that_skips_a_body_does_not_clear_its_removal() {
    let mut s = crate::session();
    block(&mut s, "Kept", 0.0);
    block(&mut s, "Gone", 20.0);
    run(&mut s, "solid.move", json!({"bodies": ["Kept", "Gone"], "translate": [0, 0, 5]}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Edited"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.fillet", json!({"body": "Gone", "edges": [[30, 5, 10]], "radius": 1}));
    let out = run(&mut s, "body.remove_history", json!({"body": "Gone"}));
    assert!(out["remove"].is_string(), "{out}");
    // The base import skips its only body: it does not build Gone, so the Remove stands.
    let base = s
        .doc
        .features
        .iter()
        .find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }) && f.body_names.iter().any(|n| n == "Gone"))
        .map(|f| f.id)
        .expect("the base import");
    if let Some(f) = s.doc_mut().feature_mut(base)
        && let solidcraft_doc::FeatureKind::Import { skip, .. } = &mut f.kind
    {
        *skip = vec![0];
    }
    run(&mut s, "timeline.roll_to", json!({"feature": "Edited"}));
    run(&mut s, "sketch.edit", json!({"sketch": "Edited"}));
    assert!(s.body_removed_later("Gone"), "the import skips Gone, so nothing builds it again");
    assert!(!s.body_visible("Gone"));
    run(&mut s, "sketch.finish", json!({}));
}

/// #39211: a new sketch at a marker rolled back by hand shows every body that is there, also one a
/// later Combine uses up or a later Remove deletes, and still does after a command in it and in a
/// copy of the session that opens it again. Edit Sketch on it once it is finished hides the body, as on any
/// sketch before the removal.
#[test]
fn a_new_sketch_at_a_rolled_back_marker_shows_every_body_there() {
    let combine = ("solid.combine", json!({"target": "Kept", "tools": ["Gone"], "operation": "join", "keep_tools": false}));
    let remove = ("solid.remove", json!({"bodies": ["Gone"]}));
    for (command, params) in [combine, remove] {
        let mut s = crate::session();
        block(&mut s, "Kept", 0.0);
        block(&mut s, "Gone", 20.0);
        let there = s.doc.features.len();
        run(&mut s, command, params);
        assert!(s.model.state().body("Gone").is_none(), "{command} takes it away");
        run(&mut s, "timeline.roll_to", json!({"position": there}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "New"}));
        for step in ["just made", "drawn in"] {
            for body in ["Kept", "Gone"] {
                assert!(s.body_visible(body) && !s.body_removed_later(body), "{command}, {step}: {body}");
                let listed = inspected(&mut s, body);
                assert_eq!(listed["visible"], json!(true), "{command}, {step}: {listed}");
                assert!(listed.get("removed_later").is_none(), "{command}, {step}: {listed}");
            }
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [5, 5]}));
        }
        let mut copy = s.scratch();
        run(&mut copy, "sketch.edit", json!({"sketch": "New"}));
        assert!(copy.body_visible("Gone"), "{command}: a copy opens the new sketch again");
        run(&mut s, "sketch.finish", json!({}));
        assert!(s.body_visible("Gone"), "{command}: finished");
        run(&mut s, "sketch.edit", json!({"sketch": "New"}));
        assert!(s.body_removed_later("Gone"), "{command}: Edit Sketch");
    }
}
