//! A projected edge stays the edge that was picked: its link keeps the edge's persistent name,
//! so the edge is found by that name wherever a change of the body takes it, and no other edge
//! is taken for it when it is split or gone: the sketch fails, naming the projection it lost.

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Vec2, Vec3};
use solidcraft_sketch::{CurveKind, Link, LinkSource, Shape};

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

/// A plate `width` (100) x 50 x 20 with a corner at the origin: body `Body1`.
fn plate(s: &mut Session) {
    run(s, "parameters.add", json!({"name": "width", "expression": "100 mm"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 50]}));
    run(s, "sketch.dimension", json!({"entities": ["l1"], "value": "width"}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Base", "distance": "20 mm", "name": "Plate"}));
}

/// Sketch `Top` on the plate's top (z = 20) with the top edge of the plate's right-hand side,
/// from (100, 0, 20) to (100, 50, 20), projected into it: picked at `y` along it.
fn project_right_edge(s: &mut Session, y: f64) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "Top"}));
    run(s, "sketch.project", json!({"refs": [{"edge": [100, y, 20], "body": "Body1"}]}));
    run(s, "sketch.finish", json!({}));
}

fn set_width(s: &mut Session, width: f64) {
    run(s, "parameters.change", json!({"name": "width", "expression": format!("{width} mm")}));
}

/// What sketch `Top` has to report.
fn trouble(s: &Session) -> String {
    let r = s.model.result(s.doc.find_feature("Top").unwrap().id).unwrap();
    format!("{}{}", r.error.clone().unwrap_or_default(), r.warning.clone().unwrap_or_default())
}

/// The link of sketch `Top` as the model has it.
fn link(s: &Session) -> Link {
    s.model.state().sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch.links[0].clone()
}

/// The link of sketch `Top` as the design stores it.
fn stored(s: &Session) -> Link {
    s.doc.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().links[0].clone()
}

/// The ends of the line the link of sketch `Top` gives.
fn projected(s: &Session) -> (Vec2, Vec2) {
    let st = s.model.state();
    let sk = &st.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch;
    match sk.shape(sk.link_curves(&sk.links[0].id)[0]) {
        Some(Shape::Line { a, b }) => (a, b),
        other => panic!("not a line: {other:?}"),
    }
}

/// The projected line runs along y at `x`, between `y0` and `y1`.
#[track_caller]
fn assert_line(s: &Session, x: f64, (y0, y1): (f64, f64), when: &str) {
    let (a, b) = projected(s);
    let ends = (a.y.min(b.y), a.y.max(b.y));
    assert!(
        (a.x - x).abs() < 1e-6 && (b.x - x).abs() < 1e-6 && (ends.0 - y0).abs() < 1e-6 && (ends.1 - y1).abs() < 1e-6,
        "{when}: expected the line x = {x}, y = {y0}..{y1}: {a:?} {b:?}"
    );
}

/// The name of the edge of `Body1` whose middle is `mid`.
fn edge_named_at(s: &mut Session, mid: [f64; 3]) -> String {
    let edges = run(s, "model.edges", json!({"body": "Body1"}));
    let at = |e: &Value| Vec3::new(e["mid"][0].as_f64().unwrap(), e["mid"][1].as_f64().unwrap(), e["mid"][2].as_f64().unwrap());
    let edge = edges["edges"].as_array().unwrap().iter().find(|e| at(e).dist(Vec3::new(mid[0], mid[1], mid[2])) < 1e-6).unwrap();
    edge["name"].as_str().unwrap().to_string()
}

/// The picked point (100, 25, 20) is 25 from the front and back edges of the top: wider than
/// 125 they are nearer to it than the picked edge is. At 60 the picked edge is 40 from it,
/// further than a reference found by its point is looked for (a quarter of the body's diagonal,
/// 20.2). The link follows the edge by its name through all of them.
#[test]
fn a_projected_edge_stays_that_edge_when_the_body_changes_size() {
    let mut s = crate::session();
    plate(&mut s);
    project_right_edge(&mut s, 25.0);
    assert_line(&s, 100.0, (0.0, 50.0), "drawn");
    let name = edge_named_at(&mut s, [100.0, 25.0, 20.0]);
    assert_eq!(stored(&s).edge_name.as_deref(), Some(name.as_str()));
    for width in [150.0, 60.0, 400.0] {
        set_width(&mut s, width);
        assert_eq!(trouble(&s), "", "width {width}");
        assert_line(&s, width, (0.0, 50.0), &format!("width {width}"));
        assert!(!link(&s).lost, "width {width}");
    }
    // Saved and opened again.
    let opened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(stored(&opened).edge_name.as_deref(), Some(name.as_str()));
    assert_line(&opened, 400.0, (0.0, 50.0), "opened");
    // Undo and redo of the change.
    run(&mut s, "edit.undo", json!({}));
    assert_line(&s, 60.0, (0.0, 50.0), "undone");
    run(&mut s, "edit.redo", json!({}));
    assert_line(&s, 400.0, (0.0, 50.0), "redone");
    // Editing the sketch keeps the edge, and stores the link's point where the edge is now.
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(trouble(&s), "");
    assert_line(&s, 400.0, (0.0, 50.0), "edited");
    assert_eq!(stored(&s).edge_name.as_deref(), Some(name.as_str()));
    assert!(matches!(&stored(&s).source, LinkSource::Edge { body, at } if body == "Body1" && at.dist(Vec3::new(400.0, 25.0, 20.0)) < 1e-6));
}

/// The projections sketch `Top` says are lost, when it fails for them.
fn lost(s: &Session) -> Option<String> {
    let r = s.model.result(s.doc.find_feature("Top").unwrap().id).unwrap();
    r.error.as_deref().and_then(solidcraft_doc::lost_projection_parts).filter(|t| t.feature == "Top").map(|t| t.listed.to_string())
}

/// How sketch `Top` names its projected edge: by its body, its curve and the feature that made
/// the edge (the plate's side and top), never by the edge's persistent name `name`.
#[track_caller]
fn assert_lost_edge(s: &Session, name: &str) {
    let sk = s.doc.sketch(s.doc.find_feature("Top").unwrap().id).unwrap();
    let curve = &sk.curves[sk.link_curves(&sk.links[0].id)[0]].id;
    assert_eq!(lost(s), Some(format!("projected edge of Body1 (curve {curve}; made by Plate)")), "{}", trouble(s));
    assert!(!trouble(s).contains(name), "{}", trouble(s));
}

/// A slot cut through the plate from x = 80 to 120, y = 20 to 30 leaves the picked edge in two
/// pieces, y = 0..20 and y = 30..50. Neither is the edge: the sketch fails, naming its projection
/// (never the piece nearest the pick); without the slot it is the whole edge again.
#[test]
fn a_projected_edge_that_was_split_fails_its_sketch_naming_the_lost_projection() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SlotSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [80, 20], "p1": [120, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "SlotSketch", "distance": "20 mm", "operation": "cut", "name": "Slot"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
    project_right_edge(&mut s, 10.0);
    assert_line(&s, 100.0, (0.0, 50.0), "drawn");
    let name = stored(&s).edge_name.unwrap();
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": false}));
    assert_lost_edge(&s, &name);
    run(&mut s, "timeline.suppress", json!({"feature": "Slot", "suppressed": true}));
    assert_line(&s, 100.0, (0.0, 50.0), "whole again");
    assert_eq!(trouble(&s), "");
}

/// A fillet of radius 4 takes the picked edge away. Its two tangent edges are 4 from the picked
/// point, the nearest edges there are now: the sketch takes neither of them, it fails, naming its
/// projection. Without the fillet the link has its edge again.
#[test]
fn a_projected_edge_that_is_gone_fails_its_sketch_not_replaced() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[100, 25, 20]], "radius": "4 mm", "name": "Round"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    project_right_edge(&mut s, 25.0);
    assert_line(&s, 100.0, (0.0, 50.0), "drawn");
    let name = stored(&s).edge_name.unwrap();
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": false}));
    assert_lost_edge(&s, &name);
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    assert_eq!(trouble(&s), "");
    assert!(!link(&s).lost);
    assert_line(&s, 100.0, (0.0, 50.0), "found again");
}

/// A boss 20 x 20 x 10 made as its own body on the plate and joined into it afterwards: no body
/// has the link's body name any more. The join left the boss's top edge from (30, 10, 30) to
/// (30, 30, 30) as it was, and the link finds it by its name on the body that has it now.
/// A sketch that fails for an edge gone by name still opens for editing (#12085): its own circle
/// and the projected line, kept where it was and marked lost, are there to repair. It still
/// fails, as does the extrude built from it; deleting the lost projection repairs both.
#[test]
fn a_sketch_that_lost_its_projected_edge_opens_with_its_curves_and_the_link_marked_lost() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.fillet", json!({"edges": [[100, 25, 20]], "radius": "4 mm", "name": "Round"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "Top"}));
    let projected_curves = run(&mut s, "sketch.project", json!({"refs": [{"edge": [100, 25, 20], "body": "Body1"}]}))["created"]["curves"].clone();
    run(&mut s, "sketch.circle.center", json!({"center": [50, 25], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Top", "distance": "5 mm", "name": "Boss"}));
    let top = s.doc.find_feature("Top").unwrap().id;
    let boss_error = |s: &Session| s.model.result(s.doc.find_feature("Boss").unwrap().id).unwrap().error.clone();
    let curves = |s: &mut Session| run(s, "sketch.inspect", json!({"sketch": "Top"}))["curves"].as_array().map_or(0, Vec::len);
    let name = stored(&s).edge_name.unwrap();
    run(&mut s, "timeline.suppress", json!({"feature": "Round", "suppressed": false}));
    assert_lost_edge(&s, &name);
    assert!(s.model.state().sketch(top).is_none(), "a failed sketch not edited is not shown");
    assert!(boss_error(&s).is_some());

    run(&mut s, "sketch.edit", json!({"sketch": "Top", "restore_marker": false}));
    assert_lost_edge(&s, &name);
    assert!(boss_error(&s).is_some(), "the extrude does not build from the held sketch");
    assert!(link(&s).lost);
    assert_line(&s, 100.0, (0.0, 50.0), "kept where it was");
    assert_eq!(curves(&mut s), 2, "the circle and the lost projection");
    // Another edit keeps it shown, with what the edit added: the sketch and the extrude after it
    // fail again, so the design ends in the same state as before the edit.
    let has_point = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(top).unwrap().sketch;
        (0..sk.points.len()).filter_map(|i| sk.point(i)).any(|p| (p.x - 10.0).abs() < 1e-6 && (p.y - 10.0).abs() < 1e-6)
    };
    assert!(!has_point(&s));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    assert!(link(&s).lost);
    assert!(has_point(&s), "the held sketch shows the new point");
    assert_eq!(curves(&mut s), 2);
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.state().sketch(top).is_none(), "finished, it is not shown");

    // Repaired from inside: the lost projection deleted.
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.delete", json!({"entities": projected_curves}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(trouble(&s), "");
    assert_eq!(boss_error(&s), None);
    assert!(s.doc.sketch(top).unwrap().links.is_empty());
}

#[test]
fn a_projected_edge_whose_body_was_joined_into_another_is_found_there() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "BossSketch"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "BossSketch", "distance": "10 mm", "operation": "new", "name": "Boss", "body_name": "Boss"}));
    run(&mut s, "solid.combine", json!({"target": "Body1", "tools": ["Boss"], "operation": "join"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Combine1", "suppressed": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "30 mm", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [30, 20, 30], "body": "Boss"}]}));
    run(&mut s, "sketch.finish", json!({}));
    assert_line(&s, 30.0, (10.0, 30.0), "drawn");
    assert!(stored(&s).edge_name.is_some());
    run(&mut s, "timeline.suppress", json!({"feature": "Combine1", "suppressed": false}));
    assert!(s.model.state().body("Boss").is_none(), "the boss is part of the plate now");
    assert_eq!(trouble(&s), "");
    assert!(!link(&s).lost);
    assert_line(&s, 30.0, (10.0, 30.0), "joined");
    assert!(matches!(&link(&s).source, LinkSource::Edge { body, .. } if body == "Body1"));
}

/// A design saved before links kept the edge's name (format 16) has a link with a point only.
/// It opens and is found by that point, as it was, and takes the edge's name when its sketch is
/// next edited: undoing the edit takes the name away again, redoing it brings it back.
#[test]
fn an_edge_link_saved_without_a_name_is_found_as_before_and_named_by_the_next_edit() {
    let mut s = crate::session();
    plate(&mut s);
    project_right_edge(&mut s, 25.0);
    let name = edge_named_at(&mut s, [100.0, 25.0, 20.0]);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let links = saved["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.pointer_mut("/sketch/links")?.as_array_mut());
    let removed = links.flatten().filter_map(|l| l.as_object_mut()?.remove("edge_name")).count();
    assert_eq!(removed, 1, "the one projected edge");
    saved["format"] = json!("solidcraft/16");
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(s.doc.format, solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT), "upgraded on opening");
    assert_eq!(stored(&s).edge_name, None);
    assert_eq!(trouble(&s), "");
    assert_line(&s, 100.0, (0.0, 50.0), "opened");
    // Found by its point: 0.2 further out the picked edge is still the nearest one.
    set_width(&mut s, 100.2);
    assert_eq!(stored(&s).edge_name, None);
    assert_eq!(trouble(&s), "");
    assert_line(&s, 100.2, (0.0, 50.0), "width 100.2");
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    assert_eq!(stored(&s).edge_name.as_deref(), Some(name.as_str()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(stored(&s).edge_name, None);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(stored(&s).edge_name.as_deref(), Some(name.as_str()));
    run(&mut s, "sketch.finish", json!({}));
    set_width(&mut s, 150.0);
    assert_eq!(trouble(&s), "");
    assert_line(&s, 150.0, (0.0, 50.0), "width 150");
}

/// The ends of curve `curve` of sketch `Top` as the model solves it.
fn line_of(s: &Session, curve: &str) -> (Vec2, Vec2) {
    let st = s.model.state();
    let sk = &st.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch;
    match sk.shape(sk.curve_index(curve).unwrap()) {
        Some(Shape::Line { a, b }) => (a, b),
        other => panic!("not a line: {other:?}"),
    }
}

/// An edge of a mirrored body is constrained to like any other body's edge (#6348). The plate
/// mirrored about YZ gives a copy from x = -width to 0. Collinear with the copy's outer top
/// edge (x = -width) projects that edge into the sketch and holds the line on it, in one step;
/// the link keeps the copy's edge name, so the line follows the copy when the width changes,
/// and after the design is saved and opened. A vertex of the copy works the same way, and a
/// reference that misses every edge changes nothing.
#[test]
fn a_line_is_constrained_collinear_with_an_edge_of_a_mirrored_body() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "solid.mirror", json!({"bodies": ["Body1"], "plane": "YZ", "name": "Twin"}));
    let copy = s.model.state().bodies.iter().find(|b| b.name != "Body1").map(|b| b.name.clone()).expect("the mirrored copy");
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "Top"}));
    run(&mut s, "sketch.line", json!({"points": [[-90, 5], [-90, 45]]}));
    let before = s.doc.clone();
    let out = run(&mut s, "sketch.constraint.collinear", json!({"a": "l1", "b": {"edge": [-100, 25, 20], "body": copy}}));
    assert_eq!(out["created"]["curves"].as_array().map(Vec::len), Some(1), "the projected edge: {out}");
    let stored = s.doc.sketch(s.doc.find_feature("Top").unwrap().id).unwrap();
    assert_eq!(stored.links.len(), 1);
    assert!(matches!(&stored.links[0].source, LinkSource::Edge { body, .. } if *body == copy), "{:?}", stored.links[0].source);
    let name = stored.links[0].edge_name.clone().expect("the copy's edge keeps its name");
    // Undone in one step: the projection and the constraint together.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before.to_json());
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "sketch.finish", json!({}));
    let on_edge = |s: &Session, x: f64, when: &str| {
        let (a, b) = line_of(s, "l1");
        assert!((a.x - x).abs() < 1e-6 && (b.x - x).abs() < 1e-6, "{when}: expected the line on x = {x}: {a:?} {b:?}");
    };
    on_edge(&s, -100.0, "constrained");
    for width in [150.0, 60.0] {
        set_width(&mut s, width);
        assert_eq!(trouble(&s), "", "width {width}");
        assert!(!link(&s).lost, "width {width}");
        on_edge(&s, -width, &format!("width {width}"));
    }
    let opened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(link(&opened).edge_name.as_deref(), Some(name.as_str()));
    on_edge(&opened, -60.0, "opened");
    // A vertex of the copy: the line's end goes onto its corner (-60, 50, 20) and keeps its vertex name.
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.end", "b": {"vertex": [-60, 50, 20], "body": copy}}));
    let (_, end) = line_of(&s, "l1");
    assert!(end.dist(Vec2::new(-60.0, 50.0)) < 1e-6, "{end:?}");
    let v_link = s.doc.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().links[1].clone();
    assert!(v_link.vertex_name.is_some(), "mirrored copy vertex keeps its persistent name");
    run(&mut s, "sketch.finish", json!({}));
    set_width(&mut s, 10.0);
    let (_, end) = line_of(&s, "l1");
    assert!(end.dist(Vec2::new(-10.0, 50.0)) < 1e-6, "mirrored copy vertex followed to width 10: {end:?}");
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    // Nothing there: an error, and the sketch as it was.
    let before = s.doc.to_json();
    assert!(s.execute("sketch.constraint.collinear", &json!({"a": "l1", "b": {"edge": [500, 500, 20], "body": copy}})).is_err());
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_projected_vertex_stays_that_vertex_when_the_body_changes_size() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [100, 50, 20], "body": "Body1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let pt = |s: &Session| {
        let st = s.model.state();
        let sk = &st.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch;
        sk.points[sk.link_points(&sk.links[0].id)[0]].pos
    };
    assert!(pt(&s).dist(Vec2::new(100.0, 50.0)) < 1e-6);
    let name = stored(&s).vertex_name.clone().expect("projected vertex stores vertex_name");
    for width in [150.0, 60.0, 400.0, 10.0] {
        set_width(&mut s, width);
        assert_eq!(trouble(&s), "", "width {width}");
        assert!(!link(&s).lost, "width {width}");
        assert!(pt(&s).dist(Vec2::new(width, 50.0)) < 1e-6, "width {width}: {:?}", pt(&s));
    }
    let opened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(stored(&opened).vertex_name.as_deref(), Some(name.as_str()));
    assert!(pt(&opened).dist(Vec2::new(10.0, 50.0)) < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert!(pt(&s).dist(Vec2::new(400.0, 50.0)) < 1e-6);
    run(&mut s, "edit.redo", json!({}));
    assert!(pt(&s).dist(Vec2::new(10.0, 50.0)) < 1e-6);
}

#[test]
fn a_vertex_link_saved_without_a_name_is_found_as_before_and_named_by_the_next_edit() {
    let mut s = crate::session();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "20 mm", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [100, 50, 20], "body": "Body1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let name = stored(&s).vertex_name.clone().expect("projected vertex stores vertex_name");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let links = saved["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.pointer_mut("/sketch/links")?.as_array_mut());
    let removed = links.flatten().filter_map(|l| l.as_object_mut()?.remove("vertex_name")).count();
    assert_eq!(removed, 1, "the one projected vertex");
    let mut s = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    assert_eq!(stored(&s).vertex_name, None);
    assert_eq!(trouble(&s), "");
    set_width(&mut s, 100.2);
    assert_eq!(stored(&s).vertex_name, None, "parameter edit alone does not mutate the design");
    assert_eq!(trouble(&s), "");
    run(&mut s, "sketch.edit", json!({"sketch": "Top"}));
    run(&mut s, "sketch.point", json!({"point": [10, 10]}));
    assert_eq!(stored(&s).vertex_name.as_deref(), Some(name.as_str()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(stored(&s).vertex_name, None);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(stored(&s).vertex_name.as_deref(), Some(name.as_str()));
    run(&mut s, "sketch.finish", json!({}));
    set_width(&mut s, 150.0);
    assert_eq!(trouble(&s), "");
}

/// Regression test for #15324: a fully constrained dependent sketch referencing two corners of
/// an extruded body whose parameter change moves one corner past the neighbor's previous position
/// keeps both projected vertices distinct instead of collapsing to a zero-length line.
#[test]
fn dependent_sketch_on_extruded_corners_survives_parameter_jump_15324() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "Hoehe", "expression": "7 mm"}));
    // Two distinct vertices at (10, 0, 7) and (10, 1.5, 7): spaced 1.5 mm apart, with an angled
    // wall after (10, 1.5) so the corner is never fused coplanarly. When Hoehe jumps 7 -> 9 mm,
    // Δz = 2.0 > 1.5, so distance-only lookup would snap the first corner onto the second.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Footprint"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0], [10, 1.5], [8, 10], [0, 10]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Footprint", "distance": "Hoehe", "name": "Step", "operation": "new_body"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Tab"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [10, 0, 7], "body": "Body1"}, {"vertex": [10, 1.5, 7], "body": "Body1"}]}));
    let tab_id = s.doc.find_feature("Tab").unwrap().id;
    let tab_links: Vec<String> = {
        let sk = s.doc.sketch(tab_id).unwrap();
        assert_eq!(sk.links.len(), 2);
        assert!(sk.links.iter().all(|l| l.vertex_name.is_some()), "both projected vertices store names");
        sk.links.iter().map(|l| sk.link_points(&l.id)[0]).map(|i| sk.points[i].id.clone()).collect()
    };
    run(&mut s, "sketch.line", json!({"points": [[0, 7], [0, 12], [1.5, 12], [1.5, 7]], "closed": true}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l1.start", "b": tab_links[0]}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l3.end", "b": tab_links[1]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Tab", "distance": "5 mm", "name": "Lug", "operation": "new_body"}));

    for h in [9.0, 20.0, 3.0, 7.0] {
        run(&mut s, "parameters.change", json!({"name": "Hoehe", "expression": format!("{h} mm")}));
        let res = s.model.result(tab_id).unwrap();
        assert_eq!(res.error, None, "Hoehe={h} failed: {:?}", res.error);
        let st = s.model.state();
        let sk = &st.sketch(tab_id).unwrap().sketch;
        let a = sk.points[sk.link_points(&sk.links[0].id)[0]].pos;
        let b = sk.points[sk.link_points(&sk.links[1].id)[0]].pos;
        assert!(a.dist(Vec2::new(0.0, h)) < 1e-6, "Hoehe={h}: vertex 0 moved to {a:?}");
        assert!(b.dist(Vec2::new(1.5, h)) < 1e-6, "Hoehe={h}: vertex 1 moved to {b:?}");
    }
}

/// #17172: a cylinder's end circle is one closed edge, and projecting it into a parallel sketch
/// gives one circle (its centre and radius), not two arcs.
#[test]
fn a_cylinders_end_circle_projects_as_one_circle() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Disc"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 12}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Disc", "distance": "25 mm", "name": "Tank"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": "25 mm", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [42, 20, 25], "body": "Body1"}]}));
    let st = s.model.state();
    let sk = &st.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch;
    let circles: Vec<_> = sk.curves.iter().map(|c| &c.kind).collect();
    assert_eq!(circles.len(), 1, "{circles:?}");
    let Some(CurveKind::Circle { c, r }) = circles.first() else { panic!("not a circle: {circles:?}") };
    assert!((r - 12.0).abs() < 1e-6, "radius {r}");
    let centre = sk.point(*c).expect("the circle has a centre");
    assert!((centre.x - 30.0).abs() < 1e-6 && (centre.y - 20.0).abs() < 1e-6, "centre {centre:?}");
}

/// The closed-path sweep "Tube" with the sketch "Top" projecting its outer top corner.
fn tube_with_projected_corner() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "Hoehe", "expression": "6 mm"}));
    // The corners are rounded unevenly: walls that mirror each other would tie when their pieces
    // are numbered by place, and which of them is first then follows the tessellation.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Path"}));
    run(&mut s, "sketch.line", json!({"points": [[-20, -20], [22, -20]], "infer": false, "ids": ["l1"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [22, -12], "start": [22, -20], "end": [30, -12], "id": "a1"}));
    run(&mut s, "sketch.line", json!({"points": [[30, -12], [30, 14]], "infer": false, "ids": ["l2"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [24, 14], "start": [30, 14], "end": [24, 20], "id": "a2"}));
    run(&mut s, "sketch.line", json!({"points": [[24, 20], [-22, 20]], "infer": false, "ids": ["l3"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-22, 12], "start": [-22, 20], "end": [-30, 12], "id": "a3"}));
    run(&mut s, "sketch.line", json!({"points": [[-30, 12], [-30, -10]], "infer": false, "ids": ["l4"]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [-20, -10], "start": [-30, -10], "end": [-20, -20], "id": "a4"}));
    run(&mut s, "sketch.finish", json!({}));
    // A 2 wide, Hoehe tall section square to l1 at its middle: world y -21..-19, z 0..Hoehe.
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, -20, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "Prof"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-1, 0], "p1": [1, "Hoehe"]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!(["l1", "a1", "l2", "a2", "l3", "a3", "l4", "a4"]);
    run(&mut s, "solid.sweep", json!({"sketch": "Prof", "path_sketch": "Path", "path": path, "operation": "new", "body_name": "Tube"}));
    let faces = run(&mut s, "model.faces", json!({"body": "Tube"}));
    for f in faces["faces"].as_array().unwrap() {
        let name = f["name"].as_str().unwrap();
        assert!(f["exact"] == json!(true) && name.contains(":side:"), "every wall named by its profile curve exactly: {f}");
    }
    // The outer top corner where the arc a2 meets the line l3, half way round from the profile.
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [24, 21, 6], "body": "Tube"}]}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #17229: a sweep round a closed path of lines and arcs makes a wall along each segment of the
/// path, and every one of them is named, from the sweep's exact history, by the profile curve it
/// is swept from. A vertex where two of those walls meet, far round the path from the profile,
/// is projected into a sketch: when an upstream parameter makes the profile taller, the link
/// finds that vertex by its name, where it went.
#[test]
fn a_projected_vertex_of_a_sweep_round_a_closed_path_follows_a_taller_profile() {
    let mut s = tube_with_projected_corner();
    assert!(stored(&s).vertex_name.is_some(), "the projected vertex stores its name");
    for h in [9.0, 16.0, 4.0] {
        run(&mut s, "parameters.change", json!({"name": "Hoehe", "expression": format!("{h} mm")}));
        assert_eq!(trouble(&s), "", "Hoehe {h}");
        assert!(!link(&s).lost, "Hoehe {h}");
        let st = s.model.state();
        let sk = &st.sketch(s.doc.find_feature("Top").unwrap().id).unwrap().sketch;
        let at = sk.points[sk.link_points(&sk.links[0].id)[0]].pos;
        assert!(at.dist(Vec2::new(21.0, h)) < 1e-6, "Hoehe {h}: the vertex is at {at:?}");
    }
}

/// #17229: a design saved with the vertex link's guessed name dropped, and rolled back to before
/// the sweep, stores the name the link has on the whole timeline as it opens, so a taller profile
/// afterwards cannot move the link to the nearer vertex at the bottom.
#[test]
fn a_dropped_vertex_name_of_a_design_opened_rolled_back_is_stored_as_it_opens() {
    let s = tube_with_projected_corner();
    let want = stored(&s).vertex_name.clone().expect("stored name");
    let mut doc = (*s.doc).clone();
    let top = doc.find_feature("Top").unwrap().id;
    let sweep = doc.features.iter().position(|f| f.name != "Top" && matches!(f.kind, solidcraft_doc::FeatureKind::Sweep { .. })).unwrap();
    if let Ok(sk) = doc.sketch_mut(top) {
        for l in &mut sk.links {
            l.vertex_name = None;
            l.name_dropped = true;
        }
    }
    doc.marker = Some(sweep);
    let mut s = crate::session_opened_at(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap(), None, None);
    let l = s.doc.sketch(top).unwrap().links[0].clone();
    assert!(!l.name_dropped && l.vertex_name.as_deref() == Some(want.as_str()), "stored at open: {l:?}");
    run(&mut s, "timeline.roll_to", json!({"position": "end"}));
    run(&mut s, "parameters.change", json!({"name": "Hoehe", "expression": "16 mm"}));
    assert_eq!(trouble(&s), "");
    let st = s.model.state();
    let sk = &st.sketch(top).unwrap().sketch;
    let at = sk.points[sk.link_points(&sk.links[0].id)[0]].pos;
    assert!(at.dist(Vec2::new(21.0, 16.0)) < 1e-6, "the vertex is at {at:?}");
}

/// 0.52.0 split a rectangle-to-circle loft's wall where the circle has a quarter point, and a
/// projection could keep the vertex between the two pieces. The loft now makes one smooth wall, so
/// that vertex is a point inside the wall's edge: the projection keeps the point (#16806).
#[test]
fn a_projected_vertex_between_two_pieces_of_a_loft_wall_stays_on_the_whole_walls_edge() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [25, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [60, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "diameter": 20}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}], "body_name": "Body1"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Top"}));
    run(&mut s, "sketch.project", json!({"refs": [{"vertex": [0, 25, 15], "body": "Body1"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let top = s.doc.find_feature("Top").unwrap().id;
    // The same design with the projection as 0.52.0 saved it: the vertex `name` at `point`.
    let reopened = |name: &str, point: Vec3| {
        let mut doc = (*s.doc).clone();
        let link = &mut doc.sketch_mut(top).unwrap().links[0];
        link.vertex_name = Some(name.into());
        let LinkSource::Vertex { at, .. } = &mut link.source else { panic!("not a vertex: {:?}", link.source) };
        *at = point;
        crate::session_new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap())
    };
    let circle_end = "F3:end|F3:side:l1#[F3:side:l2]|F3:side:l1#[F3:side:l4]";
    let rectangle_end = "F3:side:l1#[F3:side:l2]|F3:side:l1#[F3:side:l4]|F3:start";
    // The wall of l1, the rectangle's side at z = -15, meets the circle of radius 10 at its lowest
    // point, (y, z) = (0, -10), and the rectangle at the middle of l1, (0, -15).
    for (name, point) in [(circle_end, Vec3::new(60.0, 0.0, -10.0)), (rectangle_end, Vec3::new(0.0, 0.0, -15.0))] {
        let opened = reopened(name, point);
        assert!(trouble(&opened).contains("its saved point is kept"), "{name}: {}", trouble(&opened));
        assert!(!link(&opened).lost, "{name}");
        let st = opened.model.state();
        let sk = &st.sketch(top).unwrap().sketch;
        let at = sk.points[sk.link_points(&sk.links[0].id)[0]].pos;
        assert!(at.dist(Vec2::new(point.y, point.z)) < 1e-9, "{name}: {at:?}");
    }
    // Never another point: one 0.1 mm off the circle, one on another wall's edge, and one at the
    // end of the wall's own edge, a vertex the name does not give. There the circle is split in
    // proportion to the rectangle's sides, on the ray through its corner: 10 * (5, -3) / sqrt(34).
    let corner = 10.0 / 34f64.sqrt();
    for point in [Vec3::new(60.0, 0.0, -9.9), Vec3::new(60.0, 0.0, 10.0), Vec3::new(60.0, 5.0 * corner, -3.0 * corner)] {
        let moved = trouble(&reopened(circle_end, point));
        assert!(moved.contains("is lost; delete the projection or project it again"), "{point:?}: {moved}");
    }
}
