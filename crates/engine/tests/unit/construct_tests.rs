//! Construction axes, points and planes (SOLID ▸ CONSTRUCT), one test per type, against a
//! 40 × 30 × 20 box at the origin, a cylinder, a sphere and a torus.

use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;
use crate::view::{construction_axes, construction_planes, construction_points};

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn part() -> Session {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [60, 0, 0], "radius": 5, "height": 10, "body_name": "Cyl"}));
    run(&mut s, "solid.sphere", json!({"center": [0, 0, 60], "radius": 5, "body_name": "Ball"}));
    run(&mut s, "solid.torus", json!({"center": [0, 60, 0], "major": 10, "minor": 2, "body_name": "Ring"}));
    s
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-3
}

fn parallel(a: Vec3, b: Vec3) -> bool {
    a.normalized().zip(b.normalized()).is_some_and(|(a, b)| a.cross(b).len() < 1e-6)
}

fn axis(s: &Session, name: &str) -> (Vec3, Vec3) {
    construction_axes(s).into_iter().find(|a| a.1 == name).map(|a| (a.2, a.3)).unwrap_or_else(|| panic!("no axis {name}"))
}

fn point(s: &Session, name: &str) -> Vec3 {
    construction_points(s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap_or_else(|| panic!("no point {name}"))
}

fn plane(s: &Session, name: &str) -> Plane {
    construction_planes(s).into_iter().find(|p| p.1 == name).map(|p| p.2).unwrap_or_else(|| panic!("no plane {name}"))
}

#[test]
fn construction_plane_names_cannot_be_reused_by_new_features() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "body_name": "Block"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}));
    let before = s.doc.clone();
    for (command, params) in [
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Mid"})),
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": " Mid "})),
        ("sketch.create", json!({"plane": "XY", "name": "Mid"})),
        ("solid.box", json!({"length": 1, "width": 1, "height": 1, "name": "Mid"})),
        ("construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Box1"})),
    ] {
        let error = s.execute(command, &params).unwrap_err().to_string();
        assert!(error.contains("another feature is called"), "{command}: {error}");
        assert_eq!(s.doc, before, "{command}: a refused creation changes nothing");
    }
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Upper"}));
    run(&mut s, "solid.mirror", json!({"bodies": ["Block"], "plane": "Upper"}));
    let measured = run(&mut s, "inspect.measure", json!({}));
    let mirrored = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Block (2)").unwrap();
    assert_eq!(mirrored["bbox"]["min"][2], 35.0);
    assert_eq!(mirrored["bbox"]["max"][2], 40.0);
}

#[test]
fn redefining_a_construction_plane_keeps_its_existing_name() {
    let mut s = crate::session();
    let id = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Mid"}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "Mid", "name": "Profile"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": id, "command": "construct.plane.offset", "params": {"base": "XY", "offset": 20, "name": "Mid"}}),
    );
    assert_eq!(s.doc.feature(id).unwrap().name, "Mid");
    assert_eq!(s.doc.features.len(), 2);
    assert!(near(plane(&s, "Mid").origin, Vec3::new(0.0, 0.0, 20.0)));
    run(&mut s, "edit.undo", json!({}));
    assert!(near(plane(&s, "Mid").origin, Vec3::new(0.0, 0.0, 10.0)));
    run(&mut s, "edit.redo", json!({}));
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    reopened.refresh();
    assert_eq!(reopened.doc.feature(id).unwrap().name, "Mid");
    assert!(near(plane(&reopened, "Mid").origin, Vec3::new(0.0, 0.0, 20.0)));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
}

#[test]
fn renamed_construction_references_survive_edits_and_reopening() {
    let mut s = crate::session();
    let spine = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": "Spine"}, "name": "Fence"}));
    let pin = run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Pin"}, "b": {"point": [30, 30, 30]}, "name": "Brace"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"construct_point": "Pin"}, "name": "Copy"}));
    let before = (*s.doc).clone();
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    let fence = run(&mut s, "timeline.inspect", json!({"feature": "Fence"}));
    assert_eq!(fence["definition"]["plane"]["line"]["feature"], spine);
    let brace = run(&mut s, "timeline.inspect", json!({"feature": "Brace"}));
    assert_eq!(brace["definition"]["def"]["a"]["feature"], pin);
    let renamed = (*s.doc).clone();
    for _ in 0..2 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(*s.doc, before);
    for _ in 0..2 {
        run(&mut s, "edit.redo", json!({}));
    }
    assert_eq!(*s.doc, renamed);
    // An edit may still name a construction point or axis: it is kept by its id.
    run(&mut s, "timeline.edit", json!({"feature": "Brace", "set": {"def.a": {"type": "construct_point", "name": "Peg"}}}));
    run(&mut s, "timeline.edit", json!({"feature": "Fence", "set": {"plane.line": {"type": "axis", "name": "mast"}}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    // So may an edit of just the name: `plane.line.name` is read as the stored reference's.
    run(&mut s, "timeline.edit", json!({"feature": "Brace", "set": {"def.a.name": "Peg"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature": "Fence", "set": {"plane.line.name": "Mast"}}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    run(&mut s, "timeline.edit", json!({"feature": "Mast", "set": {"def.b": {"type": "plane", "plane": {"type": "origin", "name": "XY"}}}}));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
        assert!(parallel(plane(session, "Fence").normal(), Vec3::Z));
        assert!(parallel(axis(session, "Brace").1, Vec3::new(1.0, 1.0, 1.0)));
        assert!(near(point(session, "Copy"), Vec3::ZERO));
    }
}

/// A construction pick given by its id, or by its name in another letter case, is kept by the
/// feature's id: a rename leaves it alone and the rebuild finds it, also after reopening (#28984,
/// #28953).
#[test]
fn construction_picks_by_id_or_letter_case_keep_the_features_id() {
    let mut s = part();
    let spine = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let pin = run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}))["feature"].as_u64().unwrap();
    let wall = run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "Wall"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": spine.to_string()}, "name": "Fence"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "pin"}, "b": {"point": [30, 30, 30]}, "name": "Brace"}));
    let ring = run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cyl"], "axis": "spine", "count": 3}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Trace"}));
    run(&mut s, "sketch.project", json!({"refs": [{"plane": wall.to_string()}]}));
    run(&mut s, "sketch.finish", json!({}));
    let kept = |s: &Session, feature: &str| serde_json::to_string(s.doc.find_feature(feature).unwrap()).unwrap();
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], spine);
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Brace"}))["definition"]["def"]["a"]["feature"], pin);
    let axis_kept = format!("\"axis_feature\":{spine}");
    let plane_kept = format!("{{\"type\":\"construction_plane\",\"feature\":{wall}}}");
    assert!(kept(&s, &ring.to_string()).contains(&axis_kept), "{}", kept(&s, &ring.to_string()));
    assert!(kept(&s, "Trace").contains(&plane_kept), "{}", kept(&s, "Trace"));
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    run(&mut s, "timeline.rename", json!({"feature": "Wall", "name": "Side"}));
    assert!(kept(&s, &ring.to_string()).contains(&axis_kept));
    assert!(kept(&s, "Trace").contains(&plane_kept));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        assert!(session.model.results.iter().all(|r| r.error.is_none()), "{:?}", session.model.results);
        assert!(parallel(axis(session, "Brace").1, Vec3::new(1.0, 1.0, 1.0)));
        assert_eq!(session.model.state().bodies.iter().filter(|b| b.name.starts_with("Cyl")).count(), 3);
    }
}

/// A construction axis is kept by its id (#28953). Two axes may share a name: the name alone is
/// refused, listing both ids, and an id picks one. Deleted, the axis is named in the error of the
/// feature built on it, also after reopening.
#[test]
fn construction_axes_sharing_a_name_are_told_apart_by_id_and_named_when_deleted() {
    let mut s = crate::session();
    let first = run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let second = run(&mut s, "construct.axis.two_planes", json!({"a": "XY", "b": "XZ", "name": "Spine"}))["feature"].as_u64().unwrap();
    let error =
        s.execute("construct.plane.perpendicular", &json!({"plane": "XZ", "line": {"axis": "Spine"}, "name": "Fence"})).unwrap_err().to_string();
    assert!(error.contains(&format!("ids {first}, {second}")), "{error}");
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": first.to_string()}, "name": "Fence"}));
    assert_eq!(run(&mut s, "timeline.inspect", json!({"feature": "Fence"}))["definition"]["plane"]["line"]["feature"], first);
    run(&mut s, "timeline.delete", json!({"feature": first}));
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    for session in [&s, &reopened] {
        let fence = session.doc.find_feature("Fence").unwrap().id;
        let error = session.model.results.iter().find(|r| r.id == fence).and_then(|r| r.error.clone()).unwrap_or_default();
        assert!(error.contains("Spine"), "the deleted axis is named: {error}");
    }
}

#[test]
fn renamed_hidden_axes_and_points_stay_hidden_through_undo_redo() {
    let mut s = crate::session();
    run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
    run(&mut s, "browser.visibility", json!({"items": ["Spine", "Pin", "XY"], "visible": false}));
    for (old, new) in [("Spine", "Mast"), ("Pin", "Peg")] {
        run(&mut s, "timeline.rename", json!({"feature": old, "name": new}));
        assert!(!s.construction_visible(new));
        assert!(!s.visibility.hidden_origin.iter().any(|n| n == old));
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.construction_visible(old));
        assert!(!s.visibility.hidden_origin.iter().any(|n| n == new));
        run(&mut s, "edit.redo", json!({}));
        assert!(!s.construction_visible(new));
    }
    assert!(!s.construction_visible("XY"));
}

/// The line through `o` along `d` contains `p`.
fn on_line(o: Vec3, d: Vec3, p: Vec3) -> bool {
    let d = d.normalized().unwrap_or(Vec3::Z);
    (p - o - d * (p - o).dot(d)).len() < 1e-3
}

fn on_plane(pl: &Plane, p: Vec3) -> bool {
    (p - pl.origin).dot(pl.normal()).abs() < 1e-3
}

#[test]
fn plane_through_axis_and_point_contains_both_and_rejects_an_on_axis_point() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.axis_point", json!({"axis": {"axis": "Z"}, "point": {"point": [10, 20, 30]}, "name": "Fence"}));
    let pl = plane(&s, "Fence");
    for p in [Vec3::ZERO, Vec3::Z * 100.0, Vec3::new(10.0, 20.0, 30.0)] {
        assert!(on_plane(&pl, p), "{p:?} is on {pl:?}");
    }
    assert!(parallel(pl.normal(), Vec3::new(-20.0, 10.0, 0.0)));
    let before = s.doc.to_json();
    let error = s.execute("construct.plane.axis_point", &json!({"axis": {"axis": "Z"}, "point": {"point": [0, 0, 50]}})).unwrap_err();
    assert!(error.to_string().contains("point is on the axis"), "{error}");
    assert_eq!(s.doc.to_json(), before, "a degenerate plane leaves the design unchanged");
}

#[test]
fn plane_through_axis_and_point_follows_renamed_sources_edits_undo_and_reopen() {
    let mut s = crate::session();
    let spine =
        run(&mut s, "construct.axis.two_points", json!({"a":{"point":[5,6,7]},"b":{"point":[5,6,17]},"name":"Spine"}))["feature"].as_u64().unwrap();
    let pin = run(&mut s, "construct.point.vertex", json!({"point":{"point":[15,6,7]},"name":"Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"axis":"Spine"},"point":{"construct_point":"Pin"},"name":"Fence"}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::Y));
    run(&mut s, "timeline.rename", json!({"feature":"Spine","name":"Mast"}));
    run(&mut s, "timeline.rename", json!({"feature":"Pin","name":"Peg"}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature":"Fence"}));
    assert_eq!(definition["definition"]["plane"]["axis"]["feature"], spine);
    assert_eq!(definition["definition"]["plane"]["point"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature":"Peg","set":{"def.point":{"type":"point","p":[5,16,7]}}}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::X), "point edit rotates the dependent plane");
    run(&mut s, "edit.undo", json!({}));
    assert!(parallel(plane(&s, "Fence").normal(), Vec3::Y));
    run(&mut s, "edit.redo", json!({}));
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{:?}", cold.model.results);
    let pl = plane(&cold, "Fence");
    assert!(parallel(pl.normal(), Vec3::X));
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 7.0)));
    run(&mut cold, "sketch.create", json!({"plane":"Fence"}));
}

#[test]
fn plane_through_axis_and_point_accepts_straight_model_and_sketch_lines() {
    let mut s = part();
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"edge":[20,0,0]},"point":{"vertex":[40,30,0]},"name":"Base"}));
    assert!(parallel(plane(&s, "Base").normal(), Vec3::Z));
    let sk = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0]]}));
    let curve = line["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"sketch":sk,"curve":curve},"point":{"point":[0,0,10]},"name":"Side"}));
    assert!(parallel(plane(&s, "Side").normal(), Vec3::Y));
}

#[test]
fn plane_through_point_square_to_line_takes_a_point_on_or_off_the_line() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Z"}, "point": {"point": [0, 0, 5]}, "name": "Cap"}));
    let pl = plane(&s, "Cap");
    assert!(parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(0.0, 0.0, 5.0)));
    assert!(!on_plane(&pl, Vec3::new(0.0, 0.0, 6.0)));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Z"}, "point": {"point": [10, 20, 30]}, "name": "Wall"}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(10.0, 20.0, 30.0)));
    assert!(!on_plane(&pl, Vec3::new(10.0, 20.0, 31.0)));
    // An edge and its end vertex, the picks of #15334, make the plane square to the edge there.
    let mut p = part();
    run(&mut p, "construct.plane.square_to_line", json!({"line": {"edge": [20, 0, 0]}, "point": {"vertex": [40, 30, 0]}, "name": "End"}));
    let pl = plane(&p, "End");
    assert!(parallel(pl.normal(), Vec3::X), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(40.0, 30.0, 0.0)));
    assert!(on_plane(&pl, Vec3::new(40.0, 0.0, 20.0)));
}

#[test]
fn plane_through_point_square_to_line_accepts_a_model_edge_a_face_axis_and_a_sketch_line() {
    let mut s = part();
    let sk = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    let line = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}));
    let curve = line["curves"][0].as_str().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"sketch": sk, "curve": curve}, "point": {"point": [0, 0, 10]}, "name": "Side"}));
    let pl = plane(&s, "Side");
    assert!(parallel(pl.normal(), Vec3::X), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(0.0, 0.0, 10.0)));
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"face": [65, 0, 5]}, "point": {"point": [0, 0, 3]}, "name": "Bore"}));
    assert!(parallel(plane(&s, "Bore").normal(), Vec3::Z), "a cylinder face gives its axis");
}

#[test]
fn plane_through_point_square_to_line_follows_renamed_sources_edits_undo_and_reopen() {
    let mut s = crate::session();
    let spine = run(&mut s, "construct.axis.two_points", json!({"a": {"point": [5, 6, 7]}, "b": {"point": [5, 6, 17]}, "name": "Spine"}))["feature"]
        .as_u64()
        .unwrap();
    let pin = run(&mut s, "construct.point.vertex", json!({"point": {"point": [15, 6, 7]}, "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Spine"}, "point": {"construct_point": "Pin"}, "name": "Ward"}));
    assert!(parallel(plane(&s, "Ward").normal(), Vec3::Z));
    run(&mut s, "timeline.rename", json!({"feature": "Spine", "name": "Mast"}));
    run(&mut s, "timeline.rename", json!({"feature": "Pin", "name": "Peg"}));
    let definition = run(&mut s, "timeline.inspect", json!({"feature": "Ward"}));
    assert_eq!(definition["definition"]["plane"]["line"]["feature"], spine);
    assert_eq!(definition["definition"]["plane"]["point"]["feature"], pin);
    run(&mut s, "timeline.edit", json!({"feature": "Peg", "set": {"def.point": {"type": "point", "p": [5, 16, 17]}}}));
    let pl = plane(&s, "Ward");
    assert!(parallel(pl.normal(), Vec3::Z), "the plane stays square to the axis when the point moves");
    // The new point leaves the plane of the old one (Z 7 → 17), so a plane that never follows the
    // edit fails the assertions on both sides.
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)));
    assert!(!on_plane(&pl, Vec3::new(15.0, 6.0, 7.0)), "the plane left the old point behind");
    run(&mut s, "edit.undo", json!({}));
    let pl = plane(&s, "Ward");
    assert!(on_plane(&pl, Vec3::new(15.0, 6.0, 7.0)), "undo puts the point back");
    assert!(!on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)), "undo puts the plane back too");
    run(&mut s, "edit.redo", json!({}));
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    assert!(cold.model.results.iter().all(|r| r.error.is_none()), "{:?}", cold.model.results);
    let pl = plane(&cold, "Ward");
    assert!(parallel(pl.normal(), Vec3::Z));
    assert!(on_plane(&pl, Vec3::new(5.0, 16.0, 17.0)));
    run(&mut cold, "sketch.create", json!({"plane": "Ward"}));
}

/// Issue #12851: construct.plane.axis_point with an edge pick whose circle centre lies on the
/// axis (e.g. rim of a cylinder or revolved torus). The centre is on the axis, so resolving the
/// edge pick to the centre would refuse with "the point is on the axis". Instead, resolve to the
/// picked point on the edge, supporting picks at any angle around the rim.
#[test]
fn plane_through_axis_and_circular_edge_centered_on_axis_succeeds() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 1, 0], "radius": 15, "height": 30, "body_name": "Cyl"}));
    // Edge at 0 degrees round the rim (x = 15, y = 30, z = 0).
    run(
        &mut s,
        "construct.plane.axis_point",
        json!({
            "axis": {"axis": "Y"},
            "point": {"edge": [15, 30, 0]},
            "name": "PlaneAt0Deg"
        }),
    );
    let pl0 = plane(&s, "PlaneAt0Deg");
    assert!(parallel(pl0.normal(), Vec3::Z), "normal is {:?}", pl0.normal());
    assert!(on_plane(&pl0, Vec3::new(15.0, 30.0, 0.0)));
    assert!(on_plane(&pl0, Vec3::new(0.0, 0.0, 0.0)));

    // Edge pick at 90 degrees round the rim (x = 0, y = 30, z = 15).
    run(
        &mut s,
        "construct.plane.axis_point",
        json!({
            "axis": {"axis": "Y"},
            "point": {"edge": [0, 30, 15]},
            "name": "PlaneAt90Deg"
        }),
    );
    let pl90 = plane(&s, "PlaneAt90Deg");
    assert!(parallel(pl90.normal(), Vec3::X), "normal is {:?}", pl90.normal());
    assert!(on_plane(&pl90, Vec3::new(0.0, 30.0, 15.0)));
}

#[test]
fn plane_through_axis_and_point_in_a_moved_component_keeps_its_world_picks() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,0]}));
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"name":"Mast"}));
    run(&mut s, "construct.plane.axis_point", json!({"axis":{"axis":"Mast"},"point":{"point":[60,0,0]},"name":"Fence"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[0,20,0]}));
    let pl = plane(&s, "Fence");
    assert!(parallel(pl.normal(), Vec3::Y));
    for p in [Vec3::new(50.0, 20.0, 0.0), Vec3::new(50.0, 20.0, 10.0), Vec3::new(60.0, 20.0, 0.0)] {
        assert!(on_plane(&pl, p), "{p:?} on {pl:?}");
    }
    run(&mut s, "component.activate", json!({"component":0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Fence","command":"construct.plane.axis_point","params":{"axis":{"axis":"Mast"},"point":{"point":[70,20,0]}}}),
    );
    let definition = run(&mut s, "timeline.inspect", json!({"feature":"Fence"}));
    assert_eq!(
        definition["definition"]["plane"]["point"],
        json!({"type":"point","p":[20.,0.,0.]}),
        "redefine uses the feature's authoring frame, not the active root"
    );
}

#[test]
fn axis_through_cylinder_cone_or_torus() {
    let mut s = part();
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [65, 0, 5]}, "name": "A"}));
    let (o, d) = axis(&s, "A");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(60.0, 0.0, 0.0)), "{o:?} {d:?}");
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [12, 60, 0]}, "name": "T"}));
    let (o, d) = axis(&s, "T");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(0.0, 60.0, 0.0)), "{o:?} {d:?}");
    // A flat face has no axis.
    assert!(s.execute("construct.axis.through_cylinder", &json!({"face": {"face": [20, 15, 20]}})).is_err());
}

#[test]
fn axis_perpendicular_to_a_face_at_a_point() {
    let mut s = part();
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [10, 10, 20]}, "point": {"point": [10, 10, 25]}, "name": "N"}));
    let (o, d) = axis(&s, "N");
    assert!(near(o, Vec3::new(10.0, 10.0, 20.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
    // On the cylinder: radial through the point.
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"face": [65, 0, 5]}, "point": {"point": [70, 0, 5]}, "name": "R"}));
    let (o, d) = axis(&s, "R");
    assert!(near(o, Vec3::new(65.0, 0.0, 5.0)) && parallel(d, Vec3::X), "{o:?} {d:?}");
    // An origin plane or a construction plane in place of a face (#23006): square to it,
    // from the point's foot on it.
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"plane": "XZ"}, "point": {"point": [10, 10, 25]}, "name": "P"}));
    let (o, d) = axis(&s, "P");
    assert!(near(o, Vec3::new(10.0, 0.0, 25.0)) && parallel(d, Vec3::Y), "{o:?} {d:?}");
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 7, "name": "Shelf"}));
    run(&mut s, "construct.axis.normal_to_face", json!({"face": {"plane": "Shelf"}, "point": {"point": [3, 4, 50]}, "name": "S"}));
    let (o, d) = axis(&s, "S");
    assert!(near(o, Vec3::new(3.0, 4.0, 7.0)) && parallel(d, Vec3::Z), "{o:?} {d:?}");
}

#[test]
fn axis_through_two_planes() {
    let mut s = part();
    run(&mut s, "construct.axis.two_planes", json!({"a": {"plane": "XZ"}, "b": {"face": [40, 15, 10]}, "name": "L"}));
    let (o, d) = axis(&s, "L");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(s.execute("construct.axis.two_planes", &json!({"a": "XY", "b": {"face": [20, 15, 20]}})).is_err(), "parallel");
}

#[test]
fn axis_through_two_points() {
    let mut s = part();
    run(&mut s, "construct.axis.two_points", json!({"a": {"vertex": [0.5, 0.5, 0.5]}, "b": {"vertex": [39, 29, 19]}, "name": "D"}));
    let (o, d) = axis(&s, "D");
    assert!(on_line(o, d, Vec3::ZERO) && parallel(d, Vec3::new(40.0, 30.0, 20.0)), "{o:?} {d:?}");
}

#[test]
fn axis_through_an_edge() {
    let mut s = part();
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 0, 0]}, "name": "E"}));
    let (o, d) = axis(&s, "E");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    // A circular edge is not straight.
    assert!(s.execute("construct.axis.edge", &json!({"edge": {"edge": [65, 0, 10]}})).is_err());
}

/// Every axis reports the command that made it and the parameter each of its saved references
/// belongs under (`picked_axis_refs`), which is what Edit Feature fills the command's form from.
#[test]
fn every_axis_kind_reports_its_command_and_reference_parameters() {
    use solidcraft_doc::construct::{AxisDef, GeoRef};
    let mut s = part();
    for (command, params) in [
        ("construct.axis.through_cylinder", json!({"face": {"face": [65, 0, 5]}})),
        ("construct.axis.normal_to_face", json!({"face": {"face": [10, 10, 20]}, "point": {"point": [10, 10, 25]}})),
        ("construct.axis.two_planes", json!({"a": {"plane": "XZ"}, "b": {"plane": "YZ"}})),
        ("construct.axis.two_points", json!({"a": {"vertex": [0.5, 0.5, 0.5]}, "b": {"point": [30, 30, 30]}})),
        ("construct.axis.edge", json!({"edge": {"edge": [20, 0, 0]}})),
    ] {
        let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::ConstructionAxis { def, .. } = &s.doc.feature(id).unwrap().kind else {
            panic!("{command}: not a construction axis");
        };
        let (found, refs) = crate::cmd::picked_axis_refs(def).unwrap();
        assert_eq!(found, command);
        let (keys, saved): (&[&str], &[&GeoRef]) = match def {
            AxisDef::ThroughFace { face } => (&["face"], &[face]),
            AxisDef::NormalToFace { face, point } => (&["face", "point"], &[face, point]),
            AxisDef::TwoPlanes { a, b } => (&["a", "b"], &[a, b]),
            AxisDef::TwoPoints { a, b } => (&["a", "b"], &[a, b]),
            AxisDef::Edge { edge } => (&["edge"], &[edge]),
            AxisDef::Principal { .. } => panic!("{command}: not made of picks"),
        };
        assert_eq!(refs.iter().map(|(key, _)| *key).collect::<Vec<_>>(), keys, "{command}");
        assert!(refs.iter().zip(saved).all(|((_, reference), saved)| reference == saved), "{command}: {refs:?}");
    }
}

#[test]
fn every_point_kind_reports_its_command_and_reference_parameters() {
    use solidcraft_doc::construct::{GeoRef, PointDef};
    let mut s = part();
    for (command, params) in [
        ("construct.point.vertex", json!({"point": {"vertex": [39, 29, 19]}})),
        ("construct.point.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 0]}})),
        ("construct.point.three_planes", json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}})),
        ("construct.point.center", json!({"of": {"edge": [65, 0, 10]}})),
        ("construct.point.edge_plane", json!({"edge": {"edge": [20, 0, 0]}, "plane": {"plane": "YZ"}})),
        ("construct.point.average", json!({"points": [{"vertex": [0.5, 0.5, 0.5]}, {"point": [30, 30, 30]}, {"vertex": [39, 29, 19]}]})),
    ] {
        let id = run(&mut s, command, params)["feature"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::ConstructionPoint { def } = &s.doc.feature(id).unwrap().kind else {
            panic!("{command}: not a construction point");
        };
        let (found, refs) = crate::cmd::picked_point_refs(def).unwrap();
        assert_eq!(found, command);
        let (keys, saved): (Vec<&str>, Vec<&GeoRef>) = match def {
            PointDef::At { point } => (vec!["point"], vec![point]),
            PointDef::TwoEdges { a, b } => (vec!["a", "b"], vec![a, b]),
            PointDef::ThreePlanes { a, b, c } => (vec!["a", "b", "c"], vec![a, b, c]),
            PointDef::Center { of } => (vec!["of"], vec![of]),
            PointDef::EdgeAndPlane { edge, plane, .. } => (vec!["edge", "plane"], vec![edge, plane]),
            PointDef::Average { points } => (vec!["points"; 3], points.iter().collect()),
            PointDef::AlongPath { .. } | PointDef::MassCenter { .. } => panic!("{command}: not made of picks"),
        };
        assert_eq!(refs.iter().map(|(key, _)| *key).collect::<Vec<_>>(), keys, "{command}");
        assert!(refs.iter().zip(&saved).all(|((_, reference), saved)| reference == saved), "{command}: {refs:?}");
    }
    // A point along a path has its own form, with its position.
    let along = run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.25}))["feature"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPoint { def } = &s.doc.feature(along).unwrap().kind else { panic!("not a point") };
    assert!(crate::cmd::picked_point_refs(def).is_none());
}

/// In a moved component, an edit of a point names the edge it is given where the component
/// shows it, not on another body's edge that would be there unmoved: the point moves to the
/// first cylinder's centre, not the second's.
#[test]
fn point_edit_in_a_moved_component_names_the_edge_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    // Seen from the component, the first cylinder is at x = 10, the second at x = 110: the
    // second's rim lies where the first's is shown.
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [210, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [50, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [53, 50, 10]}, "name": "Hub"}));
    assert!(near(point(&s, "Hub"), Vec3::new(50.0, 50.0, 10.0)), "made: {:?}", point(&s, "Hub"));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "timeline.redefine", json!({"feature": "Hub", "command": "construct.point.center", "params": {"of": {"edge": [115, 0, 10]}}}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "edited: {:?}", point(&s, "Hub"));
}

/// tangency-labs/solidcore#3641: an edge pick beside another body names the nearest body's edge
/// instead of the first body whose edge lies within 1% of its size, and honours an explicit `body`
/// when edges meet.
#[test]
fn a_round_edge_beside_another_body_keeps_its_own_centre() {
    // 1. Plate then cylinder: pick on the cylinder rim, 0.5 mm from the plate's straight edge.
    //    Both body creation orders must name the cylinder rim and place the centre at base + height.
    for cylinder_first in [false, true] {
        let mut s = crate::session();
        if cylinder_first {
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [105.5, 50, 0]}));
            run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
        } else {
            run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [105.5, 50, 0]}));
        }
        let pick = json!({"edge": [100.5, 50, 10]});
        run(&mut s, "construct.point.center", json!({"of": pick, "name": "Hub"}));
        let want = Vec3::new(105.5, 50.0, 10.0);
        assert!(near(point(&s, "Hub"), want), "cylinder_first={cylinder_first}: {:?}", point(&s, "Hub"));
        let cyl_prefix = if cylinder_first { "\"name\":\"F1:" } else { "\"name\":\"F2:" };
        let def = run(&mut s, "timeline.inspect", json!({"feature": "Hub"}))["definition"].to_string();
        assert!(def.contains(cyl_prefix), "cylinder_first={cylinder_first}: {def}");

        if !cylinder_first {
            // Undo/redo actually removes and restores `Hub` itself, and save/reopen preserves it.
            run(&mut s, "edit.undo", json!({}));
            assert!(construction_points(&s).iter().all(|p| p.1 != "Hub"), "undo must remove Hub");
            run(&mut s, "edit.redo", json!({}));
            assert!(near(point(&s, "Hub"), want), "redo: {:?}", point(&s, "Hub"));
            let saved = s.doc.to_json();
            let mut reopened = crate::session();
            reopened.doc = solidcraft_doc::Document::from_json(&saved).unwrap().into();
            reopened.refresh();
            assert!(near(point(&reopened, "Hub"), want), "reopened: {:?}", point(&reopened, "Hub"));
        }

        // Along-path on the same pick stays on the cylinder rim (radius 5 around `want`), and
        // Axis Through Edge refuses the circular edge instead of taking the plate's straight edge.
        run(&mut s, "construct.point.along_path", json!({"path": pick, "t": 0.5, "name": "OnRim"}));
        let on_rim = point(&s, "OnRim");
        assert!((on_rim.z - 10.0).abs() < 1e-3 && (on_rim.dist(want) - 5.0).abs() < 1e-3, "cylinder_first={cylinder_first}: {on_rim:?}");
        let err = s.execute("construct.axis.edge", &json!({"edge": pick, "name": "NotStraight"})).unwrap_err().to_string();
        assert!(err.contains("not straight"), "cylinder_first={cylinder_first}: {err}");
    }

    // 2. Two cylinders (r=40, then r=5): a pick on the smaller rim 0.5 mm from the larger rim
    //    must not silently name the larger cylinder's rim and return (0, 0, 10).
    for small_first in [false, true] {
        let mut s = crate::session();
        if small_first {
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [45.5, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 10, "base": [0, 0, 0]}));
        } else {
            run(&mut s, "solid.cylinder", json!({"radius": 40, "height": 10, "base": [0, 0, 0]}));
            run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [45.5, 0, 0]}));
        }
        run(&mut s, "construct.point.center", json!({"of": {"edge": [40.5, 0, 10]}, "name": "SmallHub"}));
        assert!(near(point(&s, "SmallHub"), Vec3::new(45.5, 0.0, 10.0)), "small_first={small_first}: {:?}", point(&s, "SmallHub"));
    }

    // 3. Coincident point on two tangent rims: `body` chooses which rim is named; an exact tie
    //    with no `body` keeps the first body; a `body` with no edge there falls back to the nearest.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0], "body_name": "Left"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [10, 0, 0], "body_name": "Right"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [100, 0, 0], "body_name": "Far"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10], "body": "Left"}, "name": "OnLeft"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10], "body": "Right"}, "name": "OnRight"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 10]}, "name": "Tie"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [15, 0, 10], "body": "Far"}, "name": "Fallback"}));
    assert!(near(point(&s, "OnLeft"), Vec3::new(0.0, 0.0, 10.0)), "OnLeft: {:?}", point(&s, "OnLeft"));
    assert!(near(point(&s, "OnRight"), Vec3::new(10.0, 0.0, 10.0)), "OnRight: {:?}", point(&s, "OnRight"));
    assert!(near(point(&s, "Tie"), Vec3::new(0.0, 0.0, 10.0)), "Tie: {:?}", point(&s, "Tie"));
    assert!(near(point(&s, "Fallback"), Vec3::new(10.0, 0.0, 10.0)), "Fallback: {:?}", point(&s, "Fallback"));

    // 4. Curved rim very close to a straight edge: exact curve distance (0) beats a nearby straight
    //    edge (0.145 mm) even when the cylinder's display polyline has a larger chord error.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 100, "height": 10, "base": [200.02, 50, 0]}));
    let theta = std::f64::consts::PI + 0.05;
    let at = [200.02 + 100.0 * theta.det_cos(), 50.0 + 100.0 * theta.det_sin(), 10.0];
    run(&mut s, "construct.point.center", json!({"of": {"edge": at}, "name": "LargeRim"}));
    assert!(near(point(&s, "LargeRim"), Vec3::new(200.02, 50.0, 10.0)), "LargeRim: {:?}", point(&s, "LargeRim"));

    // 5. Editing an earlier feature moves the cylinder and the named centre follows it.
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "H", "expression": "10"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 10, "corner": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": "H", "base": [105.5, 50, 0]}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [100.5, 50, 10]}, "name": "Follow"}));
    assert!(near(point(&s, "Follow"), Vec3::new(105.5, 50.0, 10.0)), "before edit: {:?}", point(&s, "Follow"));
    run(&mut s, "parameters.change", json!({"name": "H", "expression": "25"}));
    assert!(near(point(&s, "Follow"), Vec3::new(105.5, 50.0, 25.0)), "after edit: {:?}", point(&s, "Follow"));

    // 6. Three bodies: a farther earlier body (1.8 * tol) must not mask a second body (0.9 * tol)
    //    that ties the global nearest (0) within body tolerance.
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 0, 0]}));
    let tol = s.model.state().bodies[0].body.tolerance().max(1e-7);
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [-5.0 - 1.8 * tol, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [0, 5.0 + 0.9 * tol, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [5.0, 0, 0]}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [0, 0, 10]}, "name": "GlobalTie"}));
    assert!(near(point(&s, "GlobalTie"), Vec3::new(0.0, 5.0, 10.0)), "GlobalTie: {:?}", point(&s, "GlobalTie"));
}

/// In a moved component, an edit of a point along a path takes the new edge where it is shown.
#[test]
fn point_along_a_path_edit_in_a_moved_component_takes_the_edge_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [100, 0, 0]}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [120, 0, 0]}, "t": 0.5, "name": "Mark"}));
    assert!(near(point(&s, "Mark"), Vec3::new(120.0, 0.0, 0.0)), "made: {:?}", point(&s, "Mark"));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Mark", "command": "construct.point.along_path", "params": {"path": {"edge": [140, 15, 0]}, "t": 0.5}}),
    );
    assert!(near(point(&s, "Mark"), Vec3::new(140.0, 15.0, 0.0)), "edited: {:?}", point(&s, "Mark"));
}

/// A component moved by (100, 0, 0) with two cylinders 100 mm apart: seen from the component,
/// the second one stands where the first one is shown (#30211).
fn two_cylinders_in_a_moved_component() -> Session {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [210, 0, 0], "radius": 5, "height": 10}));
    s
}

/// #30211: a point, an axis and a plane made in a moved component from picks on the first
/// cylinder are on the first cylinder, not on the second one that would be there unmoved.
#[test]
fn construction_in_a_moved_component_names_its_picks_where_they_are_shown() {
    let mut s = two_cylinders_in_a_moved_component();
    run(&mut s, "construct.point.center", json!({"of": {"edge": [115, 0, 10]}, "name": "Hub"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [115, 0, 5]}, "name": "Spine"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [115, 0, 5]}, "name": "Touch"}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "{:?}", point(&s, "Hub"));
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
    let pl = plane(&s, "Touch");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(115.0, 0.0, 5.0)), "{pl:?}");
    // Each pick keeps the first cylinder's name: the feature follows that cylinder.
    for name in ["Hub", "Spine", "Touch"] {
        let definition = run(&mut s, "timeline.inspect", json!({"feature": name}))["definition"].to_string();
        assert!(definition.contains("\"name\":\"F3:"), "{name}: {definition}");
    }
}

/// #30211: an edit of an axis in a moved component names its new pick where it is shown.
#[test]
fn axis_edit_in_a_moved_component_names_its_pick_where_it_is_shown() {
    let mut s = two_cylinders_in_a_moved_component();
    run(&mut s, "solid.cylinder", json!({"base": [50, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [53, 50, 5]}, "name": "Spine"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Spine", "command": "construct.axis.through_cylinder", "params": {"face": {"face": [115, 0, 5]}}}),
    );
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
}

/// #30211: a root cylinder where a moved component's cylinder is modelled, unmoved, does not take
/// a pick on the component's cylinder, on creation or in an edit.
#[test]
fn construction_in_a_moved_component_is_not_named_after_a_root_body_under_its_unmoved_picks() {
    let mut s = crate::session();
    // Its side and top rim pass through (15, 0, z), where the component's cylinder lies unmoved,
    // but its centre is at x = 9.
    run(&mut s, "solid.cylinder", json!({"base": [9, 0, 0], "radius": 6, "height": 10}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [110, 0, 0], "radius": 5, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"base": [150, 50, 0], "radius": 3, "height": 10}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [115, 0, 10]}, "name": "Hub"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [153, 50, 5]}, "name": "Spine"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let params = json!({"face": {"face": [115, 0, 5]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Spine", "command": "construct.axis.through_cylinder", "params": params}));
    assert!(near(point(&s, "Hub"), Vec3::new(110.0, 0.0, 10.0)), "{:?}", point(&s, "Hub"));
    let (o, d) = axis(&s, "Spine");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(110.0, 0.0, 0.0)), "{o:?} {d:?}");
}

/// #30211: an offset plane through a corner, and a plane at an angle turned about a corner, made
/// in a moved component, go through the corner where it is shown, not the corner of the other
/// box that would be there unmoved.
#[test]
fn planes_through_a_corner_in_a_moved_component_take_the_corner_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0]}));
    run(&mut s, "construct.plane.offset", json!({"base": "YZ", "through": {"vertex": [110, 10, 10]}, "name": "Wall"}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    let tilted = json!({"base": "XY", "axis": "Y", "angle": "10 deg", "direction_only": true, "pivot": {"vertex": [110, 10, 10]}, "name": "Ramp"});
    run(&mut s, "construct.plane.at_angle", tilted);
    // It turns about the line along Y in the base plane under the corner.
    let pl = plane(&s, "Ramp");
    assert!(on_plane(&pl, Vec3::new(110.0, 0.0, 0.0)) && on_plane(&pl, Vec3::new(110.0, 10.0, 0.0)), "{pl:?}");
    // On the first box's side face rather than a base plane.
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [100, 5, 5]}, "through": {"vertex": [110, 10, 10]}, "name": "Facing"}));
    let pl = plane(&s, "Facing");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    let tilted = json!({"base": {"face": [105, 5, 10]}, "axis": "Y", "angle": "10 deg", "direction_only": true, "pivot": {"vertex": [110, 10, 10]}, "name": "Lean"});
    run(&mut s, "construct.plane.at_angle", tilted);
    let pl = plane(&s, "Lean");
    assert!(on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"edge": [110, 5, 10]}, "angle": "10 deg", "name": "Hinge"}));
    let pl = plane(&s, "Hinge");
    assert!(on_plane(&pl, Vec3::new(110.0, 0.0, 10.0)) && on_plane(&pl, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
    // An edit from the root takes the new corner where it is shown too.
    run(&mut s, "component.activate", json!({"component": 0}));
    let params = json!({"base": "YZ", "through": {"vertex": [100, 10, 10]}});
    run(&mut s, "timeline.redefine", json!({"feature": "Wall", "command": "construct.plane.offset", "params": params}));
    let pl = plane(&s, "Wall");
    assert!(parallel(pl.normal(), Vec3::X) && on_plane(&pl, Vec3::new(100.0, 10.0, 10.0)), "{pl:?}");
}

/// #36438: a point added to a tangent plane where it already touches changes nothing, the way the
/// plane faces included: in a hole as on a shaft, it faces as the surface without the point does
/// (away from the axis), so a sketch on it extrudes to the same side.
#[test]
fn a_point_added_where_a_tangent_plane_touches_leaves_it_as_it_was() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, -20], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "base": [50, 0, 0], "operation": "new"}));
    for (name, at) in [("Hole", [0.0, 10.0, 5.0]), ("Shaft", [50.0, 5.0, 5.0])] {
        let params = json!({"face": {"face": at}, "at": at, "name": name});
        run(&mut s, "construct.plane.tangent", params);
        let before = plane(&s, name);
        let with_point = json!({"face": {"face": at}, "at": at, "point": {"point": at}});
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": "construct.plane.tangent", "params": with_point}));
        let after = plane(&s, name);
        assert!(near(after.origin, before.origin) && after.normal().dot(before.normal()) > 0.999, "{name}: {before:?} became {after:?}");
        assert!(after.normal().dot(Vec3::Y) > 0.999, "{name}: faces away from the axis: {after:?}");
    }
}

/// #36438: a point that leaves a hole's wall for the round on its rim keeps the plane facing the
/// way it faced on the wall (away from the axis), so the plane does not turn over at the seam.
#[test]
fn a_tangent_plane_at_a_point_keeps_its_side_round_a_hole_rim() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20, "center": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, -20], "operation": "cut"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 10, 10]], "radius": 2}));
    // On the round 10 degrees from the wall: the round's tube is about (0, 12, 8), radius 2.
    let t = 10.0_f64.to_radians();
    let on_round = [0.0, 12.0 - 2.0 * t.det_cos(), 8.0 + 2.0 * t.det_sin()];
    for (name, at) in [("Wall", [0.0, 10.0, 0.0]), ("Round", on_round)] {
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 10, 0]}, "point": {"point": at}, "name": name}));
    }
    let (wall, round) = (plane(&s, "Wall"), plane(&s, "Round"));
    assert!(wall.normal().dot(Vec3::Y) > 0.999, "{wall:?}");
    assert!(round.normal().dot(wall.normal()) > 0.9, "the plane turned over at the seam: {round:?}");
}

/// #26900: a tangent plane placed at a corner in a moved component touches at the corner where it is
/// shown, not at the corner of the other box that would be there unmoved.
#[test]
fn a_tangent_plane_at_a_corner_in_a_moved_component_takes_the_corner_where_it_is_shown() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0]}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [110, 5, 5]}, "point": {"vertex": [110, 10, 10]}, "name": "T"}));
    let pl = plane(&s, "T");
    assert!(parallel(pl.normal(), Vec3::X) && near(pl.origin, Vec3::new(110.0, 10.0, 10.0)), "{pl:?}");
}

#[test]
fn axis_through_an_edge_of_one_of_several_bodies_sharing_its_name() {
    // A bar along X and a wall along Y, members of one Frame Member feature, so their edges share names. An axis
    // through the wall's top near edge (along Y) is that edge, found again by its name where it was picked, not the
    // same-named edge of the bar, which runs along X.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Frame"}));
    run(&mut s, "sketch.options", json!({"sketch_3d": true}));
    run(&mut s, "sketch.line3d", json!({"points": [[0, 0, 0], [100, 0, 0]]}));
    run(&mut s, "sketch.line3d", json!({"points": [[222.5, -200, 0], [222.5, 200, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "frame.member", json!({"sketch": "Frame", "profile": {"kind": "bar", "width": 45, "height": 45}, "body_name": "Frame"}));
    let wall = s.model.state().bodies.iter().map(|b| b.body.exact_bounds().unwrap()).find(|b| b.min.x > 150.0).unwrap();
    let at = Vec3::new(wall.min.x, 0.0, wall.max.z);
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [at.x, at.y, at.z]}, "name": "E"}));
    let (o, d) = axis(&s, "E");
    assert!(parallel(d, Vec3::Y) && on_line(o, d, at), "{o:?} {d:?}");

    let mut state = (*s.model.state()).clone();
    let wall_body = state.bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.x > 150.0).unwrap();
    let name = solidcraft_doc::naming::edge_names_at(wall_body, &[at]).remove(0);
    let expected = wall_body.name.clone();
    // Raising the pick 100 mm puts it beyond both members' reach. The wall's edge
    // midpoint remains nearer than the bar's: their horizontal separation exceeds 100 mm.
    let stale = at + Vec3::new(0.0, 0.0, 100.0);
    for _ in 0..2 {
        let (body, _, _) = solidcraft_doc::construct::named_edge_pick(&state, stale, &name).unwrap();
        assert_eq!(body, expected, "a stale pick chooses the nearer member in either body order");
        state.bodies.reverse();
    }
}

#[test]
fn point_at_a_vertex() {
    let mut s = part();
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [39, 29, 19]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(40.0, 30.0, 20.0)));
}

/// A vertex named by its edges is where every one of them ends. The bottom front edge and the
/// uprights at both its ends don't all meet anywhere, so their names give no vertex and the pick
/// decides: the top front corner, not an end of the first edge.
#[test]
fn a_vertex_is_where_every_named_edge_ends() {
    let mut s = part();
    let state = s.model.state();
    let b = state.body("Box").unwrap_or_else(|| panic!("no Box"));
    let at = [Vec3::new(20.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0)];
    let edges = solidcraft_doc::naming::edge_names_at(b, &at);
    assert!(edges.iter().all(|n| !n.is_empty()), "{edges:?}");
    run(&mut s, "construct.point.vertex", json!({"point": {"type": "vertex", "at": [0, 0, 20], "edges": edges}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_through_two_edges() {
    let mut s = part();
    run(&mut s, "construct.point.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 0]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(40.0, 0.0, 0.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_the_average_of_points_takes_any_number_in_any_order_and_follows_them() {
    let mut s = part();
    // two vertices: halfway between them
    run(&mut s, "construct.point.average", json!({"points": [{"vertex": [0.5, 0.5, 0.5]}, {"vertex": [39, 29, 19]}], "name": "M"}));
    assert!(near(point(&s, "M"), Vec3::new(20.0, 15.0, 10.0)), "{:?}", point(&s, "M"));
    // three points, given in either order: their centroid
    let corners = [json!({"vertex": [0.5, 0.5, 0.5]}), json!({"vertex": [39, 0.5, 0.5]}), json!({"vertex": [0.5, 29, 0.5]})];
    run(&mut s, "construct.point.average", json!({"points": corners, "name": "C"}));
    let reversed: Vec<Value> = corners.iter().rev().cloned().collect();
    run(&mut s, "construct.point.average", json!({"points": reversed, "name": "R"}));
    let centroid = Vec3::new(40.0 / 3.0, 10.0, 0.0);
    assert!(near(point(&s, "C"), centroid), "{:?}", point(&s, "C"));
    assert!(near(point(&s, "R"), centroid), "{:?}", point(&s, "R"));
    // four points, one a construction point that moves: the average follows it
    run(&mut s, "construct.point.vertex", json!({"point": {"point": [0, 0, 0]}, "name": "A"}));
    let points = json!([{"construct_point": "A"}, {"point": [10, 20, 30]}, {"point": [10, 0, 0]}, {"point": [0, 20, 30]}]);
    run(&mut s, "construct.point.average", json!({"points": points, "name": "N"}));
    assert!(near(point(&s, "N"), Vec3::new(5.0, 10.0, 15.0)), "{:?}", point(&s, "N"));
    run(&mut s, "timeline.redefine", json!({"feature": "A", "command": "construct.point.vertex", "params": {"point": {"point": [-20, 0, 0]}}}));
    assert!(near(point(&s, "N"), Vec3::new(0.0, 10.0, 15.0)), "{:?}", point(&s, "N"));
    // saved as `{type: "average", points}`, and reopened where it was
    let saved = s.doc.to_json();
    assert!(saved.contains(r#""type":"average""#) || saved.contains(r#""type": "average""#), "{saved}");
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let reopened = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert!(near(point(&reopened, "N"), Vec3::new(0.0, 10.0, 15.0)), "{:?}", point(&reopened, "N"));
    // fewer than two points, or no list, is refused and adds nothing
    let features = s.doc.features.len();
    for params in [json!({}), json!({"points": []}), json!({"points": [{"point": [1, 2, 3]}]}), json!({"points": {"point": [1, 2, 3]}})] {
        assert!(s.execute("construct.point.average", &params).is_err(), "{params}");
    }
    assert_eq!(s.doc.features.len(), features);
}

/// Two 20 mm cubes, `A` around (10, 10, 10) and `B` around (90, 10, 10), `B` as long along X as
/// the parameter `long`, and the point `Balance` at their center of mass (the values of #36623).
fn balanced_cubes() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run(&mut s, "solid.box", json!({"length": "long", "width": 20, "height": 20, "corner": [80, 0, 0], "body_name": "B"}));
    run(&mut s, "material.create", json!({"name": "Light", "density_g_cm3": 2}));
    run(&mut s, "material.create", json!({"name": "Dense", "density_g_cm3": 4}));
    run(&mut s, "material.assign", json!({"bodies": ["A", "B"], "material": "Light"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["A", "B"], "name": "Balance"}));
    s
}

/// Where Center of Mass has `bodies` now.
fn mass_center(s: &mut Session, bodies: Value) -> Vec3 {
    let r = run(s, "inspect.center_of_mass", json!({"bodies": bodies}));
    serde_json::from_value::<[f64; 3]>(r["center"].clone()).map(Vec3::from).unwrap()
}

/// The error and the warning of the step `name`.
fn step_notes(s: &Session, name: &str) -> (Option<String>, Option<String>) {
    let id = s.doc.find_feature(name).unwrap().id;
    s.model.results.iter().find(|r| r.id == id).map(|r| (r.error.clone(), r.warning.clone())).unwrap_or_else(|| panic!("{name} was not evaluated"))
}

fn no_errors(s: &Session) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn exactly(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// #36623: the point is found again from the bodies as they are, by volume and density: with one
/// material, with B twice as dense (190 / 3 along X), with B 40 mm long, and with B left out of
/// the mass. Materials and Include in Mass are not in the bodies, so the step is keyed on them.
#[test]
fn a_point_at_the_center_of_mass_follows_size_material_and_include_in_mass() {
    let mut s = balanced_cubes();
    no_errors(&s);
    let at = |x: f64| Vec3::new(x, 10.0, 10.0);
    assert!(exactly(point(&s, "Balance"), at(50.0)), "{:?}", point(&s, "Balance"));
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "Dense"}));
    assert!(exactly(point(&s, "Balance"), at(190.0 / 3.0)), "B twice as dense: {:?}", point(&s, "Balance"));
    assert!(exactly(point(&s, "Balance"), mass_center(&mut s, json!(["A", "B"]))));
    // The material itself changed, not which one B has.
    run(&mut s, "material.edit", json!({"material": "Dense", "density_g_cm3": 6}));
    assert!(exactly(point(&s, "Balance"), at(70.0)), "B three times as dense: {:?}", point(&s, "Balance"));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(exactly(point(&s, "Balance"), at(50.0)), "undone: {:?}", point(&s, "Balance"));
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "40 mm"}));
    assert!(exactly(point(&s, "Balance"), at(70.0)), "B from 80 to 120: {:?}", point(&s, "Balance"));
    run(&mut s, "body.mass", json!({"body": "B", "include": false}));
    assert!(exactly(point(&s, "Balance"), at(10.0)), "B left out: {:?}", point(&s, "Balance"));
    assert_eq!(step_notes(&s, "Balance"), (None, None));
    run(&mut s, "body.mass", json!({"body": "B", "include": true}));
    assert!(exactly(point(&s, "Balance"), at(70.0)), "B counted again: {:?}", point(&s, "Balance"));
    // Reopened, it stands where it was, and follows on.
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut reopened = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert!(exactly(point(&reopened, "Balance"), at(70.0)), "{:?}", point(&reopened, "Balance"));
    run(&mut reopened, "parameters.change", json!({"name": "long", "expression": "20 mm"}));
    assert!(exactly(point(&reopened, "Balance"), at(50.0)), "{:?}", point(&reopened, "Balance"));
}

/// #36623: the point is ordinary construction geometry: a plane through it, the sketch on that
/// plane and the boss made from it move with each change, in the reopened design too.
#[test]
fn a_sketch_on_the_center_of_mass_follows_it() {
    let mut s = balanced_cubes();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "X"}, "point": {"construct_point": "Balance"}, "name": "Cut"}));
    run(&mut s, "sketch.create", json!({"plane": "Cut", "name": "Ring"}));
    run(&mut s, "sketch.project", json!({"refs": [{"point": "Balance"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let id = s.doc.find_feature("Ring").unwrap().id;
    let projected = |s: &Session| {
        let state = s.model.state();
        let sketch = state.sketch(id).unwrap();
        let on = sketch.sketch.points.iter().map(|p| sketch.plane.to_world(p.pos)).collect::<Vec<_>>();
        assert!(on.iter().any(|p| near(*p, point(s, "Balance"))), "{on:?} {:?}", point(s, "Balance"));
        sketch.plane.origin.x
    };
    assert!((projected(&s) - 50.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "40 mm"}));
    assert!((projected(&s) - 70.0).abs() < 1e-6);
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut s = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert!((projected(&s) - 70.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "20 mm"}));
    assert!((projected(&s) - 50.0).abs() < 1e-6);
    no_errors(&s);
}

/// #36623: the point weighs the bodies as they are at its step. A cut after it, a Combine after
/// it and a later Move of one of its bodies leave it; a Move of all of them takes it along, as it
/// takes every construction built on the bodies it moves (#10127).
#[test]
fn later_features_leave_a_point_at_the_center_of_mass() {
    let mut s = balanced_cubes();
    let start = Vec3::new(50.0, 10.0, 10.0);
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 20, "body_name": "Tool", "corner": [100, 40, 0], "operation": "new"}));
    run(&mut s, "solid.move", json!({"bodies": ["Tool"], "translate": [-10, -40, 0]}));
    run(&mut s, "solid.combine", json!({"target": "B", "tools": ["Tool"], "operation": "cut"}));
    assert!(mass_center(&mut s, json!(["A", "B"])).x < 40.0, "the cut took half of B");
    assert!(exactly(point(&s, "Balance"), start), "after the cut: {:?}", point(&s, "Balance"));
    run(&mut s, "solid.move", json!({"bodies": ["B"], "translate": [0, 30, 0]}));
    assert!(exactly(point(&s, "Balance"), start), "one body moved: {:?}", point(&s, "Balance"));
    run(&mut s, "solid.move", json!({"bodies": ["A", "B"], "translate": [0, 0, 5]}));
    assert!(exactly(point(&s, "Balance"), start + Vec3::new(0.0, 0.0, 5.0)), "both moved: {:?}", point(&s, "Balance"));
    no_errors(&s);
}

/// #36623: with nothing left to weigh the step says why and there is no point, not one at the
/// origin. With another body left, a body that is open or gone is told apart from one that is
/// deliberately left out of the mass.
#[test]
fn a_point_at_the_center_of_mass_says_why_it_cannot_be_found() {
    let gone = |s: &Session| construction_points(s).iter().all(|p| p.1 != "Balance");
    // Left out of the mass.
    let mut s = balanced_cubes();
    run(&mut s, "body.mass", json!({"bodies": ["A", "B"], "include": false}));
    let (error, _) = step_notes(&s, "Balance");
    assert!(error.as_ref().is_some_and(|e| e.contains("Include in Mass is off for `A`; Include in Mass is off for `B`")), "{error:?}");
    assert!(gone(&s));
    run(&mut s, "body.mass", json!({"bodies": ["A"], "include": true}));
    assert!(exactly(point(&s, "Balance"), Vec3::new(10.0, 10.0, 10.0)), "{:?}", point(&s, "Balance"));
    // Opened before the step: the other body still counts, with a warning; alone it is refused.
    for (bodies, x) in [(json!(["A", "B"]), Some(90.0)), (json!(["A"]), None)] {
        let mut s = balanced_cubes();
        run(&mut s, "timeline.redefine", json!({"feature": "Balance", "command": "construct.point.mass_center", "params": {"bodies": bodies}}));
        run(&mut s, "timeline.rollback", json!({"position": 2}));
        run(&mut s, "surface.unstitch", json!({"body": "A", "faces": [[10, 10, 20]]}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let (error, warning) = step_notes(&s, "Balance");
        match x {
            Some(x) => {
                assert!(exactly(point(&s, "Balance"), Vec3::new(x, 10.0, 10.0)), "{:?}", point(&s, "Balance"));
                assert!(warning.as_ref().is_some_and(|w| w.contains("`A` is not weighed: it encloses no volume")), "{warning:?}");
            }
            None => {
                assert!(error.as_ref().is_some_and(|e| e.contains("`A` is not weighed: it encloses no volume")), "{error:?}");
                assert!(gone(&s));
            }
        }
    }
    // Deleted before the step: the point is not that of the other body alone.
    let mut s = balanced_cubes();
    run(&mut s, "timeline.rollback", json!({"position": 2}));
    run(&mut s, "solid.remove", json!({"bodies": ["B"]}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let (error, _) = step_notes(&s, "Balance");
    assert!(error.as_ref().is_some_and(|e| e.contains("`B` is not among the bodies at this step")), "{error:?}");
    assert!(gone(&s));
    // Choosing again mends it.
    run(&mut s, "timeline.redefine", json!({"feature": "Balance", "command": "construct.point.mass_center", "params": {"bodies": ["A"]}}));
    assert!(exactly(point(&s, "Balance"), Vec3::new(10.0, 10.0, 10.0)), "{:?}", point(&s, "Balance"));
    no_errors(&s);
}

/// #36623: the bodies are followed through a rename and through a Combine put before the step,
/// which joins one into the other: the point is that of the joined body, and the step says so.
#[test]
fn a_point_at_the_center_of_mass_follows_renamed_and_joined_bodies() {
    use solidcraft_doc::construct::PointDef;
    let mut s = balanced_cubes();
    run(&mut s, "body.rename", json!({"body": "B", "name": "Weight"}));
    let saved = |s: &Session| match &s.doc.find_feature("Balance").unwrap().kind {
        solidcraft_doc::FeatureKind::ConstructionPoint { def: PointDef::MassCenter { bodies } } => {
            bodies.iter().map(ToString::to_string).collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(saved(&s), ["A", "Weight"]);
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "40 mm"}));
    assert!(exactly(point(&s, "Balance"), Vec3::new(70.0, 10.0, 10.0)), "{:?}", point(&s, "Balance"));
    run(&mut s, "timeline.rollback", json!({"position": 2}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Bar", "operation": "new"}));
    run(&mut s, "solid.combine", json!({"target": "A", "tools": ["Bar", "Weight"], "operation": "join"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let (error, warning) = step_notes(&s, "Balance");
    assert_eq!(error, None);
    assert!(warning.as_ref().is_some_and(|w| w.contains("`Weight` is part of `A` now")), "{warning:?}");
    assert!(exactly(point(&s, "Balance"), Vec3::new(60.0, 10.0, 10.0)), "0 to 120 in one body: {:?}", point(&s, "Balance"));
}

/// #36623: a point made in a component is found and saved in that component's frame, so it goes
/// with each placement; one made in the root weighs the placements chosen where they stand.
#[test]
fn a_point_at_the_center_of_mass_works_in_a_moved_component_and_over_placements() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [100, 0, 0], "body_name": "Block"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Block"], "name": "Own"}));
    assert!(exactly(point(&s, "Own"), Vec3::new(110.0, 10.0, 10.0)), "{:?}", point(&s, "Own"));
    let own = s.model.state().construct.iter().find(|c| c.name == "Own").map(|c| c.geom.clone()).unwrap();
    assert!(matches!(own, solidcraft_doc::construct::ConstructGeom::Point(p) if exactly(p, Vec3::new(10.0, 10.0, 10.0))), "{own:?}");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [200, 0, 0]}));
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert_eq!(names, ["Block", "Block (Part:2)"]);
    // Inside the component the body is there once: either placement is the body itself, and the
    // two together are not.
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Block (Part:2)"], "name": "Again"}));
    assert!(exactly(point(&s, "Again"), Vec3::new(110.0, 10.0, 10.0)), "{:?}", point(&s, "Again"));
    let refused = s.execute("construct.point.mass_center", &json!({"bodies": names})).unwrap_err().to_string();
    assert!(refused.contains("`Block` is chosen at more than one placement"), "{refused}");
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": names, "name": "Both"}));
    let both = mass_center(&mut s, json!(names));
    assert!(exactly(point(&s, "Both"), both), "{:?} {both:?}", point(&s, "Both"));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "translate": [0, 40, 0]}));
    assert!(exactly(point(&s, "Both"), both + Vec3::new(0.0, 20.0, 0.0)), "one placement moved: {:?}", point(&s, "Both"));
    // The body's own name and the component's are both in a placement's name.
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Slab"}));
    assert_eq!(step_notes(&s, "Both"), (None, None));
    assert!(exactly(point(&s, "Both"), both + Vec3::new(0.0, 20.0, 0.0)), "renamed: {:?}", point(&s, "Both"));
    no_errors(&s);
}

/// The design saved and opened again, so nothing of the model it had is left.
fn reopened(s: &Session) -> Session {
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    crate::session_new(crate::io::read_design(&bytes).unwrap())
}

/// Boxes `Block` (0 to 20 along X) and `Peg` (20 to 60) in `Part`, placed at the origin and 200 mm
/// along Y, with the root active.
fn part_placed_twice() -> Session {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Peg", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 200, 0]}));
    s
}

/// #36623: the name of a further placement's body holds the body's and the component's, and a
/// rename of either is followed in the design itself: the step finds its bodies once nothing of
/// the old model is left. So it does for a body that a later Combine used up.
#[test]
fn a_point_at_the_center_of_mass_keeps_a_renamed_placement_when_reopened() {
    let mut s = part_placed_twice();
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Block", "Block (Part:2)"], "name": "Both"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Peg (Part:2)"], "name": "Far"}));
    let check = |s: &Session, what: &str| {
        for (name, at) in [("Both", Vec3::new(10.0, 110.0, 10.0)), ("Far", Vec3::new(40.0, 210.0, 10.0))] {
            assert_eq!(step_notes(s, name), (None, None), "{what}: {name}");
            assert!(exactly(point(s, name), at), "{what}: {name} {:?}", point(s, name));
        }
    };
    check(&s, "made");
    run(&mut s, "body.rename", json!({"body": "Block", "name": "Slab"}));
    check(&s, "body renamed");
    check(&reopened(&s), "body renamed, reopened");
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Arm"}));
    check(&s, "component renamed");
    check(&reopened(&s), "component renamed, reopened");
    run(&mut s, "component.activate", json!({"component": "Arm"}));
    run(&mut s, "solid.combine", json!({"target": "Slab", "tools": ["Peg"], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.rename", json!({"component": "Arm", "name": "Leg"}));
    check(&s, "joined later");
    check(&reopened(&s), "joined later, reopened");
    no_errors(&s);
}

/// #36623: a body joined into another before the step is weighed as that body, at the placement
/// chosen and not at the component's first.
#[test]
fn a_point_at_the_center_of_mass_follows_a_joined_body_at_its_placement() {
    let mut s = part_placed_twice();
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Peg (Part:2)"], "name": "Far"}));
    assert!(exactly(point(&s, "Far"), Vec3::new(40.0, 210.0, 10.0)), "{:?}", point(&s, "Far"));
    run(&mut s, "timeline.rollback", json!({"position": 2}));
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Peg"], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let check = |s: &Session, what: &str, note: &str| {
        let (error, warning) = step_notes(s, "Far");
        assert_eq!(error, None, "{what}");
        assert!(warning.as_ref().is_some_and(|w| w.contains(note)), "{what}: {warning:?}");
        assert!(exactly(point(s, "Far"), Vec3::new(30.0, 210.0, 10.0)), "{what}: 0 to 60 in one body: {:?}", point(s, "Far"));
    };
    let short = "`Peg (Part:2)` is part of `Block (Part:2)` now";
    check(&reopened(&s), "reopened", short);
    check(&s, "joined", short);
    // A slash in another name has every placed body named by its key, `Peg` too.
    run(&mut s, "component.create", json!({"name": "Nut 1/2", "parent": "root", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let by_key = format!("`Peg (Part:2)` is part of `{}` now", at_gone(&s, "Block", "Part:2"));
    check(&s, "beside a slash", &by_key);
    check(&reopened(&s), "beside a slash, reopened", &by_key);
}

/// #36623: a Move of a body takes the point along where the body is weighed. `Part` turned a
/// quarter about Z has its body move another way there than where it is placed first, and a point
/// that weighs both placements stands between the two.
#[test]
fn a_point_at_the_center_of_mass_goes_with_its_body_at_its_placement() {
    for turned in [false, true] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Peg", "operation": "new"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [200, 0, 0]}));
        if turned {
            run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": [200, 0, 0]}));
        }
        // Where `x`, `y` of the part is at its second placement.
        let there = |x: f64, y: f64| if turned { Vec3::new(200.0 - y, x, 10.0) } else { Vec3::new(200.0 + x, y, 10.0) };
        weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
        weigh(&mut s, "Peg there", "Peg (Part:2)");
        run(&mut s, "construct.point.mass_center", json!({"bodies": ["Block", "Block (Part:2)"], "name": "Both"}));
        run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Far"}, "b": {"construct_point": "Peg there"}, "name": "Line"}));
        assert!(exactly(point(&s, "Far"), there(10.0, 10.0)), "turned {turned}: {:?}", point(&s, "Far"));
        // A quarter turn about Z in the part: x, y goes to -y, x.
        run(&mut s, "component.activate", json!({"component": "Part"}));
        run(&mut s, "solid.move", json!({"bodies": ["Block", "Peg"], "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let near = Vec3::new(-10.0, 10.0, 10.0);
        for (s, what) in [(&s, "moved"), (&reopened(&s), "reopened")] {
            for (name, at) in
                [("Near", near), ("Far", there(-10.0, 10.0)), ("Peg there", there(-10.0, 40.0)), ("Both", (near + there(-10.0, 10.0)) / 2.0)]
            {
                assert!(exactly(point(s, name), at), "turned {turned}, {what}: {name} {:?}, not {at:?}", point(s, name));
            }
            let (o, d) = axis(s, "Line");
            let on = [there(-10.0, 10.0), there(-10.0, 40.0)].into_iter().all(|p| on_line(o, d, p));
            assert!(on, "turned {turned}, {what}: {o:?} {d:?}");
        }
        for body in ["Block", "Block (Part:2)"] {
            let name = if body == "Block" { "Near" } else { "Far" };
            let measured = mass_center(&mut s, json!([body]));
            assert!(exactly(point(&s, name), measured), "turned {turned}: {name} {:?}, not {measured:?}", point(&s, name));
        }
        // The placement turned about the point as it was before the move: only the move sees that.
        let before = there(10.0, 10.0);
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": before}));
        let moved = there(-10.0, 10.0) - before;
        let at = before + Vec3::new(-moved.y, moved.x, 0.0);
        let measured = mass_center(&mut s, json!(["Block (Part:2)"]));
        assert!(exactly(measured, at), "turned {turned}: {measured:?}, not {at:?}");
        assert!(exactly(point(&s, "Far"), at), "turned {turned}, placement turned: {:?}, not {at:?}", point(&s, "Far"));
        no_errors(&s);
    }
}

/// #36623: a Combine joins only what is there. While the feature that makes it is suppressed, a
/// body is part of nothing: a step that weighs it fails, and does not go to the body it was joined
/// into, at a further placement either. It is back where it was once the feature is.
#[test]
fn a_point_at_the_center_of_mass_of_a_joined_body_fails_while_its_feature_is_suppressed() {
    let mut joined = Vec::new();
    // `Block` is 0 to 20 along X, `Peg` 20 to 60 and `Tip` 60 to 80.
    let tip = json!({"length": 20, "width": 20, "height": 20, "corner": [60, 0, 0], "body_name": "Tip", "operation": "new"});
    for (tools, x) in [(json!(["Peg"]), 30.0), (json!(["Peg", "Tip"]), 40.0)] {
        let join = json!({"target": "Block", "tools": tools, "operation": "join"});
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Peg", "operation": "new"}));
        run(&mut s, "solid.box", tip.clone());
        weigh(&mut s, "Balance", "Peg");
        run(&mut s, "timeline.rollback", json!({"position": 3}));
        run(&mut s, "solid.combine", join.clone());
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        joined.push((format!("{tools}"), s, Vec3::new(x, 10.0, 10.0)));
        for (body, y) in [("Peg", 10.0), ("Peg (Part:2)", 210.0)] {
            let mut s = part_placed_twice();
            run(&mut s, "component.activate", json!({"component": "Part"}));
            run(&mut s, "solid.box", tip.clone());
            run(&mut s, "component.activate", json!({"component": "root"}));
            weigh(&mut s, "Balance", body);
            run(&mut s, "timeline.rollback", json!({"position": 3}));
            run(&mut s, "component.activate", json!({"component": "Part"}));
            run(&mut s, "solid.combine", join.clone());
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "timeline.rollback", json!({"position": "end"}));
            joined.push((format!("{tools}, {body} of Part"), s, Vec3::new(x, y, 10.0)));
        }
    }
    for (what, mut s, at) in joined {
        let peg = s.doc.features.iter().find(|f| f.body_names.iter().any(|n| n == "Peg")).unwrap().id;
        let steps: Vec<String> = s.doc.features.iter().filter(|f| !f.kind.weighed_bodies().is_empty()).map(|f| f.name.clone()).collect();
        for suppressed in [false, true, false] {
            run(&mut s, "timeline.suppress", json!({"feature": peg, "suppressed": suppressed}));
            for s in [&s, &reopened(&s)] {
                for step in &steps {
                    let (error, warning) = step_notes(s, step);
                    let failed = error.as_ref().is_some_and(|e| e.contains("is not among the bodies at this step"));
                    assert_eq!(failed, suppressed, "{what}: {step}: {error:?}");
                    let part_of = warning.as_ref().is_some_and(|w| w.contains("is part of `Block"));
                    assert_eq!(part_of, !suppressed, "{what}: {step}: {warning:?}");
                }
                if !suppressed {
                    assert!(exactly(point(s, "Balance"), at), "{what}: {:?}", point(s, "Balance"));
                    let (o, d) = axis(s, "Balance axis");
                    assert!(on_line(o, d, at) && d.x.abs() > 1.0 - 1e-9, "{what}: {o:?} {d:?}");
                }
            }
        }
    }
}

/// The points at the center of mass `wanted` names, each with the names of the bodies its step
/// keeps and where it is, in the design and once it is opened again. One with no place has to
/// fail, since its body is not there. The principal axis named after each
/// ([`weigh`]) weighs the same bodies, goes through the point and fails with it.
fn assert_weighed(s: &Session, what: &str, wanted: &[(&str, &[&str], Option<Vec3>)]) {
    for (s, what) in [(s, what.to_string()), (&reopened(s), format!("{what}, reopened"))] {
        for (name, bodies, at) in wanted {
            let through = format!("{name} axis");
            for step in [*name, &through] {
                let kind = &s.doc.features.iter().find(|f| f.name == step).unwrap().kind;
                let kept: Vec<&str> = kind.weighed_bodies().iter().map(|b| b.0.as_str()).collect();
                assert_eq!(kept, *bodies, "{what}: {step}");
                let error = step_notes(s, step).0;
                match at {
                    Some(_) => assert_eq!(error, None, "{what}: {step}"),
                    None => {
                        let error = error.unwrap_or_else(|| panic!("{what}: {step} has to fail"));
                        assert!(error.contains("is not among the bodies at this step"), "{what}: {step}: {error}");
                    }
                }
            }
            if let Some(at) = at {
                assert_eq!(step_notes(s, name).1, None, "{what}: {name}");
                assert!(exactly(point(s, name), *at), "{what}: {name} {:?}", point(s, name));
                let (o, d) = axis(s, &through);
                assert!(on_line(o, d, *at), "{what}: {through} {o:?} {d:?}");
            }
        }
    }
}

/// `name` at the center of mass of `body`, with a principal axis of the same body.
fn weigh(s: &mut Session, name: &str, body: &str) {
    weigh_together(s, name, &[body]);
}

/// [`weigh`] for the center of mass and the axis of all of `bodies`.
fn weigh_together(s: &mut Session, name: &str, bodies: &[&str]) {
    run(s, "construct.point.mass_center", json!({"bodies": bodies, "name": name}));
    run(s, "construct.axis.principal", json!({"bodies": bodies, "which": 1, "name": format!("{name} axis")}));
}

/// `Near` at the center of mass of `near`, and `Far` at that of `far`, each with its axis.
fn weigh_near_and_far(s: &mut Session, near: &str, far: &str) {
    run(s, "component.activate", json!({"component": "root"}));
    weigh(s, "Near", near);
    weigh(s, "Far", far);
}

/// The center of the 20 mm cube `Block`, 200 mm along Y for each placement before it.
fn cube_at(placement: f64) -> Vec3 {
    Vec3::new(10.0, 10.0 + 200.0 * placement, 10.0)
}

/// #36623: a placement moved into another component gives its bodies another name in the design.
/// The point goes on weighing them where they were, whichever placement moves.
#[test]
fn a_point_at_the_center_of_mass_stays_on_its_body_when_the_component_moves_into_another() {
    let mut s = part_placed_twice();
    run(&mut s, "component.create", json!({"name": "Container", "grounded": false}));
    weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
    let made: &[(&str, &[&str], Option<Vec3>)] = &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Part:2)"], Some(cube_at(1.0)))];
    let inside: &[(&str, &[&str], Option<Vec3>)] =
        &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Container:1/Part:2)"], Some(cube_at(1.0)))];
    assert_weighed(&s, "made", made);
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:2", "parent": "Container"}));
    assert_weighed(&s, "moved in", inside);
    run(&mut s, "edit.undo", json!({}));
    assert_weighed(&s, "undone", made);
    run(&mut s, "edit.redo", json!({}));
    assert_weighed(&s, "redone", inside);
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": "Container"}));
    assert_weighed(&s, "the first one too", inside);
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:2", "parent": 0}));
    assert_weighed(&s, "moved out", made);
    no_errors(&s);
}

/// #36623: the copies a pattern makes of a component go with it into another one, and so do the
/// names of their bodies.
#[test]
fn a_point_at_the_center_of_mass_stays_on_a_pattern_copy_when_the_pattern_moves_into_another_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Part"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 200}));
    run(&mut s, "component.create", json!({"name": "Container", "grounded": false}));
    weigh_near_and_far(&mut s, "Block", "Block (Part:3)");
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": "Container"}));
    assert_weighed(&s, "moved in", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Container:1/Part:3)"], Some(cube_at(2.0)))]);
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": 0}));
    assert_weighed(&s, "moved out", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Part:3)"], Some(cube_at(2.0)))]);
    no_errors(&s);
}

/// The name a step keeps for the body `own` at the placement of `s` called `occurrence` once that
/// is gone: by the ids, which nothing else gets.
fn at_gone(s: &Session, own: &str, occurrence: &str) -> String {
    let mut ids = Vec::new();
    let mut parent = 0;
    for name in occurrence.split('/') {
        let o = s.doc.occurrences.iter().find(|o| o.parent == parent && o.name == name).unwrap();
        ids.push(o.id.to_string());
        parent = o.component;
    }
    format!("\"{own}\"@occ[{}]", ids.join("/"))
}

/// #36623: the body at a component's first placement has its own name. When that placement goes,
/// the next one is the first: the point that weighed the body there fails and says why, and never
/// moves to the other placement.
#[test]
fn a_point_at_the_center_of_mass_never_moves_to_another_placement() {
    let twice = || {
        let mut s = part_placed_twice();
        weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
        s
    };
    let mut s = twice();
    let gone = at_gone(&s, "Block", "Part:1");
    run(&mut s, "selection.delete", json!({"occurrences": ["Part:1"]}));
    assert_weighed(&s, "first placement deleted", &[("Near", &[&gone], None), ("Far", &["Block"], Some(cube_at(1.0)))]);

    let mut s = twice();
    let gone = at_gone(&s, "Block", "Part:2");
    run(&mut s, "selection.delete", json!({"occurrences": ["Part:2"]}));
    assert_weighed(&s, "second placement deleted", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &[&gone], None)]);
    // A new placement gets the name the deleted one had, and is another one all the same.
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 400, 0]}));
    assert!(s.doc.occurrences.iter().any(|o| o.name == "Part:2"));
    assert_weighed(&s, "placed again", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &[&gone], None)]);

    let mut s = part_placed_twice();
    run(&mut s, "component.create", json!({"name": "Holder", "grounded": false}));
    run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": "Holder"}));
    weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
    let gone = at_gone(&s, "Block", "Holder:1/Part:1");
    run(&mut s, "component.delete", json!({"component": "Holder"}));
    assert_weighed(&s, "its holder deleted", &[("Near", &[&gone], None), ("Far", &["Block"], Some(cube_at(1.0)))]);

    // A Combine makes the placement it changes a component of its own, after the points.
    let mut s = twice();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 20, "corner": [-10, 0, 0], "body_name": "Bar", "operation": "new"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Bar"], "operation": "join"}));
    assert_weighed(&s, "first placement joined", &[("Near", &["Block (2)"], None), ("Far", &["Block"], Some(cube_at(1.0)))]);
}

/// #36623: a body of the design can be called what a placed body was, before that placement is
/// deleted or after it. The point fails all the same, and never weighs that body.
#[test]
fn a_point_at_the_center_of_mass_of_a_deleted_placement_takes_no_body_of_that_name() {
    for (deleted, named_before) in [("Part:1", true), ("Part:1", false), ("Part:2", true), ("Part:2", false)] {
        let what = format!("{deleted}, named before: {named_before}");
        let mut s = part_placed_twice();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [500, 0, 0], "body_name": "Other", "operation": "new"}));
        weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
        let named = json!({"body": "Other", "name": format!("Block ({deleted})")});
        if named_before {
            run(&mut s, "body.rename", named.clone());
            for s in [&s, &reopened(&s)] {
                no_errors(s);
                let (near, far) = (point(s, "Near"), point(s, "Far"));
                assert!(exactly(near, cube_at(0.0)) && exactly(far, cube_at(1.0)), "{what}: {near:?} {far:?}");
            }
        }
        let gone = at_gone(&s, "Block", deleted);
        run(&mut s, "selection.delete", json!({"occurrences": [deleted]}));
        if !named_before {
            run(&mut s, "body.rename", named);
        }
        let (near, far): (&[&str], &[&str]) = if deleted == "Part:1" { (&[&gone], &["Block"]) } else { (&["Block"], &[&gone]) };
        let at = |placement: f64, bodies: &[&str]| (bodies != [gone.as_str()]).then(|| cube_at(placement));
        assert_weighed(&s, &what, &[("Near", near, at(0.0, near)), ("Far", far, at(1.0, far))]);
        // The deleted placement comes back with Undo, and its body with it.
        for _ in 0..if named_before { 1 } else { 2 } {
            run(&mut s, "edit.undo", json!({}));
        }
        no_errors(&s);
        assert!(exactly(point(&s, "Near"), cube_at(0.0)) && exactly(point(&s, "Far"), cube_at(1.0)), "{what}");
    }
}

/// #36623: a new body can be given the name that a placed one has, in the timeline before the step
/// that weighs the placed one or after it. Each step goes on weighing the body it chose, and fails
/// while that one is suppressed or once it is deleted: the other is never taken for it.
#[test]
fn a_point_at_the_center_of_mass_leaves_a_new_body_with_the_name_of_its_placement() {
    let placed = "Block (Part:2)";
    let cube = json!({"length": 10, "width": 10, "height": 10, "corner": [500, 0, 0], "body_name": placed, "operation": "new", "name": "Cube"});
    for rolled_back in [true, false] {
        let what = |then: &str| format!("rolled back: {rolled_back}, {then}");
        let mut s = part_placed_twice();
        weigh_near_and_far(&mut s, "Block", placed);
        let key = at_gone(&s, "Block", "Part:2");
        if rolled_back {
            run(&mut s, "timeline.rollback", json!({"position": 2}));
        }
        run(&mut s, "solid.box", cube.clone());
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let (near, far) = (("Near", &["Block"][..], Some(cube_at(0.0))), ("Far", &[key.as_str()][..], Some(cube_at(1.0))));
        assert_weighed(&s, &what("made"), &[near, far]);
        weigh(&mut s, "New", placed);
        let by_name = [placed];
        let new = |at: Option<Vec3>| ("New", &by_name[..], at);
        let there = Some(Vec3::new(505.0, 5.0, 5.0));
        assert_weighed(&s, &what("weighed"), &[near, far, new(there)]);
        run(&mut s, "timeline.suppress", json!({"feature": "Cube", "suppressed": true}));
        // The placed one has the name in the design now, and is chosen by it.
        weigh(&mut s, "Again", placed);
        let again = ("Again", &[key.as_str()][..], Some(cube_at(1.0)));
        assert_weighed(&s, &what("suppressed"), &[near, far, new(None), again]);
        run(&mut s, "timeline.suppress", json!({"feature": "Cube", "suppressed": false}));
        assert_weighed(&s, &what("back"), &[near, far, new(there), again]);
        run(&mut s, "timeline.delete", json!({"feature": "Cube"}));
        let gone = format!("{placed:?}@occ[]");
        assert_weighed(&s, &what("deleted"), &[near, far, ("New", &[&gone], None), again]);
        run(&mut s, "edit.undo", json!({}));
        assert_weighed(&s, &what("undone"), &[near, far, new(there), again]);
        no_errors(&s);
    }
}

/// `Other`, a 10 mm cube around (505, 5, 5), beside [`part_placed_twice`], with `Near` at its center
/// of mass, `Far` at that of the second `Block`, and `Cut`, which takes both of them away from `Bar`
/// and keeps them. A sketch projects a face of each.
fn other_beside_two_placements() -> Session {
    let mut s = part_placed_twice();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [500, 0, 0], "body_name": "Other", "operation": "new"}));
    run(&mut s, "solid.box", json!({"length": 510, "width": 210, "height": 5, "corner": [0, 0, 0], "body_name": "Bar", "operation": "new"}));
    weigh_near_and_far(&mut s, "Other", "Block (Part:2)");
    s
}

/// The names `Cut` takes its tools by, and the bodies the links of the sketch `Seen` are on.
fn tools_and_links(s: &Session) -> (Vec<String>, Vec<String>) {
    let kind = |name: &str| &s.doc.features.iter().find(|f| f.name == name).unwrap().kind;
    let solidcraft_doc::FeatureKind::Combine { tools, .. } = kind("Cut") else { panic!("{:?}", kind("Cut")) };
    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = kind("Seen") else { panic!("{:?}", kind("Seen")) };
    let links = sketch.links.iter().map(|l| match &l.source {
        solidcraft_sketch::LinkSource::Vertex { body, .. } => body.clone(),
        other => panic!("{other:?}"),
    });
    (tools.iter().map(|t| t.0.clone()).collect(), links.collect())
}

/// #36623: a body can be given the name a placed body has, which then has another, and give it
/// back. Each step follows the body it had: the two renames are one, not one after the other.
#[test]
fn a_point_at_the_center_of_mass_follows_its_body_to_the_name_of_a_placement_and_back() {
    let other = Some(Vec3::new(505.0, 5.0, 5.0));
    let mut s = other_beside_two_placements();
    let placed = "Block (Part:2)";
    let key = at_gone(&s, "Block", "Part:2");
    let near_and_far = |s: &Session, what: &str, near: &str, far: &str| {
        assert_weighed(s, what, &[("Near", &[near], other), ("Far", &[far], Some(cube_at(1.0)))]);
        no_errors(s);
    };
    near_and_far(&s, "made", "Other", placed);
    run(&mut s, "body.rename", json!({"body": "Other", "name": placed}));
    near_and_far(&s, "renamed", placed, &key);
    run(&mut s, "body.rename", json!({"body": placed, "name": "Other"}));
    near_and_far(&s, "renamed back", "Other", placed);
}

/// So do a Combine's tools and a sketch's projections, which keep a placed body by the same name.
#[test]
fn tools_and_projections_follow_their_body_to_the_name_of_a_placement_and_back() {
    let mut s = other_beside_two_placements();
    let placed = "Block (Part:2)";
    let key = at_gone(&s, "Block", "Part:2");
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Seen"}));
    let corners = json!([{"body": "Other", "vertex": [510, 10, 10]}, {"body": placed, "vertex": [20, 220, 20]}]);
    run(&mut s, "sketch.project", json!({"refs": corners}));
    run(&mut s, "sketch.finish", json!({}));
    // A projection made now has a placed body by its own name and the placement, one of an older
    // design by the name in the world.
    if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut s.doc_mut().features.iter_mut().find(|f| f.name == "Seen").unwrap().kind {
        sketch.links[1].source = solidcraft_sketch::LinkSource::Vertex { body: placed.into(), at: Vec3::new(20.0, 220.0, 20.0) };
        sketch.links[1].placement = None;
    }
    run(&mut s, "solid.combine", json!({"target": "Bar", "tools": ["Other"], "operation": "cut", "keep_tools": true, "name": "Cut"}));
    let named = |a: &str, b: &str| (vec![a.to_string()], vec![a.to_string(), b.to_string()]);
    assert_eq!(tools_and_links(&s), named("Other", placed), "made");
    run(&mut s, "body.rename", json!({"body": "Other", "name": placed}));
    assert_eq!(tools_and_links(&s), named(placed, &key), "renamed");
    no_errors(&s);
    no_errors(&reopened(&s));
    run(&mut s, "body.rename", json!({"body": placed, "name": "Other"}));
    assert_eq!(tools_and_links(&s), named("Other", placed), "renamed back");
    no_errors(&s);
    no_errors(&reopened(&s));
}

/// #36623: relinking a component to another design can give its body the name of a placed one.
#[test]
fn a_point_at_the_center_of_mass_follows_its_body_when_a_relink_names_it_like_a_placement() {
    let dir = folder("relink-names");
    let placed = "Block (Part:2)";
    let save = |file: &std::path::Path, body: &str| {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [500, 0, 0], "body_name": body}));
        run(&mut s, "file.save", json!({"path": file}));
    };
    let (one, two) = (dir.join("one.sc"), dir.join("two.sc"));
    save(&one, "Other");
    save(&two, placed);
    let mut s = part_placed_twice();
    run(&mut s, "component.insert_design", json!({"path": one, "name": "Unit"}));
    weigh_near_and_far(&mut s, "Other", placed);
    let key = at_gone(&s, "Block", "Part:2");
    let other = Some(Vec3::new(505.0, 5.0, 5.0));
    run(&mut s, "component.relink", json!({"component": "Unit", "path": two, "names": "sync"}));
    assert_weighed(&s, "relinked", &[("Near", &[placed], other), ("Far", &[&key], Some(cube_at(1.0)))]);
    run(&mut s, "component.relink", json!({"component": "Unit", "path": one, "names": "sync"}));
    assert_weighed(&s, "relinked back", &[("Near", &["Other"], other), ("Far", &[placed], Some(cube_at(1.0)))]);
    no_errors(&s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `Part` with the cube `Block`, placed `n` times, `gap` apart along Y, by the pattern `Row`, and
/// `Near`, `Mid` and `Far` at the centers of mass of the first, the second and the third one.
fn cubes_in_a_row() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "n", "expression": "3", "unit": ""}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "200 mm"}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.pattern.rectangular", json!({"components": ["Part"], "dir1": [0, 1, 0], "count1": "n", "spacing1": "gap", "name": "Row"}));
    weigh_near_and_far(&mut s, "Block", "Block (Part:3)");
    weigh(&mut s, "Mid", "Block (Part:2)");
    s
}

/// #36623: a point at the center of mass of a pattern's copy goes with it when the pattern's
/// spacing changes, and has its body by the new name when the component is renamed while the
/// pattern is suppressed.
#[test]
fn a_point_at_the_center_of_mass_follows_a_pattern_copy_through_spacing_and_a_rename() {
    let mut s = cubes_in_a_row();
    let at = |bodies: [&'static str; 2]| [("Mid", bodies[0], cube_at(1.5)), ("Far", bodies[1], cube_at(3.0))];
    let check = |s: &Session, what: &str, bodies: [&'static str; 2]| {
        for (name, body, place) in at(bodies) {
            assert_weighed(s, what, &[(name, &[body], Some(place))]);
        }
    };
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "300 mm"}));
    check(&s, "wider", ["Block (Part:2)", "Block (Part:3)"]);
    run(&mut s, "timeline.suppress", json!({"feature": "Row", "suppressed": true}));
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Arm"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Row", "suppressed": false}));
    check(&s, "renamed while suppressed", ["Block (Arm:2)", "Block (Arm:3)"]);
    no_errors(&s);
}

/// #36623: a pattern of components with fewer copies removes the last ones. The point that weighed
/// a body there fails, and goes on failing once a new copy has the name of the one it had.
#[test]
fn a_point_at_the_center_of_mass_of_a_removed_pattern_copy_takes_no_new_copy_of_that_name() {
    let count = |s: &mut Session, by: &str, n: u32| match by {
        "parameter" => run(s, "parameters.change", json!({"name": "n", "expression": n.to_string()})),
        "edit" => run(s, "timeline.edit", json!({"feature": "Row", "set": {"pattern.count1": n}})),
        _ => run(
            s,
            "timeline.redefine",
            json!({
                "feature": "Row", "command": "solid.pattern.rectangular",
                "params": {"components": ["Part"], "dir1": [0, 1, 0], "count1": n, "spacing1": 200}
            }),
        ),
    };
    for by in ["parameter", "edit", "redefine"] {
        let mut s = cubes_in_a_row();
        let made: &[(&str, &[&str], Option<Vec3>)] = &[
            ("Near", &["Block"], Some(cube_at(0.0))),
            ("Mid", &["Block (Part:2)"], Some(cube_at(1.0))),
            ("Far", &["Block (Part:3)"], Some(cube_at(2.0))),
        ];
        assert_weighed(&s, "made", made);
        let gone = at_gone(&s, "Block", "Part:3");
        let fewer: &[(&str, &[&str], Option<Vec3>)] =
            &[("Near", &["Block"], Some(cube_at(0.0))), ("Mid", &["Block (Part:2)"], Some(cube_at(1.0))), ("Far", &[&gone], None)];
        let r = count(&mut s, by, 2);
        assert!(by != "edit" || r["failing"].to_string().contains("Far"), "{by}: {r}");
        assert_weighed(&s, &format!("{by}: two"), fewer);
        count(&mut s, by, 3);
        assert!(s.doc.occurrences.iter().any(|o| o.name == "Part:3"), "{by}: the third one is back");
        assert_weighed(&s, &format!("{by}: three again"), fewer);
        for _ in 0..2 {
            run(&mut s, "edit.undo", json!({}));
        }
        assert_weighed(&s, &format!("{by}: undone"), made);
        no_errors(&s);
    }
}

/// #36623: so it is when the pattern goes with all its copies, also one that is suppressed or
/// comes after the history marker then, whose copies are not placed.
#[test]
fn a_point_at_the_center_of_mass_of_a_deleted_patterns_copy_takes_no_new_placement_of_that_name() {
    for how in ["deleted", "suppressed first", "rolled back first", "of another component"] {
        let mut s = cubes_in_a_row();
        let row = s.doc.find_feature("Row").unwrap().id;
        let (second, third) = (at_gone(&s, "Block", "Part:2"), at_gone(&s, "Block", "Part:3"));
        match how {
            "suppressed first" => {
                run(&mut s, "timeline.suppress", json!({"feature": row, "suppressed": true}));
            }
            "rolled back first" => {
                run(&mut s, "timeline.rollback", json!({"position": 1}));
            }
            _ => {}
        }
        if how == "of another component" {
            run(&mut s, "component.create", json!({"name": "Else", "parent": "root", "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [900, 0, 0], "body_name": "Small"}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            // Before the pattern, which can copy only what is there.
            let small = s.doc.features.iter().find(|f| f.body_names.iter().any(|n| n == "Small")).unwrap().id;
            run(&mut s, "timeline.reorder", json!({"feature": small, "before": row}));
            let params = json!({"components": ["Else"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 200});
            run(&mut s, "timeline.redefine", json!({"feature": row, "command": "solid.pattern.rectangular", "params": params}));
        } else {
            run(&mut s, "timeline.delete", json!({"features": [row]}));
        }
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        let left: &[(&str, &[&str], Option<Vec3>)] = &[("Near", &["Block"], Some(cube_at(0.0))), ("Mid", &[&second], None), ("Far", &[&third], None)];
        assert_weighed(&s, how, left);
        for y in [400, 600] {
            run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, y, 0]}));
        }
        assert!(["Part:2", "Part:3"].iter().all(|name| s.doc.occurrences.iter().any(|o| o.name == *name)), "{how}: placed again");
        assert_weighed(&s, &format!("{how}, placed again"), left);
    }
}

/// #36623: a Combine makes the placement it changes a component of its own. A pattern that copies
/// from that placement goes with its copies, and a point that weighed a body at one of them fails.
#[test]
fn a_point_at_the_center_of_mass_of_a_pattern_copy_fails_once_a_combine_takes_the_patterns_source() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [0, 600, 0]}))["occurrence"].clone();
    run(&mut s, "solid.pattern.rectangular", json!({"occurrences": [[second]], "dir1": [0, 1, 0], "count1": 2, "spacing1": 200, "name": "Row"}));
    weigh_near_and_far(&mut s, "Block", "Block (Part:3)");
    let gone = at_gone(&s, "Block", "Part:3");
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 20, "corner": [-10, 600, 0], "body_name": "Bar", "operation": "new"}));
    run(&mut s, "solid.combine", json!({"target": "Block (Part:2)", "tools": ["Bar"], "operation": "join"}));
    assert!(!s.doc.features.iter().any(|f| f.name == "Row"), "the pattern goes with the placement it copies");
    assert_weighed(&s, "joined", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &[&gone], None)]);
}

/// #36623: a body whose features move to another component is named by that one's placements.
#[test]
fn a_point_at_the_center_of_mass_stays_on_a_body_whose_features_move_to_another_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let block = run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}))["feature"].clone();
    run(&mut s, "component.create", json!({"name": "Other", "parent": "Sub", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Sub", "translate": [0, 200, 0]}));
    weigh_near_and_far(&mut s, "Block", "Block (Sub:2/Part:1)");
    run(&mut s, "component.move_features", json!({"component": "Other", "features": [block]}));
    assert_weighed(&s, "moved", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Sub:2/Other:1)"], Some(cube_at(1.0)))]);
    no_errors(&s);
}

/// #36623: weighing bodies doesn't hold them together. The feature of one of them moves to another
/// component, and the points stay where they are, one in the component it leaves too. A Combine of
/// the two still refuses.
#[test]
fn points_at_the_center_of_mass_let_the_features_of_one_body_move_to_another_component() {
    for joined in [false, true] {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Sub", "grounded": false}));
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        let block = run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}))["feature"].clone();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Peg", "operation": "new"}));
        weigh_together(&mut s, "Own", &["Block", "Peg"]);
        if joined {
            run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Peg"], "operation": "join"}));
        }
        run(&mut s, "component.create", json!({"name": "Other", "parent": "Sub", "grounded": false}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Other:1", "translate": [0, 0, 50], "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "occurrence.copy", json!({"component": "Sub", "translate": [0, 200, 0]}));
        let to_other = json!({"component": "Other", "features": [block]});
        if joined {
            let refused = s.execute("component.move_features", &to_other).unwrap_err().to_string();
            assert!(refused.contains("split between components"), "{refused}");
            continue;
        }
        weigh_together(&mut s, "Far", &["Block (Sub:2/Part:1)", "Peg (Sub:2/Part:1)"]);
        run(&mut s, "component.move_features", to_other);
        // 0 to 60 along X together, as before.
        assert_weighed(
            &s,
            "moved",
            &[
                ("Own", &["Block", "Peg"], Some(Vec3::new(30.0, 10.0, 10.0))),
                ("Far", &["Block (Sub:2/Other:1)", "Peg (Sub:2/Part:1)"], Some(Vec3::new(30.0, 210.0, 10.0))),
            ],
        );
        let own = |name: &str| s.model.state().bodies.iter().find(|b| b.name == name).map(|b| s.doc.model_body_component(b)).unwrap();
        assert_ne!(own("Block"), own("Peg"), "each in a component of its own");
        no_errors(&s);
    }
}

/// A folder of its own for the files of one test.
fn folder(test: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-mass-center-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A design saved at `path`: the 20 mm cube `Block`, in the component `Part` or in none.
fn save_cube(path: &std::path::Path, part: bool) {
    let mut s = crate::session();
    if part {
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    }
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "file.save", json!({"path": path}));
}

/// #36623: a component linked to a design holds the bodies itself or in the design's components.
/// The point stays on them when that changes: by the link's mode, by a part the linked design
/// moved into another, by Break Link and by Extract to File.
#[test]
fn a_point_at_the_center_of_mass_stays_on_the_bodies_of_a_linked_design() {
    let dir = folder("link");
    let file = dir.join("unit.sc");
    save_cube(&file, true);
    let linked = |structure: bool| {
        let mut s = crate::session();
        run(&mut s, "component.insert_design", json!({"path": file, "name": "Unit", "structure": structure}));
        run(&mut s, "occurrence.copy", json!({"component": "Unit", "translate": [0, 200, 0]}));
        weigh_near_and_far(&mut s, "Block", if structure { "Block (Unit:2/Part:1)" } else { "Block (Unit:2)" });
        s
    };
    let stays = |s: &Session, what: &str, far: &str| {
        assert_weighed(s, what, &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &[far], Some(cube_at(1.0)))]);
        no_errors(s);
    };
    let mut s = linked(false);
    run(&mut s, "component.link_mode", json!({"component": "Unit", "structure": true}));
    stays(&s, "its components kept", "Block (Unit:2/Part:1)");
    run(&mut s, "component.link_mode", json!({"component": "Unit", "structure": false}));
    stays(&s, "in one component", "Block (Unit:2)");
    run(&mut s, "component.break_link", json!({"component": "Unit"}));
    assert!(s.doc.links.is_empty() && s.doc.components.iter().any(|c| c.name == "Part"), "the history came in");
    stays(&s, "link broken", "Block (Unit:2/Part:1)");
    run(&mut s, "component.extract", json!({"component": "Unit", "path": dir.join("extracted.sc")}));
    stays(&s, "extracted", "Block (Unit:2)");

    let mut s = linked(true);
    let mut design = crate::session_new(crate::io::read_design(&std::fs::read(&file).unwrap()).unwrap());
    run(&mut design, "component.create", json!({"name": "Holder", "parent": "root", "grounded": false}));
    run(&mut design, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": "Holder"}));
    run(&mut design, "component.rename", json!({"component": "Part", "name": "Arm"}));
    run(&mut design, "file.save", json!({"path": file}));
    run(&mut s, "component.update_links", json!({}));
    stays(&s, "the part moved in its design", "Block (Unit:2/Holder:1/Arm:1)");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #36623: a linked STEP assembly follows its file, in which a part can sit in another
/// subassembly now.
#[test]
fn a_point_at_the_center_of_mass_stays_on_a_part_that_moves_in_a_linked_step_file() {
    let dir = folder("step");
    let file = dir.join("unit.step");
    let export = |held: bool| {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
        run(&mut s, "component.create", json!({"name": "Other", "parent": "root", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Peg"}));
        if held {
            run(&mut s, "component.create", json!({"name": "Holder", "parent": "root", "grounded": false}));
            run(&mut s, "occurrence.reparent", json!({"occurrence": "Part:1", "parent": "Holder"}));
        }
        run(&mut s, "file.export", json!({"path": file}));
    };
    export(false);
    let mut s = crate::session();
    run(&mut s, "file.insert_step", json!({"path": file, "name": "Unit"}));
    run(&mut s, "occurrence.copy", json!({"component": "Unit", "translate": [0, 200, 0]}));
    weigh_near_and_far(&mut s, "Block", "Block (Unit:2/Part:1)");
    export(true);
    run(&mut s, "component.update_links", json!({}));
    assert_weighed(&s, "updated", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Unit:2/Holder:1/Part:1)"], Some(cube_at(1.0)))]);
    no_errors(&s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #36623: a placement can get another component: one placement linked to another design, or a
/// component replaced with a link. The point there weighs the body that stands for its own, and
/// one at another placement stays where it is when that becomes the first or no longer is.
#[test]
fn a_point_at_the_center_of_mass_stays_at_its_placement_when_a_link_changes_what_is_there() {
    let dir = folder("relink");
    let (one, two) = (dir.join("one.sc"), dir.join("two.sc"));
    save_cube(&one, false);
    let mut slab = crate::session();
    run(&mut slab, "solid.box", json!({"length": 40, "width": 20, "height": 20, "body_name": "Slab"}));
    run(&mut slab, "file.save", json!({"path": two}));
    let placement = |s: &Session, name: &str| s.doc.occurrences.iter().find(|o| o.name == name).unwrap().id;
    let mut s = crate::session();
    run(&mut s, "component.insert_design", json!({"path": one, "name": "Unit", "structure": false}));
    run(&mut s, "occurrence.copy", json!({"component": "Unit", "translate": [0, 200, 0]}));
    weigh_near_and_far(&mut s, "Block", "Block (Unit:2)");
    let first = placement(&s, "Unit:1");
    run(&mut s, "component.relink", json!({"component": "Unit", "occurrence": first, "path": two}));
    assert_weighed(&s, "relinked", &[("Near", &["Slab"], Some(Vec3::new(20.0, 10.0, 10.0))), ("Far", &["Block"], Some(cube_at(1.0)))]);
    no_errors(&s);

    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Cube"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.insert_design", json!({"path": one, "name": "Unit", "structure": false}));
    run(&mut s, "occurrence.copy", json!({"component": "Unit", "translate": [0, 200, 0]}));
    weigh_near_and_far(&mut s, "Block", "Block (Unit:2)");
    run(&mut s, "component.replace_with_link", json!({"component": "Part", "with": "Unit"}));
    assert_eq!(placement(&s, "Unit:3"), s.doc.occurrences.first().unwrap().id, "the replaced one is the link's first placement");
    assert_weighed(&s, "replaced", &[("Near", &["Block (Unit:1)"], Some(cube_at(0.0))), ("Far", &["Block (Unit:2)"], Some(cube_at(1.0)))]);
    no_errors(&s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #36623: one component with a slash in its name has every placed body named by its key. The
/// point keeps the name it was given and finds the body by it, before and after.
#[test]
fn a_point_at_the_center_of_mass_finds_its_body_beside_a_name_with_a_slash() {
    let mut s = part_placed_twice();
    weigh_near_and_far(&mut s, "Block", "Block (Part:2)");
    run(&mut s, "component.create", json!({"name": "Nut 1/2", "parent": "root", "grounded": false}));
    let world: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert!(!world.contains(&"Block (Part:2)".to_string()), "named by its key: {world:?}");
    assert_weighed(&s, "beside a slash", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Part:2)"], Some(cube_at(1.0)))]);
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Arm"}));
    run(&mut s, "component.delete", json!({"component": "Nut 1/2"}));
    assert_weighed(&s, "without it", &[("Near", &["Block"], Some(cube_at(0.0))), ("Far", &["Block (Arm:2)"], Some(cube_at(1.0)))]);
    no_errors(&s);
}

/// #36623: two steps can keep the same placed body by two names, one given before a name in the
/// design made the short one unclear and one after. Both follow it, also when a later step used
/// the body up.
#[test]
fn points_at_the_center_of_mass_follow_a_body_they_have_by_two_names() {
    let mut s = part_placed_twice();
    let key = at_gone(&s, "Peg", "Part:2");
    weigh(&mut s, "Near", "Peg (Part:2)");
    run(&mut s, "component.create", json!({"name": "Nut 1/2", "parent": "root", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    weigh(&mut s, "Far", &key);
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Peg"], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = Some(Vec3::new(40.0, 210.0, 10.0));
    assert_weighed(&s, "two names", &[("Near", &["Peg (Part:2)"], at), ("Far", &[&key], at)]);
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Arm"}));
    run(&mut s, "component.delete", json!({"component": "Nut 1/2"}));
    assert_weighed(&s, "renamed", &[("Near", &["Peg (Arm:2)"], at), ("Far", &["Peg (Arm:2)"], at)]);
    no_errors(&s);
}

/// A rename changes the names a construction goes with its bodies by, in the model too: a Move
/// right after it takes along what was built on the renamed body, the center of mass (#36623) and
/// an axis through its cylinder alike.
#[test]
fn construction_on_a_renamed_body_still_moves_with_it() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "construct.point.mass_center", json!({"bodies": ["Pin"], "name": "Balance"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "body.rename", json!({"body": "Pin", "name": "Dowel"}));
    run(&mut s, "solid.move", json!({"bodies": ["Dowel"], "translate": [30, 0, 0]}));
    let check = |s: &Session, what: &str| {
        assert!(near(point(s, "Balance"), Vec3::new(30.0, 0.0, 10.0)), "{what}: {:?}", point(s, "Balance"));
        let (o, d) = axis(s, "PinAxis");
        assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(30.0, 0.0, 0.0)), "{what}: {o:?} {d:?}");
    };
    check(&s, "moved");
    check(&reopened(&s), "reopened");
    no_errors(&s);
}

/// #36623: what is no list of bodies is refused and leaves the design as it was.
#[test]
fn a_point_at_the_center_of_mass_needs_bodies() {
    let mut s = balanced_cubes();
    let before = (*s.doc).clone();
    for params in [
        json!({}),
        json!({"bodies": []}),
        json!({"bodies": null}),
        json!({"bodies": [5]}),
        json!({"bodies": ["A", "Nope"]}),
        json!({"bodies": {"a": 1}}),
    ] {
        let error = s.execute("construct.point.mass_center", &params).expect_err(&params.to_string()).to_string();
        assert!(error.contains("bodies") || error.contains("no body `Nope`"), "{params}: {error}");
        assert_eq!(*s.doc, before, "{params}");
    }
    run(&mut s, "surface.unstitch", json!({"body": "A", "faces": [[10, 10, 20]]}));
    let error = s.execute("construct.point.mass_center", &json!({"bodies": ["A"]})).unwrap_err().to_string();
    assert!(error.contains("`A` is not weighed: it encloses no volume"), "{error}");
}

/// A block `long` (40 mm) × 20 × 10 mm turned 30° about Z, with its three principal axes named
/// `Axis 1` to `Axis 3` (the values of #36623).
fn turned_block() -> Session {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "long", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "long", "width": 20, "height": 10, "body_name": "Block"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut s, "construct.axis.principal", json!({"bodies": ["Block"], "which": "all", "name": "Axis"}));
    s
}

/// `v` turned 30° about Z.
fn turned(v: Vec3) -> Vec3 {
    let (sin, cos) = (0.5, 3.0f64.sqrt() / 2.0);
    Vec3::new(v.x * cos - v.y * sin, v.x * sin + v.y * cos, v.z)
}

/// The three axes are the ones Properties gives, through the same centre of mass.
fn as_properties(s: &mut Session, bodies: Value, names: [&str; 3]) {
    let total = run(s, "component.properties", json!({}))["total"].clone();
    let vector = |v: &Value| serde_json::from_value::<[f64; 3]>(v.clone()).map(Vec3::from).unwrap();
    let center = mass_center(s, bodies);
    assert!(center.dist(vector(&total["center_of_mass"])) < 1e-9);
    for (i, name) in names.into_iter().enumerate() {
        let (origin, dir) = axis(s, name);
        assert!(exactly(origin, center), "{name}: {origin:?} {center:?}");
        assert!(dir.dist(vector(&total["principal_axes"][i])) < 1e-9, "{name}: {dir:?} {}", total["principal_axes"][i]);
    }
}

/// #36623: a 40 × 20 × 10 mm block turned 30° about Z has the moments 41.67, 141.67 and 166.67
/// per unit of mass, (b² + c²) / 12, about its long side, its 20 mm side and Z. The three axes are
/// steps of their own made in one undo step.
#[test]
fn principal_axes_of_a_turned_block_run_along_its_sides() {
    let mut s = turned_block();
    let center = turned(Vec3::new(20.0, 10.0, 5.0));
    for (name, side) in [("Axis 1", turned(Vec3::X)), ("Axis 2", turned(Vec3::Y)), ("Axis 3", Vec3::Z)] {
        let (origin, dir) = axis(&s, name);
        assert!(exactly(origin, center) && exactly(dir, side), "{name}: {origin:?} {dir:?}");
        assert_eq!(step_notes(&s, name), (None, None));
    }
    as_properties(&mut s, json!(["Block"]), ["Axis 1", "Axis 2", "Axis 3"]);
    let features = s.doc.features.len();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((s.doc.features.len(), construction_axes(&s).len()), (features - 3, 0), "one undo takes the three back");
    let reply = run(&mut s, "construct.axis.principal", json!({"bodies": ["Block"], "which": "all"}));
    assert_eq!(reply["features"].as_array().map(Vec::len), Some(3), "{reply}");
    assert_eq!(reply["feature"], reply["features"][0]);
    assert_eq!(reply["warning"], Value::Null, "three different sides: {reply}");
}

/// #36623: longer than 20 mm the block has its smallest moment about its long side, shorter about
/// the 20 mm one: axes 1 and 2 change places as the length passes it, in the reopened design too.
/// What stands on an axis goes with it.
#[test]
fn principal_axes_follow_their_moments_through_an_edit() {
    let mut s = turned_block();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Axis 1"}, "point": {"point": [0, 0, 0]}, "name": "Cap"}));
    assert!(exactly(plane(&s, "Cap").normal(), turned(Vec3::X)));
    let bytes = crate::io::write_design_container(&s.doc).unwrap();
    let mut s = crate::session_new(crate::io::read_design(&bytes).unwrap());
    assert!(exactly(axis(&s, "Axis 1").1, turned(Vec3::X)));
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "15 mm"}));
    assert!(parallel(axis(&s, "Axis 1").1, turned(Vec3::Y)), "{:?}", axis(&s, "Axis 1"));
    assert!(parallel(axis(&s, "Axis 2").1, turned(Vec3::X)), "{:?}", axis(&s, "Axis 2"));
    assert!(exactly(axis(&s, "Axis 1").0, turned(Vec3::new(7.5, 10.0, 5.0))));
    assert!(parallel(plane(&s, "Cap").normal(), turned(Vec3::Y)));
    as_properties(&mut s, json!(["Block"]), ["Axis 1", "Axis 2", "Axis 3"]);
    no_errors(&s);
}

/// #36623: a cylinder 40 mm long and 20 mm across has one axis its shape fixes, axis 1, with half
/// of r² = 50 about it and (3 r² + h²) / 12 = 158.33 about every line across it. Axes 2 and 3
/// take the component's nearest axes, and their steps say so. So does the reply for all three,
/// which has what all of them say (a surface that has no mass) once.
#[test]
fn principal_axes_across_a_cylinder_are_told_to_be_free() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "axis": [0, 0, 1], "base": [5, 6, 7], "body_name": "Rod"}));
    let free = |number: u8| {
        format!(
            "the shape does not fix the direction of principal axis {number}, as its moment of inertia equals another's: it takes the nearest axis of the component"
        )
    };
    let reply = run(&mut s, "construct.axis.principal", json!({"bodies": ["Rod"], "which": "all", "name": "Axis"}));
    assert_eq!(reply["warning"], json!(format!("{}; {}", free(2), free(3))), "{reply}");
    for (name, side) in [("Axis 1", Vec3::Z), ("Axis 2", Vec3::X), ("Axis 3", Vec3::Y)] {
        let (origin, dir) = axis(&s, name);
        assert!(origin.dist(Vec3::new(5.0, 6.0, 27.0)) < 1e-6 && exactly(dir, side), "{name}: {origin:?} {dir:?}");
    }
    assert_eq!(step_notes(&s, "Axis 1"), (None, None));
    for (name, number) in [("Axis 2", 2), ("Axis 3", 3)] {
        let (error, warning) = step_notes(&s, name);
        assert_eq!(error, None);
        assert!(
            warning.as_ref().is_some_and(|w| w.contains(&format!("does not fix the direction of principal axis {number}"))),
            "{name}: {warning:?}"
        );
    }
    as_properties(&mut s, json!(["Rod"]), ["Axis 1", "Axis 2", "Axis 3"]);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [50, 0, 0], "body_name": "Lid", "operation": "new"}));
    run(&mut s, "surface.unstitch", json!({"body": "Lid", "faces": [[52.5, 2.5, 5]]}));
    let reply = run(&mut s, "construct.axis.principal", json!({"bodies": ["Rod", "Lid"], "which": "all"}));
    let said = reply["warning"].as_str().unwrap_or_default();
    assert_eq!(said.matches("`Lid` is not weighed").count(), 1, "{reply}");
    assert!(said.ends_with(&format!("; {}; {}", free(2), free(3))), "{reply}");
}

/// #36623: the axes weigh each body by its density, as Center of Mass does: the cubes 80 mm apart
/// have their smallest moment along the line between them, whatever their materials, and the
/// centre it goes through moves with them. A body left out of the mass no longer counts, which
/// leaves one cube, whose axes are all free.
#[test]
fn principal_axes_weigh_bodies_by_their_materials() {
    let mut s = balanced_cubes();
    run(&mut s, "construct.axis.principal", json!({"bodies": ["A", "B"], "which": 1, "name": "Line"}));
    let line = |s: &Session| axis(s, "Line");
    assert!(exactly(line(&s).0, Vec3::new(50.0, 10.0, 10.0)) && exactly(line(&s).1, Vec3::X), "{:?}", line(&s));
    run(&mut s, "material.assign", json!({"bodies": ["B"], "material": "Dense"}));
    assert!(exactly(line(&s).0, Vec3::new(190.0 / 3.0, 10.0, 10.0)), "{:?}", line(&s));
    // A third block beside B turns the axis by how much it weighs.
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [80, 60, 0], "body_name": "C", "operation": "new"}));
    run(&mut s, "construct.axis.principal", json!({"bodies": ["A", "B", "C"], "which": "all", "name": "Axis"}));
    let light = axis(&s, "Axis 1").1;
    as_properties(&mut s, json!(["A", "B", "C"]), ["Axis 1", "Axis 2", "Axis 3"]);
    run(&mut s, "material.assign", json!({"bodies": ["C"], "material": "Dense"}));
    let dense = axis(&s, "Axis 1").1;
    assert!(dense.dist(light) > 0.01, "{light:?} {dense:?}");
    as_properties(&mut s, json!(["A", "B", "C"]), ["Axis 1", "Axis 2", "Axis 3"]);
    run(&mut s, "body.mass", json!({"body": "B", "include": false}));
    assert!(exactly(line(&s).0, Vec3::new(10.0, 10.0, 10.0)), "{:?}", line(&s));
    assert!(step_notes(&s, "Line").1.is_some_and(|w| w.contains("does not fix the direction")));
    // Nothing left to weigh: the reason, and no axis.
    run(&mut s, "body.mass", json!({"body": "A", "include": false}));
    assert!(step_notes(&s, "Line").0.is_some_and(|e| e.contains("Include in Mass is off for `A`; Include in Mass is off for `B`")));
    assert!(construction_axes(&s).iter().all(|a| a.1 != "Line"));
}

/// #36623: a step is one axis. Editing it can make it another one or turn it round, never three;
/// Reverse direction holds through a rebuild.
#[test]
fn a_principal_axis_is_edited_as_one_axis() {
    let mut s = turned_block();
    let command = "construct.axis.principal";
    let features = s.doc.features.len();
    let edit = |s: &mut Session, params: Value| s.execute("timeline.redefine", &json!({"feature": "Axis 2", "command": command, "params": params}));
    edit(&mut s, json!({"bodies": ["Block"], "which": 3, "reverse": true})).unwrap();
    assert!(exactly(axis(&s, "Axis 2").1, Vec3::ZERO - Vec3::Z), "{:?}", axis(&s, "Axis 2"));
    run(&mut s, "parameters.change", json!({"name": "long", "expression": "50 mm"}));
    assert!(exactly(axis(&s, "Axis 2").1, Vec3::ZERO - Vec3::Z), "{:?}", axis(&s, "Axis 2"));
    let error = edit(&mut s, json!({"bodies": ["Block"], "which": "all"})).unwrap_err().to_string();
    assert!(error.contains("a step is one axis"), "{error}");
    assert_eq!(s.doc.features.len(), features);
    let before = (*s.doc).clone();
    for params in [
        json!({"bodies": ["Block"]}),
        json!({"bodies": ["Block"], "which": 0}),
        json!({"bodies": ["Block"], "which": 4}),
        json!({"bodies": ["Block"], "which": "long"}),
        json!({"bodies": [], "which": 1}),
        json!({"bodies": ["Nope"], "which": 1}),
    ] {
        assert!(s.execute(command, &params).is_err(), "{params}");
        assert_eq!(*s.doc, before, "{params}");
    }
    // A number no command writes, from a damaged design, is a failed step with a reason.
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        if let solidcraft_doc::FeatureKind::ConstructionAxis { def: solidcraft_doc::construct::AxisDef::Principal { number, .. }, .. } = &mut f.kind {
            *number = 9;
        }
    }
    let s = crate::session_new(doc);
    assert!(step_notes(&s, "Axis 1").0.is_some_and(|e| e.contains("no principal axis 9")));
}

/// #36623: an axis follows the renames of a further placement's body in the design, and the body
/// it was joined into, as the point at the center of mass does.
#[test]
fn a_principal_axis_keeps_a_renamed_and_joined_placement_when_reopened() {
    let mut s = part_placed_twice();
    run(&mut s, "construct.axis.principal", json!({"bodies": ["Peg (Part:2)"], "which": 1, "name": "Spin"}));
    let check = |s: &Session, what: &str| {
        let (o, d) = axis(s, "Spin");
        assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(0.0, 210.0, 10.0)), "{what}: {o:?} {d:?}");
    };
    check(&s, "made");
    run(&mut s, "body.rename", json!({"body": "Peg", "name": "Stud"}));
    run(&mut s, "component.rename", json!({"component": "Part", "name": "Arm"}));
    let back = reopened(&s);
    assert_eq!(step_notes(&back, "Spin"), (None, None));
    check(&back, "renamed, reopened");
    run(&mut s, "timeline.rollback", json!({"position": 2}));
    run(&mut s, "component.activate", json!({"component": "Arm"}));
    run(&mut s, "solid.combine", json!({"target": "Block", "tools": ["Stud"], "operation": "join"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "timeline.rollback", json!({"position": "end"}));
    let (error, warning) = step_notes(&s, "Spin");
    assert_eq!(error, None);
    assert!(warning.as_ref().is_some_and(|w| w.contains("`Stud (Arm:2)` is part of `Block (Arm:2)` now")), "{warning:?}");
    check(&s, "joined");
    // A slash in another name has every placed body named by its key, `Stud` too.
    run(&mut s, "component.create", json!({"name": "Nut 1/2", "parent": "root", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    for (s, what) in [(&s, "beside a slash"), (&reopened(&s), "beside a slash, reopened")] {
        assert_eq!(step_notes(s, "Spin").0, None, "{what}");
        check(s, what);
    }
}

/// #36623: a Move of bodies takes a principal axis along where they are weighed. In `Part`, whose
/// second placement is a quarter turn about Z at (200, 0, 0), `Block` and `Peg` turn a quarter
/// about Y: x, y, z goes to z, y, -x, so their long sides stand along -Z at either placement.
#[test]
fn a_principal_axis_goes_with_its_body_at_its_placement() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 20, "corner": [20, 0, 0], "body_name": "Peg", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [200, 0, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": [200, 0, 0]}));
    for (name, bodies) in [("Near", json!(["Peg"])), ("Far", json!(["Peg (Part:2)"])), ("Two", json!(["Block (Part:2)", "Peg (Part:2)"]))] {
        run(&mut s, "construct.axis.principal", json!({"bodies": bodies, "which": 1, "name": name}));
    }
    let check = |s: &Session, what: &str, wanted: [(&str, Vec3, Vec3); 3]| {
        for (s, what) in [(s, what.to_string()), (&reopened(s), format!("{what}, reopened"))] {
            for (name, at, along) in wanted {
                let (o, d) = axis(s, name);
                assert!(exactly(o, at) && exactly(d, along), "{what}: {name} {o:?} {d:?}, not {at:?} {along:?}");
            }
            no_errors(s);
        }
    };
    // 20 to 60 along the part's X, and 0 to 60 for the two together.
    let made = [
        ("Near", Vec3::new(40.0, 10.0, 10.0), Vec3::X),
        ("Far", Vec3::new(190.0, 40.0, 10.0), Vec3::Y),
        ("Two", Vec3::new(190.0, 30.0, 10.0), Vec3::Y),
    ];
    check(&s, "made", made);
    run(&mut s, "component.activate", json!({"component": "Part"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block", "Peg"], "axis": [0, 1, 0], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let down = Vec3::ZERO - Vec3::Z;
    let moved =
        [("Near", Vec3::new(10.0, 10.0, -40.0), down), ("Far", Vec3::new(190.0, 10.0, -40.0), down), ("Two", Vec3::new(190.0, 10.0, -30.0), down)];
    check(&s, "moved", moved);
    let measured = mass_center(&mut s, json!(["Peg (Part:2)"]));
    assert!(exactly(axis(&s, "Far").0, measured), "{measured:?}");
}

/// `Block` with the sides `size` around the origin of `Part`, which is placed at the origin and a
/// quarter turn about Z at `at`, with the principal axes `Axis 1` to `Axis 3` of the two bodies
/// together, and `Back`, the first of them reversed.
fn two_blocks_a_quarter_turn_apart(size: [f64; 3], at: [f64; 3]) -> Session {
    let mut s = crate::session();
    let [length, width, height] = size;
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let corner = size.map(|side| -side / 2.0);
    run(&mut s, "solid.box", json!({"length": length, "width": width, "height": height, "corner": corner, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": at}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": at}));
    let both = json!(["Block", "Block (Part:2)"]);
    run(&mut s, "construct.axis.principal", json!({"bodies": both, "which": "all", "name": "Axis"}));
    run(&mut s, "construct.axis.principal", json!({"bodies": both, "which": 1, "reverse": true, "name": "Back"}));
    s
}

/// #36623: one Move takes the bodies of two placements turned apart two ways, so the axes of both
/// together are found again from where each of them is then, as Properties finds them.
///
/// Two 20 mm cubes have axis 1 along the line between their centers, and the two across it free,
/// which the Move says. Two 60 × 10 × 10 mm bars crossed 10 mm above each other have the moments
/// 16.67 + 308.33 + 2 · 25 = 375 about X and Y, per unit of a bar's mass, and 616.67 about Z:
/// axis 1 is free. Once both stand along Z it is Z, with 2 · 16.67 against 666.67.
#[test]
fn principal_axes_of_placements_that_a_move_takes_apart_are_found_again() {
    let names = ["Axis 1", "Axis 2", "Axis 3"];
    let check = |s: &mut Session, what: &str, at: Vec3, along: Vec3| {
        as_properties(s, json!(["Block", "Block (Part:2)"]), names);
        let along = along.normalized().unwrap();
        for (s, what) in [(&*s, what.to_string()), (&reopened(s), format!("{what}, reopened"))] {
            for (name, along) in [("Axis 1", along), ("Back", Vec3::ZERO - along)] {
                let (o, d) = axis(s, name);
                assert!(exactly(o, at) && exactly(d, along), "{what}: {name} {o:?} {d:?}, not {at:?} {along:?}");
            }
            no_errors(s);
        }
    };
    let move_block = |s: &mut Session, params: Value| {
        run(s, "component.activate", json!({"component": "Part"}));
        run(s, "solid.move", params);
        run(s, "component.activate", json!({"component": "root"}));
    };
    let mut s = two_blocks_a_quarter_turn_apart([20.0; 3], [100.0, 0.0, 0.0]);
    check(&mut s, "cubes", Vec3::new(50.0, 0.0, 0.0), Vec3::X);
    // 30 mm along the part's Y: to (0, 30, 0), and to (70, 0, 0) where the part is turned.
    move_block(&mut s, json!({"bodies": ["Block"], "translate": [0, 30, 0], "name": "Shift"}));
    check(&mut s, "cubes moved", Vec3::new(35.0, 15.0, 0.0), Vec3::new(70.0, -30.0, 0.0));
    let said = step_notes(&s, "Shift").1.unwrap_or_default();
    for (name, number) in [("Axis 2", 2), ("Axis 3", 3)] {
        assert!(said.contains(&format!("`{name}`: the shape does not fix the direction of principal axis {number}")), "{said}");
    }
    assert!(!said.contains("`Axis 1`") && !said.contains("`Back`"), "{said}");
    // The placement turned on about its cube as that was before the Move: only the Move sees it.
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:2", "axis": [0, 0, 1], "angle": "90 deg", "origin": [100, 0, 0]}));
    check(&mut s, "placement turned", Vec3::new(50.0, 0.0, 0.0), Vec3::new(100.0, -60.0, 0.0));

    let mut s = two_blocks_a_quarter_turn_apart([60.0, 10.0, 10.0], [0.0, 0.0, 10.0]);
    check(&mut s, "bars", Vec3::new(0.0, 0.0, 5.0), Vec3::X);
    move_block(&mut s, json!({"bodies": ["Block"], "axis": [0, 1, 0], "angle": "90 deg"}));
    check(&mut s, "bars upright", Vec3::new(0.0, 0.0, 5.0), Vec3::Z);

    // Turned by an angle that brings no two moments together: as Properties has them.
    let mut s = two_blocks_a_quarter_turn_apart([60.0, 20.0, 10.0], [40.0, 15.0, 10.0]);
    move_block(&mut s, json!({"bodies": ["Block"], "translate": [5, 0, 0], "axis": [0, 1, 0], "angle": "35 deg"}));
    as_properties(&mut s, json!(["Block", "Block (Part:2)"]), names);
    assert_eq!(names.map(|name| step_notes(&s, name)), names.map(|_| (None, None)));
    no_errors(&s);
}

/// #36623: axes made in a turned component are those of the body in that component's frame and
/// go with each placement: the free ones of a cylinder take the component's axes, not the world's.
#[test]
fn principal_axes_in_a_turned_component_take_its_axes() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 40, "axis": [0, 0, 1], "base": [0, 0, 0], "body_name": "Rod"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"}));
    run(&mut s, "construct.axis.principal", json!({"bodies": ["Rod"], "which": 2, "name": "Across"}));
    let own = s.model.state().construct.iter().find(|c| c.name == "Across").map(|c| c.geom.clone()).unwrap();
    assert!(matches!(own, solidcraft_doc::construct::ConstructGeom::Axis { dir, .. } if exactly(dir, Vec3::X)), "{own:?}");
    assert!(exactly(axis(&s, "Across").1, turned(Vec3::X)), "{:?}", axis(&s, "Across"));
    no_errors(&s);
}

#[test]
fn point_through_three_planes() {
    let mut s = part();
    run(
        &mut s,
        "construct.point.three_planes",
        json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}, "name": "P"}),
    );
    assert!(near(point(&s, "P"), Vec3::new(40.0, 30.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_the_centre_of_a_circle_sphere_or_torus() {
    let mut s = part();
    run(&mut s, "construct.point.center", json!({"of": {"edge": [65, 0, 10]}, "name": "C"}));
    assert!(near(point(&s, "C"), Vec3::new(60.0, 0.0, 10.0)), "{:?}", point(&s, "C"));
    run(&mut s, "construct.point.center", json!({"of": {"face": [5, 0, 60]}, "name": "S"}));
    assert!(near(point(&s, "S"), Vec3::new(0.0, 0.0, 60.0)), "{:?}", point(&s, "S"));
    run(&mut s, "construct.point.center", json!({"of": {"face": [12, 60, 0]}, "name": "T"}));
    assert!(near(point(&s, "T"), Vec3::new(0.0, 60.0, 0.0)), "{:?}", point(&s, "T"));
}

/// The two points are `a` and `b`, in either order.
fn assert_two_sides(points: [Vec3; 2], a: Vec3, b: Vec3) {
    let [p, q] = points;
    assert!(near(p, a) && near(q, b) || near(p, b) && near(q, a), "{p:?} and {q:?}, not {a:?} and {b:?}");
}

/// #33741: a circular edge whose axis is parallel to the plane crosses it itself, at two points.
/// `other_side` takes the other one, and the choice holds when the model changes or is reopened.
#[test]
fn point_where_a_round_edge_crosses_a_plane() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "23 mm"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": "r", "height": 20, "body_name": "Cyl"}));
    let top = json!({"edge": [23, 0, 20]});
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "YZ", "name": "P"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "YZ", "other_side": true, "name": "Q"}));
    assert_two_sides([point(&s, "P"), point(&s, "Q")], Vec3::new(0.0, 23.0, 20.0), Vec3::new(0.0, -23.0, 20.0));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XZ", "name": "R"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XZ", "other_side": true, "name": "S"}));
    assert_two_sides([point(&s, "R"), point(&s, "S")], Vec3::new(23.0, 0.0, 20.0), Vec3::new(-23.0, 0.0, 20.0));

    // A bigger cylinder keeps each point on its side, and so does the saved design.
    let sides = |s: &Session| ["P", "Q", "R", "S"].map(|name| point(s, name));
    let before = sides(&s);
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "30 mm"}));
    for (now, then) in sides(&s).into_iter().zip(before) {
        assert!(near(now, Vec3::new(then.x * 30.0 / 23.0, then.y * 30.0 / 23.0, 20.0)), "{then:?} went to {now:?}");
    }
    let json = s.doc.to_json();
    assert_eq!(json.matches("\"other_side\"").count(), 2, "saved only where it is chosen");
    let saved = solidcraft_doc::Document::from_json(&json).unwrap();
    assert_eq!(saved.to_json(), json);

    // Touching the plane is one point, with or without `other_side`; missing it says so.
    let x = |at: f64| json!({"plane": {"origin": [at, 0, 0], "normal": [1, 0, 0]}});
    let top = json!({"edge": [30, 0, 20]});
    for (name, other) in [("T", false), ("U", true)] {
        run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": x(30.0), "other_side": other, "name": name}));
        assert!(near(point(&s, name), Vec3::new(30.0, 0.0, 20.0)), "{:?}", point(&s, name));
    }
    let missed = s.execute("construct.point.edge_plane", &json!({"edge": top, "plane": x(40.0)})).unwrap_err().to_string();
    assert!(missed.contains("does not cross the plane"), "{missed}");
    // A plane the axis does meet still takes the axis's point, and a straight edge stays refused.
    run(&mut s, "construct.point.edge_plane", json!({"edge": top, "plane": "XY", "name": "A"}));
    assert!(near(point(&s, "A"), Vec3::ZERO), "{:?}", point(&s, "A"));
    let mut s = part();
    let straight = s.execute("construct.point.edge_plane", &json!({"edge": {"edge": [20, 0, 0]}, "plane": "XZ"})).unwrap_err().to_string();
    assert!(straight.contains("parallel") || straight.contains("in the plane"), "{straight}");
}

/// In a moved component YZ is the component's own plane: the check for a second point reads the
/// picks where the point is made, so it agrees with the points, whichever component is active.
#[test]
fn point_where_a_round_edge_crosses_a_plane_in_a_moved_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"base": [100, 0, 0], "radius": 23, "height": 20}));
    let part = s.active_component;
    let picks = json!({"edge": {"edge": [123, 0, 20]}, "plane": "YZ"});
    run(&mut s, "construct.point.edge_plane", json!({"edge": picks["edge"], "plane": "YZ", "name": "P"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": picks["edge"], "plane": "YZ", "other_side": true, "name": "Q"}));
    assert_two_sides([point(&s, "P"), point(&s, "Q")], Vec3::new(100.0, 23.0, 20.0), Vec3::new(100.0, -23.0, 20.0));
    let twice = |s: &Session, component: u64| crate::cmd::point_has_other_side(s, &picks, component);
    assert!(twice(&s, part), "made in the component");
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(twice(&s, part), "edited from the root");
    assert!(!twice(&s, 0), "the root's YZ is 100 mm away");
}

/// An arc edge that crosses the plane once gives that point (#33741).
#[test]
fn point_where_an_arc_edge_crosses_a_plane_once() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 5}));
    let middle = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let x = json!({"plane": {"origin": [2, 0, 0], "normal": [1, 0, 0]}});
    run(&mut s, "construct.point.edge_plane", json!({"edge": {"edge": [middle, middle, 20]}, "plane": x, "name": "P"}));
    // On the round about (5, 5): 3 mm left of its centre, so 4 mm in front of it.
    assert!(near(point(&s, "P"), Vec3::new(2.0, 1.0, 20.0)), "{:?}", point(&s, "P"));
}

#[test]
fn point_at_edge_and_plane() {
    let mut s = part();
    run(
        &mut s,
        "construct.point.edge_plane",
        json!({"edge": {"edge": [20, 0, 0]}, "plane": {"plane": {"origin": [12, 0, 0], "normal": [1, 0, 0]}}, "name": "P"}),
    );
    assert!(near(point(&s, "P"), Vec3::new(12.0, 0.0, 0.0)), "{:?}", point(&s, "P"));
}

/// #25365: a sketch curve that crosses the plane once gives the point where it does.
#[test]
fn point_where_a_sketch_curve_crosses_a_plane() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 8], [20, -3], [30, 5]]}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 0], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    let x = |at: f64| json!({"plane": {"origin": [at, 0, 0], "normal": [1, 0, 0]}});
    let sketch = s.doc.features.first().unwrap().id;
    let curve = |id: &str| json!({"sketch": sketch, "curve": id});
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("s1"), "plane": x(15.0), "name": "P"}));
    let p = point(&s, "P");
    // The spline is the cubic Bézier of its four poles; x runs evenly along it, so x = 15 is
    // half way, where y is (0 + 3·8 + 3·(-3) + 5) / 8.
    assert!(near(p, Vec3::new(15.0, 2.5, 0.0)), "{p:?}");
    let refused = |s: &mut Session, edge: Value, plane: Value| {
        s.execute("construct.point.edge_plane", &json!({"edge": edge, "plane": plane})).map_or_else(|e| e.to_string(), |v| v.to_string())
    };
    // A circle crosses the plane at two points: one, or with `other_side` the other (#33741).
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(50.0), "name": "C"}));
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(50.0), "other_side": true, "name": "D"}));
    assert_two_sides([point(&s, "C"), point(&s, "D")], Vec3::new(50.0, 5.0, 0.0), Vec3::new(50.0, -5.0, 0.0));
    let none = refused(&mut s, curve("s1"), x(100.0));
    assert!(none.contains("does not cross"), "{none}");
    // Two of three crossings close together are still counted.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.spline.control_point", json!({"points": [[0, -2.925], [10, 8.25], [20, -18.7416666666667], [30, 16.1]]}));
    run(&mut s, "sketch.finish", json!({}));
    let second = s.doc.features.last().unwrap().id;
    let thrice = refused(&mut s, json!({"sketch": second, "curve": "s1"}), json!({"plane": {"origin": [0, 0, 0], "normal": [0, 1, 0]}}));
    assert!(thrice.contains("more than twice"), "{thrice}");
    // A circle touching the plane meets it at one point.
    run(&mut s, "construct.point.edge_plane", json!({"edge": curve("c1"), "plane": x(55.0), "name": "T"}));
    assert!(near(point(&s, "T"), Vec3::new(55.0, 0.0, 0.0)), "{:?}", point(&s, "T"));
}

#[test]
fn point_along_a_path() {
    let mut s = part();
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.25, "name": "P"}));
    let p = point(&s, "P");
    assert!(near(p, Vec3::new(10.0, 0.0, 0.0)) || near(p, Vec3::new(30.0, 0.0, 0.0)), "{p:?}");
    // On an arc it is the arc's own point by arc length, to rounding: a third of a quarter turn
    // of radius 10 is 30° round. A t past either end is refused, not moved onto it.
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Round"}));
    let arc = run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [10, 0], "end": [0, 10]}))["created"]["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": "Round", "curve": arc});
    run(&mut s, "construct.point.along_path", json!({"path": path, "t": "1/3", "name": "Third"}));
    let third = point(&s, "Third");
    let want = Vec3::new(10.0 * (std::f64::consts::PI / 6.0).det_cos(), 5.0, 0.0);
    assert!(third.dist(want) < 1e-12, "{third:?} is {:e} off", third.dist(want));
    for t in [json!(1.5), json!(-0.25), json!("2")] {
        let e = s.execute("construct.point.along_path", &json!({"path": path, "t": t})).unwrap_err();
        assert!(e.to_string().contains("0 (its start) to 1 (its end)"), "t {t}: {e}");
        assert!(s.execute("construct.plane.along_path", &json!({"path": path, "t": t})).is_err(), "plane at t {t}");
    }
}

#[test]
fn midplane_between_parallel_and_meeting_faces() {
    let mut s = part();
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"face": [20, 15, 20]}, "name": "M"}));
    let m = plane(&s, "M");
    assert!(parallel(m.normal(), Vec3::Z) && on_plane(&m, Vec3::new(5.0, 5.0, 10.0)), "{m:?}");
    // Two sides meeting at the corner (40, 30): the diagonal plane through it.
    run(&mut s, "construct.plane.midplane", json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "name": "Q"}));
    let q = plane(&s, "Q");
    assert!(on_plane(&q, Vec3::new(40.0, 30.0, 0.0)) && on_plane(&q, Vec3::new(41.0, 31.0, 5.0)), "{q:?}");
}

/// #36621: planes that meet have two bisectors. XY and a plane 60° to it: the usual midplane halves
/// the 60°, the other one the 120°. Both hold the line the planes meet along, and the choice
/// follows the angle, survives saving, and is refused where the planes are parallel.
#[test]
fn midplane_can_take_the_other_bisector_of_planes_that_meet() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "60 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "X", "angle": "tilt", "name": "Slope"}));
    let slope = plane(&s, "Slope").normal();
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": "Slope", "name": "Near"}));
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": "Slope", "other_bisector": true, "name": "Far"}));
    let to_xy = |s: &Session, name: &str| {
        let m = plane(s, name);
        assert!(on_plane(&m, Vec3::ZERO) && on_plane(&m, Vec3::new(25.0, 0.0, 0.0)), "{name} holds the X axis: {m:?}");
        m.normal().dot(Vec3::Z).abs().clamp(0.0, 1.0).det_acos().to_degrees()
    };
    assert!((slope.dot(Vec3::Z).abs() - 0.5).abs() < 1e-9, "60° apart: {slope:?}");
    assert!((to_xy(&s, "Near") - 30.0).abs() < 1e-6 && (to_xy(&s, "Far") - 60.0).abs() < 1e-6);
    assert!(parallel(plane(&s, "Near").x, Vec3::X) && plane(&s, "Near").normal().dot(plane(&s, "Far").normal()).abs() < 1e-9);

    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "40 deg"}));
    assert!((to_xy(&s, "Near") - 20.0).abs() < 1e-6 && (to_xy(&s, "Far") - 70.0).abs() < 1e-6);
    let opened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    assert_eq!(opened.find_feature("Far").unwrap().kind, s.doc.find_feature("Far").unwrap().kind, "saved with the feature");
    assert!(!serde_json::to_string(&opened.find_feature("Near").unwrap().kind).unwrap().contains("other_bisector"), "the usual one, not written");

    let before = s.doc.to_json();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"}));
    let error = s.execute("construct.plane.midplane", &json!({"a": "XY", "b": "Shelf", "other_bisector": true})).unwrap_err().to_string();
    assert!(error.contains("only one midplane"), "{error}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before, "the refusal left nothing behind");
}

#[test]
fn plane_through_two_edges() {
    let mut s = part();
    run(&mut s, "construct.plane.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [20, 30, 20]}, "name": "E"}));
    let e = plane(&s, "E");
    // The front-bottom and back-top edges: the slanted plane through both.
    assert!(on_plane(&e, Vec3::new(5.0, 0.0, 0.0)) && on_plane(&e, Vec3::new(5.0, 30.0, 20.0)), "{e:?}");
    assert!(s.execute("construct.plane.two_edges", &json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 20]}})).is_err(), "skew");
}

#[test]
fn plane_through_three_points() {
    let mut s = part();
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 0]}, "name": "T"}),
    );
    let t = plane(&s, "T");
    assert!(on_plane(&t, Vec3::new(0.0, 0.0, 20.0)) && on_plane(&t, Vec3::new(40.0, 30.0, 0.0)) && on_plane(&t, Vec3::new(0.0, 30.0, 0.0)), "{t:?}");
}

#[test]
fn plane_tangent_to_an_extruded_circle() {
    // Refs #3674: use the reported sketch + extrude path, rather than a cylinder primitive.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": "25.4 in", "operation": "new"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"body": "Body1", "face": [10, 0, 300]}, "name": "Tangent"}));
    let t = plane(&s, "Tangent");
    // The radius-10 circle extruded along Z has tangent plane x = 10 at this pick.
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(10.0, 0.0, 300.0)), "{t:?}");
    assert!(on_plane(&t, Vec3::new(10.0, 5.0, 400.0)), "{t:?}");
}

#[test]
fn plane_tangent_to_a_cylinder() {
    let mut s = part();
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(65.0, 3.0, 9.0)), "{t:?}");
    // And to the sphere, where the pick lies over it.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 0, 65]}, "name": "U"}));
    let u = plane(&s, "U");
    assert!(parallel(u.normal(), Vec3::Z) && on_plane(&u, Vec3::new(3.0, 3.0, 65.0)), "{u:?}");
}

/// Both halves of a split keep the cut face under one name, so a pick on it is on two bodies'
/// faces, on one plane: the tangent plane is that plane, x = 10 (#31138). It was refused, saying
/// the face "no longer exists as it was picked", though it was picked a moment before.
#[test]
fn plane_tangent_to_the_cut_face_of_a_split() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 17.5, 5.5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::X) && on_plane(&t, Vec3::new(10.0, 3.0, 2.0)) && on_plane(&t, Vec3::new(10.0, 30.0, 9.0)), "{t:?}");
    // With a point on it too (#26900).
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [10, 17.5, 5.5]}, "point": {"point": [10, 30, 9]}, "name": "P"}));
    let t = plane(&s, "P");
    assert!(parallel(t.normal(), Vec3::X) && near(t.origin, Vec3::new(10.0, 30.0, 9.0)), "{t:?}");
}

/// A box 30 x `W` x 10, `W` = 40, split at x = 10: both halves have side faces `F1:-y` and
/// `F1:+y`. The halves' names: the one from x = 0 to 10, then the one from 10 to 30.
fn split_with_a_width() -> (Session, [String; 2]) {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40"}));
    run(&mut s, "solid.box", json!({"length": 30, "width": "W", "height": 10, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    let state = s.model.state();
    let of = |volume: f64| state.bodies.iter().find(|b| (b.measure().unwrap().volume - volume).abs() < 1e-6).unwrap().name.clone();
    let halves = [of(4000.0), of(8000.0)];
    drop(state);
    (s, halves)
}

/// #33219: a midplane between the side faces of one half of a split body was lost when a parameter
/// moved a face, because both halves' faces have the same name. The plane is at half the width for
/// either half, also when the pick gives no body, or gives the half that is not at the point.
#[test]
fn a_midplane_on_a_split_body_follows_its_width() {
    let (mut s, [near_half, far_half]) = split_with_a_width();
    let picks = [
        (5, Some(&near_half), &near_half),
        (20, Some(&far_half), &far_half),
        (5, None, &near_half),
        (20, None, &far_half),
        (5, Some(&far_half), &near_half),
    ];
    for (i, (x, given, _)) in picks.iter().enumerate() {
        let pick = |y: i32| match given {
            Some(body) => json!({"body": body, "face": [x, y, 5]}),
            None => json!({"face": [x, y, 5]}),
        };
        run(&mut s, "construct.plane.midplane", json!({"a": pick(0), "b": pick(40), "name": format!("M{i}")}));
    }
    // Each pick is saved with the half it lies on.
    for (i, (_, _, held)) in picks.iter().enumerate() {
        let name = format!("M{i}");
        let feature = s.doc.features.iter().find(|f| f.name == name).unwrap();
        let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Midplane { a, b, .. } } = &feature.kind else {
            panic!("{name}: a midplane")
        };
        for side in [a, b] {
            assert!(
                matches!(&**side, solidcraft_doc::construct::GeoRef::Face { body: Some(on), name: Some(_), .. } if *on == **held),
                "{name}: {side:?}"
            );
        }
    }
    for width in [50.0, 30.0, 40.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": width.to_string()}));
        for i in 0..picks.len() {
            let m = plane(&s, &format!("M{i}"));
            assert!(parallel(m.normal(), Vec3::Y) && on_plane(&m, Vec3::new(3.0, width / 2.0, 7.0)), "width {width}, M{i}: {m:?}");
        }
    }
}

/// #33219: a design saved before the half was kept has only the face's name and the point. Both
/// halves' side faces lie on one plane and face the same way, so the plane read from them follows
/// the width. The cut faces face each other: a plane read from one is still refused, not guessed.
#[test]
fn a_plane_saved_without_its_half_follows_the_width() {
    let (mut s, [near_half, _]) = split_with_a_width();
    let side = |y: i32| json!({"body": near_half, "face": [5, y, 5]});
    run(&mut s, "construct.plane.midplane", json!({"a": side(0), "b": side(40), "name": "M"}));
    run(&mut s, "construct.plane.tangent", json!({"face": side(40), "name": "T"}));
    let cut = json!({"body": near_half, "face": [10, 20, 5]});
    run(&mut s, "construct.plane.midplane", json!({"a": cut, "b": {"body": near_half, "face": [0, 20, 5]}, "name": "Cut"}));
    let mut doc: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    fn forget_bodies(v: &mut Value) -> usize {
        match v {
            Value::Object(o) => {
                let held = o.get("type") == Some(&json!("face")) && o.remove("body").is_some();
                usize::from(held) + o.values_mut().map(forget_bodies).sum::<usize>()
            }
            Value::Array(a) => a.iter_mut().map(forget_bodies).sum(),
            _ => 0,
        }
    }
    assert_eq!(forget_bodies(&mut doc), 4, "both sides of M, T and the cut face");
    let mut old = crate::session();
    old.doc = solidcraft_doc::Document::from_json(&doc.to_string()).unwrap().into();
    old.refresh();
    run(&mut old, "parameters.change", json!({"name": "W", "expression": "50"}));
    let m = plane(&old, "M");
    assert!(parallel(m.normal(), Vec3::Y) && on_plane(&m, Vec3::new(3.0, 25.0, 7.0)), "{m:?}");
    let t = plane(&old, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(3.0, 50.0, 7.0)), "{t:?}");
    assert!(construction_planes(&old).iter().all(|p| p.1 != "Cut"), "a cut face is not guessed");
}

/// #26900: an `at` the command cannot read is refused, not dropped. `at` takes a point in
/// space today, and reading it with `and_then(vec3)` made anything else — a `{"construct_point":
/// "P"}` reference, a name, two numbers — mean "no `at`", so the plane was built at the face's
/// own pick and nothing said why. The entry points disagreed about it: MCP's `call_command` and
/// `batch` check the contract whatever the level, so only `execute`, the CLI and a direct engine
/// call reached that fallback. Checking is off by default, so the handler refuses them itself.
/// Taking a reference there is this issue's next part.
#[test]
fn a_tangent_plane_refuses_an_at_it_cannot_read() {
    let mut s = part();
    // The handler's own refusal, not the contract's: nothing checks this session's parameters.
    assert_eq!(s.param_check, solidcraft_engine::schema::ParamCheck::Off);
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [65, 0, 10]}, "t": 0, "name": "P"}));
    let count = construction_planes(&s).len();
    for (p, why) in [
        (json!({"face": {"face": [65, 0, 5]}, "at": {"construct_point": "P"}}), "a construction point"),
        (json!({"face": {"face": [65, 0, 5]}, "at": "P"}), "a name"),
        (json!({"face": {"face": [65, 0, 5]}, "at": [65, 0]}), "two numbers"),
    ] {
        let e = s.execute("construct.plane.tangent", &p).err().map(|e| e.to_string());
        let e = e.unwrap_or_else(|| panic!("{why} should be refused"));
        assert!(e.contains("`at` must be a point"), "{why}: {e}");
    }
    assert_eq!(construction_planes(&s).len(), count, "a refused `at` adds no plane");
    // Left out or null still means "where the face was picked", so the plane touches there: on a
    // cylinder every `at` up one ruling gives the same plane, so pin the foot, not a point on it.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "at": null, "name": "T"}));
    assert!(near(plane(&s, "T").origin, Vec3::new(65.0, 0.0, 5.0)), "a null `at` falls back to the pick: {:?}", plane(&s, "T"));
    // `{x, y, z}` is a point too, and touches the side at that height.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [65, 0, 5]}, "at": {"x": 65, "y": 0, "z": 9}, "name": "O"}));
    assert!(near(plane(&s, "O").origin, Vec3::new(65.0, 0.0, 9.0)), "an x/y/z `at`: {:?}", plane(&s, "O"));
}

/// #8822: with a reference plane or planar face, the plane touches where the face turns towards
/// the reference (parallel to it, on the side of the pick), turned by an angle about the axis,
/// and follows the reference when it moves.
#[test]
fn plane_tangent_lined_up_with_a_reference() {
    let mut s = part();
    // Picked 60° round the cylinder (axis Z through (60, 0)); the XZ plane faces ±Y.
    let pick = json!([62.5, 4.330127, 5]);
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(60.0, 5.0, 9.0)), "{t:?}");
    // Turned 30° about the axis: still on the pick's side.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "angle": "30 deg", "name": "A"}));
    let a = plane(&s, "A");
    let d = Vec3::new(-0.5, 3f64.sqrt() / 2.0, 0.0);
    assert!(parallel(a.normal(), d) && on_plane(&a, Vec3::new(60.0, 0.0, 2.0) + d * 5.0), "{a:?}");
    // A planar face of the box (x = 40, facing X) as the reference.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"face": [40, 15, 10]}, "name": "F"}));
    let f = plane(&s, "F");
    assert!(parallel(f.normal(), Vec3::X) && on_plane(&f, Vec3::new(65.0, 1.0, 1.0)), "{f:?}");
    // The torus (axis Z through (0, 60)): on its outer equator.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 72, 0]}, "reference": {"plane": "XZ"}, "name": "R"}));
    let r = plane(&s, "R");
    assert!(parallel(r.normal(), Vec3::Y) && on_plane(&r, Vec3::new(3.0, 72.0, 1.0)), "{r:?}");
    // The sphere (centre (0, 0, 60)), picked below its middle: under it, parallel to XY.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [3, 0, 56]}, "reference": {"plane": "XY"}, "name": "U"}));
    let u = plane(&s, "U");
    assert!(parallel(u.normal(), Vec3::Z) && on_plane(&u, Vec3::new(1.0, 1.0, 55.0)), "{u:?}");

    // A reference built on a parameter: the tangent plane follows it.
    run(&mut s, "parameters.add", json!({"name": "turn", "expression": "0 deg"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Z", "angle": "turn", "name": "Ref"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": pick}, "reference": {"plane": "Ref"}, "name": "M"}));
    assert!(on_plane(&plane(&s, "M"), Vec3::new(60.0, 5.0, 1.0)));
    run(&mut s, "parameters.change", json!({"name": "turn", "expression": "-90 deg"}));
    let m = plane(&s, "M");
    assert!(parallel(m.normal(), Vec3::X) && on_plane(&m, Vec3::new(65.0, 2.0, 1.0)), "{m:?}");

    // What has no answer is refused and adds nothing.
    let count = construction_planes(&s).len();
    for (p, why) in [
        (json!({"face": {"face": pick}, "reference": {"plane": "XY"}}), "a reference square to the axis"),
        (json!({"face": {"face": [3, 0, 56]}, "reference": {"plane": "XY"}, "angle": "10 deg"}), "an angle on a sphere"),
        (json!({"face": {"face": pick}, "angle": "10 deg"}), "an angle without a reference"),
        (json!({"face": {"face": pick}, "reference": {"plane": "XZ"}, "angle": "2 mm"}), "a length for the angle"),
    ] {
        assert!(s.execute("construct.plane.tangent", &p).is_err(), "{why}");
    }
    assert_eq!(construction_planes(&s).len(), count);
}

/// #26900: a point places a tangent plane: it touches the picked face, or a face joined smoothly
/// to it, where the point is, and follows the point. On a 40 × 30 × 20 box whose upright edges
/// are rounded (radius 5), a point along the top rim's whole chain takes the plane round every
/// side, flat and round, touching the wall where the point is and facing out of it.
#[test]
fn plane_tangent_at_a_point_follows_it_round_a_smooth_side() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    run(&mut s, "parameters.add", json!({"name": "pos", "expression": "0.05", "unit": ""}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": "pos", "chain": true, "name": "P"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"construct_point": "P"}, "name": "T"}));
    // The wall's outward normal at a point of the rim: square to a flat side, else away from the
    // round's axis.
    let wall = |p: Vec3| (p - Vec3::new(p.x.clamp(5.0, 35.0), p.y.clamp(5.0, 25.0), p.z)).normalized();
    for i in 1..20 {
        let t = f64::from(i) / 20.0;
        run(&mut s, "parameters.change", json!({"name": "pos", "expression": format!("{t}")}));
        let (p, pl) = (point(&s, "P"), plane(&s, "T"));
        let n = wall(p).unwrap_or_else(|| panic!("at {t}: {p:?} is not on the rim"));
        assert!(on_plane(&pl, p) && parallel(pl.normal(), n) && pl.normal().dot(n) > 0.0, "at {t}: {p:?} {pl:?}");
    }
}

/// #26900: the plane touches the face the point is on, not the picked one, however close to the
/// seam between them it lies: here a round of 5 mm beside a flat wall, from a tenth of a degree
/// round it. A wider search than the body's own fit would keep the wall there.
#[test]
fn a_tangent_plane_at_a_point_takes_the_face_the_point_is_on_not_the_picked_one() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    // The x = 40, y = 0 corner is a quarter round of radius 5 about (35, 5). At `deg` round it
    // from the front wall, the surface point and its outward normal are both exact, and the
    // distance back to the front wall as trimmed is 10 * sin(deg / 2).
    for deg in [0.1_f64, 0.3, 0.6, 1.5, 5.0] {
        let a = deg.to_radians();
        let p = Vec3::new(35.0 + 5.0 * a.det_sin(), 5.0 - 5.0 * a.det_cos(), 10.0);
        let n = Vec3::new(a.det_sin(), -a.det_cos(), 0.0);
        let name = format!("T{deg}");
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"point": [p.x, p.y, p.z]}, "name": name}));
        let pl = plane(&s, &name);
        assert!(near(pl.origin, p), "at {deg} deg: touches {:?}, not the point {p:?}", pl.origin);
        assert!(parallel(pl.normal(), n) && pl.normal().dot(n) > 0.0, "at {deg} deg: {:?} is not the round's normal {n:?}", pl.normal());
    }
}

/// #26900: a point on no face is refused, not moved to the nearest one: on a thin rib that could be
/// the opposite wall, 180° off the picked one. The rib is long, so a search as wide as the chord it
/// is drawn with (1.2 mm) would reach across it.
#[test]
fn a_tangent_plane_at_a_point_refuses_a_point_that_is_off_every_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 1200, "width": 2, "height": 100, "body_name": "Rib"}));
    // Both top edges rounded, so the two walls are one tangent chain: wall, round, top, round, wall.
    run(&mut s, "solid.fillet", json!({"edges": [[600, 0, 100], [600, 2, 100]], "radius": 0.9}));
    for (p, why) in [
        ([600.0, 1.0, 101.0], "a point 1 mm above the rib, nearest the rib's own top face"),
        ([600.0, 1.6, 50.0], "a point inside the rib, nearest the opposite wall"),
    ] {
        let params = json!({"face": {"face": [600, 0, 50]}, "point": {"point": p}, "name": "T"});
        let e = s.execute("construct.plane.tangent", &params).err().map(|e| e.to_string());
        let e = e.unwrap_or_else(|| panic!("{why} should be refused"));
        assert!(e.contains("not on the picked face"), "{why}: {e}");
    }
    // A point that really is on the picked wall still works, and takes that wall.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [600, 0, 50]}, "point": {"point": [600, 0, 50]}, "name": "W"}));
    let w = plane(&s, "W");
    assert!(near(w.origin, Vec3::new(600.0, 0.0, 50.0)), "on the wall: {:?}", w.origin);
    assert!(parallel(w.normal(), Vec3::new(0.0, -1.0, 0.0)), "on the wall: {:?}", w.normal());
}

/// #26900: an edge where two curved surfaces cross is a fitted curve, so a point along it lies a
/// hair off both faces. That is within the body's own fit, so the plane touches the picked face at
/// the point, here all round a hole through the side of a post.
#[test]
fn a_tangent_plane_at_a_point_along_a_crossing_edge_touches_the_picked_face() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"diameter": 20, "height": 40, "body_name": "Post"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 20], "radius": 9}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"profiles": [0], "distance": 15, "operation": "cut", "targets": ["Post"]}));
    for t in [0.0, 0.1, 0.31, 0.5, 0.75] {
        let (at, name) = (format!("P{t}"), format!("T{t}"));
        run(&mut s, "construct.point.along_path", json!({"path": {"edge": [10, 0, 29]}, "t": t, "name": at}));
        run(&mut s, "construct.plane.tangent", json!({"face": {"face": [-10, 0, 20]}, "point": {"construct_point": at}, "name": name}));
        let (p, pl) = (point(&s, &at), plane(&s, &name));
        let out = Vec3::new(p.x, p.y, 0.0);
        assert!(pl.origin.dist(p) < 1e-4 && pl.normal().cross(out).len() < 1e-4 && pl.normal().dot(out) > 0.0, "at {t}: {pl:?} for {p:?}");
    }
}

/// #26900: a tangent plane placed by a point is refused, adding nothing, where the point has no
/// face to touch (past a sharp edge of the picked face, off it, or gone), and with a reference.
#[test]
fn plane_tangent_at_a_point_off_its_faces_is_refused() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20}));
    // The front face (y = 0) meets the top and the sides at sharp edges.
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": 0.5, "name": "Front"}));
    run(&mut s, "construct.point.along_path", json!({"path": {"edge": [40, 15, 20]}, "t": 0.5, "name": "Right"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [20, 0, 10]}, "point": {"construct_point": "Front"}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(20.0, 0.0, 20.0)) && on_plane(&t, Vec3::new(0.0, 0.0, 0.0)), "{t:?}");
    let count = construction_planes(&s).len();
    let front = json!({"face": [20, 0, 10]});
    for (p, why) in [
        (json!({"face": front, "point": {"construct_point": "Right"}}), "a point past the front face's sharp edge"),
        (json!({"face": front, "point": {"point": [20, -5, 10]}}), "a point off the face"),
        (json!({"face": front, "point": {"construct_point": "Nowhere"}}), "a point that is not there"),
        (json!({"face": front, "point": {"construct_point": "Front"}, "reference": {"plane": "XY"}}), "a point and a reference"),
    ] {
        assert!(s.execute("construct.plane.tangent", &p).is_err(), "{why}");
    }
    assert_eq!(construction_planes(&s).len(), count);
}

/// A tangent plane on a cylinder side saved as a piece of it still touches the side once an
/// edit makes the side whole again and also moves it off the saved point. A post of diameter
/// `d` (10 mm) has a round cut across its side: the cut and the cylinder's seam leave two pieces
/// that the same faces bound, so only a number tells them apart (`side:c1#1`). Another post has
/// two notches that split its side into pieces the notches' faces tell apart (`side:c1#[…]`).
/// At 7 mm neither cut reaches the side, which is one face again, and the saved point lies
/// 1.5 mm off it. Each plane touches the whole side where the saved point is nearest, at the
/// same angle round the post: (0, 3.5) and (3.5, 0) for picks at (0, 5) and (5, 0).
#[test]
fn plane_tangent_to_a_side_piece_made_whole_again_follows_the_new_radius() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "10 mm"}));
    let post = |s: &mut Session, sketch: &str, x: f64| {
        run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
        let c = run(s, "sketch.circle.center", json!({"center": [x, 0], "radius": 5}))["curves"][0].as_str().unwrap_or_default().to_string();
        run(s, "sketch.dimension", json!({"entities": [c.clone()], "type": "diameter", "value": "d"}));
        if x == 0.0 {
            run(s, "sketch.constraint.coincident", json!({"a": format!("{c}.center"), "b": "origin"}));
        } else {
            run(s, "sketch.constraint.horizontal_vertical", json!({"points": ["origin", format!("{c}.center")], "mode": "horizontal"}));
            run(s, "sketch.dimension", json!({"entities": ["origin", format!("{c}.center")], "type": "horizontal", "value": x}));
        }
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": sketch, "profiles": [0], "distance": 10, "body_name": sketch, "name": sketch}));
    };
    // Round cut: centre (0, -3.08), radius 5.4, meets the 5 mm circle 10° below the seam at +x
    // and the 3.5 mm circle 20° above it (y = (5.4² - r² - 3.08²) / (2 · 3.08)).
    post(&mut s, "Round", 0.0);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cutter"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, -3.08], "radius": 5.4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cutter", "profiles": [0], "distance": 10, "operation": "cut", "targets": ["Round"]}));
    // Notches 1 mm wide from y = ±4 outwards: they reach the 5 mm circle, not the 3.5 mm one.
    post(&mut s, "Notched", 30.0);
    for y in [4.0, -14.0] {
        run(
            &mut s,
            "solid.box",
            json!({"length": 1, "width": 10, "height": 12, "corner": [29.5, y, -1], "operation": "cut", "targets": ["Notched"]}),
        );
    }
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [0, 5, 5]}, "name": "T"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [35, 0, 5]}, "name": "N"}));
    let saved = s.doc.to_json();
    assert!(saved.contains(":side:c1#1\""), "the round post's side is a numbered piece: {saved}");
    assert!(saved.contains(":side:c1#[F"), "the notched post's side is a piece told apart by the notches: {saved}");
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::Y) && on_plane(&t, Vec3::new(2.0, 5.0, 9.0)), "{t:?}");
    let n = plane(&s, "N");
    assert!(parallel(n.normal(), Vec3::X) && on_plane(&n, Vec3::new(35.0, 2.0, 9.0)), "{n:?}");

    run(&mut s, "parameters.change", json!({"name": "d", "expression": "7 mm"}));
    // Each plane by the point the saved pick moves to along its radius, a second point on the
    // new plane and the plane's normal.
    for (name, at, other, out) in
        [("T", Vec3::new(0.0, 3.5, 5.0), Vec3::new(2.0, 3.5, 9.0), Vec3::Y), ("N", Vec3::new(33.5, 0.0, 5.0), Vec3::new(33.5, -2.0, 9.0), Vec3::X)]
    {
        let id = s.doc.find_feature(name).map(|f| f.id).unwrap_or_else(|| panic!("no feature {name}"));
        let (warning, error) = feature_notes(&s, id);
        assert_eq!(error, None, "{name}");
        let warning = warning.unwrap_or_else(|| panic!("{name}: no warning"));
        assert!(warning.contains("found by geometry"), "{name}: {warning}");
        let pl = plane(&s, name);
        assert!(parallel(pl.normal(), out) && on_plane(&pl, at) && on_plane(&pl, other), "{name}: {pl:?}");
    }
}

#[test]
fn plane_along_a_path() {
    let mut s = part();
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [20, 0, 0]}, "t": 0.5, "name": "P"}));
    let p = plane(&s, "P");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, Vec3::new(20.0, 7.0, 3.0)), "{p:?}");
    // A sketch can be placed on it.
    run(&mut s, "sketch.create", json!({"plane": "P", "name": "OnPath"}));
}

#[test]
fn along_path_with_chain_runs_around_a_rounded_rim() {
    // A 40 × 30 × 20 box with its upright edges rounded (radius 5): its top rim is eight edges,
    // four lines and four quarter circles, each continuing the next tangentially (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let rim = json!({"edge": [20, 0, 20]});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": rim, "t": t, "chain": true, "name": name}));
    }
    run(&mut s, "construct.point.along_path", json!({"path": rim, "t": 0.5, "name": "Alone"}));
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The closed chain starts at an end of the picked edge and comes back to it.
    assert!(near(start, end), "{start:?} {end:?}");
    assert!(near(start, Vec3::new(5.0, 0.0, 20.0)) || near(start, Vec3::new(35.0, 0.0, 20.0)), "{start:?}");
    // Halfway round (by length), the rim is at the point opposite through the box's middle.
    assert!(near(half, Vec3::new(40.0 - start.x, 30.0, 20.0)), "{start:?} {half:?}");
    // Without the chain, the picked edge alone is the path.
    assert!(near(point(&s, "Alone"), Vec3::new(20.0, 0.0, 20.0)), "{:?}", point(&s, "Alone"));
    // A plane along the chain there is square to the back edge.
    run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": 0.5, "chain": true, "name": "Across"}));
    let p = plane(&s, "Across");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, half), "{p:?}");
    // `chain` takes only true or false.
    assert!(s.execute("construct.plane.along_path", &json!({"path": rim, "chain": "yes"})).is_err());
}

#[test]
fn along_path_with_chain_runs_from_end_to_end_of_an_open_chain() {
    // One upright edge of a 40 × 30 × 20 box rounded (radius 5): the rim's quarter circle runs on
    // smoothly into the front edge (35 long) and the left edge (25 long), and both of those meet
    // the next edges at a corner, so the chain is open (#26900). Picked on the quarter circle.
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 5}));
    let h = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arc = json!({"edge": [h, h, 20]});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": arc, "t": t, "chain": true, "name": name}));
    }
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The ends are the chain's far ends, one each.
    let (left, front) = (Vec3::new(0.0, 30.0, 20.0), Vec3::new(40.0, 0.0, 20.0));
    assert!(near(start, left) && near(end, front) || near(start, front) && near(end, left), "{start:?} {end:?}");
    // Halfway by length (60 + 2.5π long in all) is on the front edge, the same either way round.
    let total = 60.0 + 2.5 * std::f64::consts::PI;
    assert!(near(half, Vec3::new(40.0 - total / 2.0, 0.0, 20.0)), "{half:?}");
}

#[test]
fn along_path_with_chain_runs_around_a_projected_rim() {
    // The rounded box's top rim (as in the rim test above) projected into a sketch at its height:
    // eight sketch curves, each its own path, that Tangent chain walks as one loop (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "Rim"}))["sketch"].as_u64().unwrap_or_default();
    let h = 5.0 - 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let picks = [[20.0, 0.0], [40.0 - h, h], [40.0, 15.0], [40.0 - h, 30.0 - h], [20.0, 30.0], [h, 30.0 - h], [0.0, 15.0], [h, h]];
    let refs: Vec<Value> = picks.iter().map(|[x, y]| json!({"body": "Box", "edge": [x, y, 20]})).collect();
    let projected = run(&mut s, "sketch.project", json!({ "refs": refs }));
    let front = projected["links"][0]["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": sketch, "curve": front});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Half", 0.5)] {
        run(&mut s, "construct.point.along_path", json!({"path": path, "t": t, "chain": true, "name": name}));
    }
    run(&mut s, "construct.point.along_path", json!({"path": path, "t": 0.5, "name": "Alone"}));
    let (start, end, half) = (point(&s, "Start"), point(&s, "End"), point(&s, "Half"));
    // The closed chain starts at an end of the picked curve and comes back to it.
    assert!(near(start, end), "{start:?} {end:?}");
    assert!(near(start, Vec3::new(5.0, 0.0, 20.0)) || near(start, Vec3::new(35.0, 0.0, 20.0)), "{start:?}");
    // Halfway round (by length), the rim is at the point opposite through the box's middle.
    assert!(near(half, Vec3::new(40.0 - start.x, 30.0, 20.0)), "{start:?} {half:?}");
    // Without the chain, the picked curve alone is the path.
    assert!(near(point(&s, "Alone"), Vec3::new(20.0, 0.0, 20.0)), "{:?}", point(&s, "Alone"));
    // A plane along the chain there is square to the back edge.
    run(&mut s, "construct.plane.along_path", json!({"path": path, "t": 0.5, "chain": true, "name": "Across"}));
    let p = plane(&s, "Across");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, half), "{p:?}");
    // The dialog lights up the whole loop.
    let state = s.model.state();
    assert_eq!(solidcraft_doc::construct::along_path_sketch_chain(&state, sketch, &front).len(), 8);
}

#[test]
fn along_path_with_chain_runs_along_drawn_sketch_curves_either_way_round() {
    // Two lines in a row, the second drawn back towards the first, then a corner: the chain is
    // the two lines, 30 long, and stops at the corner.
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Lines"}))["sketch"].as_u64().unwrap_or_default();
    let first = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [10, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[30, 0], [30, 10]]}));
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch": sketch, "curve": first});
    for (name, t) in [("Start", 0.0), ("End", 1.0), ("Late", 0.75)] {
        run(&mut s, "construct.point.along_path", json!({"path": path, "t": t, "chain": true, "name": name}));
    }
    assert!(near(point(&s, "Start"), Vec3::new(0.0, 0.0, 0.0)), "{:?}", point(&s, "Start"));
    assert!(near(point(&s, "End"), Vec3::new(30.0, 0.0, 0.0)), "{:?}", point(&s, "End"));
    assert!(near(point(&s, "Late"), Vec3::new(22.5, 0.0, 0.0)), "{:?}", point(&s, "Late"));
    // On the line drawn back, a plane there is still square to the way the chain runs.
    run(&mut s, "construct.plane.along_path", json!({"path": path, "t": 0.75, "chain": true, "name": "Square"}));
    let p = plane(&s, "Square");
    assert!(parallel(p.normal(), Vec3::X) && on_plane(&p, Vec3::new(22.5, 5.0, 0.0)), "{p:?}");
    // The dialog lights up both lines, not the one round the corner.
    let state = s.model.state();
    assert_eq!(solidcraft_doc::construct::along_path_sketch_chain(&state, sketch, &first).len(), 2);
}

#[test]
fn along_path_with_chain_refuses_sketch_curves_that_branch() {
    // A third line leaves where the two meet, half a degree off straight on: the chain has two
    // ways on there.
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Fork"}))["sketch"].as_u64().unwrap_or_default();
    let first = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]]}))["curves"][0].as_str().unwrap_or_default().to_string();
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0]]}));
    run(&mut s, "sketch.line", json!({"points": [[10, 0], [20, 0.09]]}));
    run(&mut s, "sketch.finish", json!({}));
    let err = s
        .execute("construct.point.along_path", &json!({"path": {"sketch": sketch, "curve": first}, "t": 0.5, "chain": true}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(err.contains("branches"), "{err}");
}

#[test]
fn plane_along_a_path_can_lie_along_it_and_touch_the_wall() {
    // The cylinder's top rim (radius 5 about (60, 0), at z = 10): a plane along it at any
    // position touches the cylinder, its normal pointing out from the axis (#26900).
    let mut s = part();
    let rim = json!({"edge": [65, 0, 10]});
    for (name, t) in [("Quarter", 0.25), ("Half", 0.5)] {
        run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": t, "orientation": "along", "name": name}));
        let p = plane(&s, name);
        let axis = Vec3::new(60.0, 0.0, 10.0);
        let n = p.normal();
        assert!(n.z.abs() < 1e-6, "{name}: {p:?}");
        assert!(((p.origin - axis).dot(n) - 5.0).abs() < 1e-3, "{name}: {p:?}");
    }
    // Across (the default) still stands square to the rim there.
    run(&mut s, "construct.plane.along_path", json!({"path": rim, "t": 0.25, "orientation": "across", "name": "Across"}));
    let across = plane(&s, "Across");
    assert!(((across.origin - Vec3::new(60.0, 0.0, 10.0)).dot(across.normal())).abs() < 1e-3, "{across:?}");
    // A straight edge spans no plane to lie in, and only the two words are taken.
    assert!(s.execute("construct.plane.along_path", &json!({"path": {"edge": [20, 0, 0]}, "orientation": "along"})).is_err());
    assert!(s.execute("construct.plane.along_path", &json!({"path": rim, "orientation": "sideways"})).is_err());
}

#[test]
fn plane_along_a_chain_lies_against_the_back_wall_at_the_back_edges_middle() {
    // The rounded box's rim as a chain, from an end of the front edge: the front edge (30), a
    // quarter circle (2.5π), a side (20), another quarter circle and half the back edge (15) on,
    // (65 + 5π) of its 100 + 10π, is the back edge's middle. A plane lying along the rim there
    // is the back wall's plane, facing +Y, out of the part, with its x axis along the edge
    // (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5}));
    let pi = std::f64::consts::PI;
    let t = (65.0 + 5.0 * pi) / (100.0 + 10.0 * pi);
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": t, "chain": true, "orientation": "along", "name": "Back"}));
    let p = plane(&s, "Back");
    assert!(near(p.origin, Vec3::new(20.0, 30.0, 20.0)) && parallel(p.normal(), Vec3::Y) && p.normal().y > 0.0, "{p:?}");
    assert!(parallel(p.x, Vec3::X), "{p:?}");
}

#[test]
fn plane_along_a_holes_rim_faces_out_of_the_material() {
    // A hole of radius 5 through the box at (20, 15): its top rim is a loop like a post's, but
    // the part is outside it, so a plane lying along the rim touches the hole's wall facing in,
    // towards the axis (#26900).
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Bore"}));
    run(&mut s, "sketch.circle.center", json!({"center": [20, 15], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "profiles": [0], "distance": 20, "operation": "cut", "targets": ["Box"]}));
    for (name, t) in [("Quarter", 0.25), ("Half", 0.5)] {
        run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [25, 15, 20]}, "t": t, "orientation": "along", "name": name}));
        let p = plane(&s, name);
        let axis = Vec3::new(20.0, 15.0, 20.0);
        let n = p.normal();
        assert!(n.z.abs() < 1e-6 && ((axis - p.origin).dot(n) - 5.0).abs() < 1e-3, "{name}: {p:?}");
    }
}

#[test]
fn plane_along_a_hollow_round_faces_out_of_the_material_alone_or_in_its_chain() {
    // The U's notch corner at (40, 15), rounded (radius 4) about (36, 19) in the notch: picked
    // alone, the round turns towards the notch, but the plane along it still lies against the
    // round and faces out of the part, into the notch, as it does in the whole rim's chain.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [40, 40], [40, 15], [20, 15], [20, 40], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "profiles": [0], "distance": 20, "body_name": "U"}));
    run(&mut s, "solid.fillet", json!({"edges": [[40, 15, 10]], "radius": 4}));
    let h = 4.0 * std::f64::consts::FRAC_1_SQRT_2;
    let middle = Vec3::new(36.0 + h, 19.0 - h, 20.0);
    run(&mut s, "construct.plane.along_path", json!({"path": {"edge": [middle.x, middle.y, 20]}, "t": 0.5, "orientation": "along", "name": "Round"}));
    let p = plane(&s, "Round");
    let into_notch = Vec3::new(-1.0, 1.0, 0.0);
    assert!(near(p.origin, middle) && parallel(p.normal(), into_notch) && p.normal().dot(into_notch) > 0.0, "{p:?}");
    // In its chain, the notch's floor (16 long), the round (2π) and the notch's right wall (21),
    // halfway (18.5 + π) is on the round from either end: the plane there faces its centre.
    run(
        &mut s,
        "construct.plane.along_path",
        json!({"path": {"edge": [middle.x, middle.y, 20]}, "t": 0.5, "chain": true, "orientation": "along", "name": "Chained"}),
    );
    let p = plane(&s, "Chained");
    let centre = Vec3::new(36.0, 19.0, 20.0);
    assert!(p.normal().z.abs() < 1e-6 && ((centre - p.origin).dot(p.normal()) - 4.0).abs() < 1e-3, "{p:?}");
}

#[test]
fn plane_along_an_s_curve_lies_in_its_plane() {
    // An S (a cubic Bézier, point-symmetric about (15, 0)) bends one way and then the other as
    // much, but it still lies in one plane: a plane along it there stands square to that plane.
    // At its middle it runs along (2, -1, 0), so the plane faces along ±(1, 2, 0) (#26900).
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    let curve = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 10], [20, -10], [30, 0]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.along_path", json!({"path": {"sketch": "S", "curve": curve}, "t": 0.5, "orientation": "along", "name": "Mid"}));
    let p = plane(&s, "Mid");
    assert!(near(p.origin, Vec3::new(15.0, 0.0, 0.0)) && parallel(p.normal(), Vec3::new(1.0, 2.0, 0.0)), "{p:?}");
}

#[test]
fn plane_along_a_loop_faces_out_on_a_hollow_stretch_too() {
    // A U, 60 × 40 with a notch 20 wide and 25 deep, all its upright edges rounded (radius 4), so
    // its top rim is one closed chain. The notch's floor is a hollow stretch of the rim, closer
    // to the U's middle than its ends, and the plane along it there faces out of the U, into the
    // notch (+Y), not into the part (#26900). The chain starts on the picked edge (the floor, 20 - 2 × 4
    // long), so the floor's middle is at 6 of the rim's 186 + 16π.
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "U"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [60, 0], [60, 40], [40, 40], [40, 15], [20, 15], [20, 40], [0, 40], [0, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "U", "profiles": [0], "distance": 20, "body_name": "U"}));
    let upright = [[0, 0, 10], [60, 0, 10], [60, 40, 10], [40, 40, 10], [40, 15, 10], [20, 15, 10], [20, 40, 10], [0, 40, 10]];
    run(&mut s, "solid.fillet", json!({"edges": upright, "radius": 4}));
    let t = 6.0 / (186.0 + 16.0 * std::f64::consts::PI);
    run(
        &mut s,
        "construct.plane.along_path",
        json!({"path": {"edge": [30, 15, 20]}, "t": t, "chain": true, "orientation": "along", "name": "Floor"}),
    );
    let p = plane(&s, "Floor");
    assert!(near(p.origin, Vec3::new(30.0, 15.0, 20.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::Y) && p.normal().y > 0.0, "{p:?}");
}

#[test]
fn construction_on_a_3d_wire_ignores_its_sketch_plane_and_follows_edits() {
    let mut s = crate::session();
    let sketch = run(&mut s, "sketch.create", json!({"plane":{"origin":[100,200,300],"x_dir":[0,1,0],"y_dir":[0,0,1]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[10,20,10],[30,35,40]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    let path = json!({"sketch":sketch,"curve":wire});
    run(&mut s, "construct.plane.along_path", json!({"path":path,"t":0.5,"name":"BridgePlane"}));
    run(&mut s, "construct.point.along_path", json!({"path":path,"t":0.25,"name":"Quarter"}));
    let p = plane(&s, "BridgePlane");
    assert!(near(p.origin, Vec3::new(20.0, 27.5, 25.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::new(20.0, 15.0, 30.0)));
    assert!(near(point(&s, "Quarter"), Vec3::new(15.0, 23.75, 17.5)));
    run(&mut s, "sketch.edit", json!({"sketch":sketch}));
    run(&mut s, "sketch.move3d", json!({"wire":wire,"index":1,"to":[50,35,40]}));
    run(&mut s, "sketch.finish", json!({}));
    let updated = plane(&s, "BridgePlane");
    assert!(near(updated.origin, Vec3::new(30.0, 27.5, 25.0)), "{updated:?}");
    assert!(parallel(updated.normal(), Vec3::new(40.0, 15.0, 30.0)));
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::unit::session_with_doc(restored.into());
    cold.refresh();
    assert!(near(plane(&cold, "BridgePlane").origin, updated.origin));
}

#[test]
fn plane_on_a_3d_wire_moves_with_its_component() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.options", json!({"sketch_3d":true}));
    let wire = run(&mut s, "sketch.line3d", json!({"points":[[0,0,10],[0,0,40]]}))["curves"][0].as_str().unwrap().to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.along_path", json!({"path":{"sketch":sketch,"curve":wire},"t":0.5,"name":"Section"}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,20,0],"capture":true}));
    let p = plane(&s, "Section");
    assert!(near(p.origin, Vec3::new(50.0, 20.0, 25.0)), "{p:?}");
    assert!(parallel(p.normal(), Vec3::Z));
}

/// Once a design has a component, the root's constructions are built in the model placed in the
/// world. A plane through a construction axis of the root finds the axis there and follows it
/// (it failed with "unknown construction `Ax`" on every evaluation after the component came).
#[test]
fn a_plane_through_a_construction_axis_follows_it_in_a_design_with_a_component() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "d", "expression": "10 mm"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": "d", "name": "P1"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "P2"}));
    run(&mut s, "construct.axis.two_planes", json!({"a": {"plane": "P1"}, "b": {"plane": "P2"}, "name": "Ax"}));
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": "Ax"}, "name": "Q"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "parameters.change", json!({"name": "d", "expression": "30 mm"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let q = plane(&s, "Q");
    assert!(on_plane(&q, Vec3::new(0.0, 30.0, 5.0)) && parallel(q.normal(), Vec3::Y), "{q:?}");
}

/// Built from model geometry, they follow when the model changes: the box gets taller.
#[test]
fn construction_follows_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(
        &mut s,
        "construct.point.three_planes",
        json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}, "name": "Corner"}),
    );
    run(&mut s, "construct.axis.edge", json!({"edge": {"edge": [20, 30, 20]}, "name": "TopBack"}));
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"face": [20, 15, 20]}, "name": "Mid"}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(near(point(&s, "Corner"), Vec3::new(40.0, 30.0, 50.0)), "{:?}", point(&s, "Corner"));
    let (o, d) = axis(&s, "TopBack");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(0.0, 30.0, 50.0)), "{o:?} {d:?}");
    assert!(on_plane(&plane(&s, "Mid"), Vec3::new(1.0, 1.0, 25.0)));
    // Construction from construction: an axis through two construction points.
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [0, 0, 0]}, "name": "Origin"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Origin"}, "b": {"construct_point": "Corner"}, "name": "Diag"}));
    let (o, d) = axis(&s, "Diag");
    assert!(on_line(o, d, Vec3::new(40.0, 30.0, 50.0)) && on_line(o, d, Vec3::ZERO));
}

/// #568: a plane through three vertices follows them when a parameter moves them. Two of them
/// sit on the box's end at x = 40; the box grows to 100 mm, so the vertices nearest the old
/// picks are the ones at x = 0, on a line with the first: found by the names of the edges that
/// meet there, they are the moved ones.
#[test]
fn a_plane_through_three_vertices_follows_them() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "40 mm"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 30, "height": 20, "body_name": "Box"}));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 0]}, "name": "T"}),
    );
    run(&mut s, "parameters.change", json!({"name": "len", "expression": "100 mm"}));
    let id = s.doc.features.iter().find(|f| f.name == "T").map(|f| f.id).unwrap_or_else(|| panic!("feature T"));
    let error = s.model.result(id).and_then(|r| r.error.clone());
    assert_eq!(error, None);
    let t = plane(&s, "T");
    for p in [Vec3::new(0.0, 0.0, 20.0), Vec3::new(100.0, 0.0, 20.0), Vec3::new(100.0, 30.0, 0.0)] {
        assert!(on_plane(&t, p), "{p:?} is off {t:?}");
    }
}

/// A corner of one box where another box's edge runs past it, as where a wall meets the side
/// wall it stands against (the render-studio example, #8650): the vertex stays that corner. Its
/// edges were found by name and then picked again by a point, which took the first edge through
/// the corner of any body, the side wall's, and so its end 3 mm away. Three such corners were
/// "on one line".
#[test]
fn a_vertex_where_another_bodys_edge_runs_past_stays_its_corner() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner": [29, -22, 4], "length": 3, "width": 44, "height": 19, "body_name": "Side"}));
    run(&mut s, "solid.box", json!({"corner": [-29, 19, 4], "length": 58, "width": 3, "height": 19, "body_name": "Back"}));
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [29, 19, 23]}, "name": "P"}));
    assert!(near(point(&s, "P"), Vec3::new(29.0, 19.0, 23.0)), "{:?}", point(&s, "P"));
    run(
        &mut s,
        "construct.plane.three_points",
        json!({"a": {"vertex": [29, 22, 23]}, "b": {"vertex": [29, 22, 4]}, "c": {"vertex": [29, 19, 23]}, "name": "T"}),
    );
    let t = plane(&s, "T");
    for p in [Vec3::new(29.0, 22.0, 23.0), Vec3::new(29.0, 22.0, 4.0), Vec3::new(29.0, 19.0, 23.0)] {
        assert!(on_plane(&t, p), "{p:?} is off {t:?}");
    }
}

/// In a component moved 50 mm along X, picks given in the world land on its geometry, and the
/// axis and point move with the occurrence.
#[test]
fn construction_lives_in_the_component_frame() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 10, "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [55, 0, 5]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [55, 0, 10]}, "name": "PinTop"}));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(50.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(50.0, 0.0, 10.0)), "{:?}", point(&s, "PinTop"));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 20, 0]}));
    assert!(near(point(&s, "PinTop"), Vec3::new(50.0, 20.0, 10.0)), "{:?}", point(&s, "PinTop"));
}

/// A construction plane in a moved (and turned) component sections where the viewport draws it,
/// not where the component was modelled: the plane halves the box's height, which the turn
/// about X laid along Y.
#[test]
fn a_section_on_a_construction_plane_cuts_where_the_component_stands() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Mid"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [0, 0, 30], "axis": [1, 0, 0], "angle": "90 deg"}));
    // The box as `inspect.measure` answers it, placed in the world.
    let bbox = run(&mut s, "inspect.measure", json!({}))["bodies"][0]["bbox"].clone();
    let mid_y = (bbox["min"][1].as_f64().unwrap() + bbox["max"][1].as_f64().unwrap()) / 2.0;
    assert!(mid_y.abs() > 1.0, "the turn moved the box's middle off y = 0: {bbox}");
    let r = run(&mut s, "inspect.section", json!({"plane": "Mid"}));
    let y = r["section"]["origin"][1].as_f64().unwrap();
    assert!((y - mid_y).abs() < 1e-9, "the cut halves the placed box: {r}");
    let n = &r["section"]["normal"];
    assert!((n[1].as_f64().unwrap().abs() - 1.0).abs() < 1e-9 && n[2].as_f64().unwrap().abs() < 1e-9, "the normal turned with the box: {r}");
}

#[test]
fn plane_perpendicular_to_a_plane_through_a_line() {
    let mut s = part();
    // Through the box's front bottom edge (along X), square to the bottom: the front face's plane.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": {"face": [20, 15, 0]}, "line": {"edge": [20, 0, 0]}, "name": "F"}));
    let f = plane(&s, "F");
    assert!(parallel(f.normal(), Vec3::Y) && on_plane(&f, Vec3::new(7.0, 0.0, 13.0)), "{f:?}");
    // Through the world Z axis, square to XZ: the YZ plane.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": "Z"}, "name": "G"}));
    let g = plane(&s, "G");
    assert!(parallel(g.normal(), Vec3::X) && on_plane(&g, Vec3::new(0.0, 5.0, 9.0)), "{g:?}");
    // A line square to the plane has no single answer.
    assert!(s.execute("construct.plane.perpendicular", &json!({"plane": "XY", "line": {"axis": "Z"}})).is_err());
}

#[test]
fn ambiguous_plane_aliases_refuse_without_document_or_history_changes() {
    for alias in ["Top", "Front", "Right", "XY", "XZ", "YZ"] {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name":"height","expression":"19.05 mm"}));
        run(&mut s, "sketch.create", json!({"plane":alias}));
        run(&mut s, "sketch.finish", json!({}));
        let made = run(&mut s, "construct.plane.offset", json!({"base":{"origin":[0,0,0],"normal":[0,0,1]},"offset":"height","name":"Lid"}));
        let id = made["feature"].as_u64().unwrap();
        legacy_plane_name(&mut s, id, alias);
        let before = s.doc.to_json();
        let history = s.undo.len();
        for command in ["sketch.create", "inspect.section"] {
            let error = s.execute(command, &json!({"plane":format!(" {} ",alias.to_lowercase())})).unwrap_err();
            assert!(error.to_string().contains("ambiguous"), "{error}");
            assert!(error.to_string().contains(&format!("feature id {id}")), "{error}");
            let other = match alias {
                "Top" => "XY",
                "XY" => "Top",
                "Front" => "XZ",
                "XZ" => "Front",
                "Right" => "YZ",
                _ => "Right",
            };
            assert!(error.to_string().contains(&format!("use `{other}` for the origin plane")), "{error}");
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.undo.len(), history);
            assert!(s.section.is_empty());
        }
        run(&mut s, "sketch.create", json!({"plane":id}));
        let inspected = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(inspected["plane"]["origin"], json!([0.0, 0.0, 19.05]));
        let cut = run(&mut s, "inspect.section", json!({"plane":id}));
        assert_eq!(cut["section"]["origin"], json!([0.0, 0.0, 19.05]));
        run(&mut s, "parameters.change", json!({"name":"height","expression":"25.4 mm"}));
        let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        let old = run(&mut reopened, "sketch.inspect", json!({"sketch":"Sketch1"}));
        assert_eq!(old["plane"]["origin"], json!([0.0, 0.0, 0.0]), "saved origin reference is not reinterpreted");
        let linked = run(&mut reopened, "sketch.inspect", json!({"sketch":"Sketch2"}));
        assert_eq!(linked["plane"]["origin"], json!([0.0, 0.0, 25.4]), "disambiguated reference follows edits and reopen");
    }
}

#[test]
fn disambiguated_top_plane_pocket_survives_undo_and_cold_reopen() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[100,200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":19.05,"name":"Plate"}));
    let top = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":19.05,"name":"Lid"}));
    legacy_plane_name(&mut s, top["feature"].as_u64().unwrap(), "Top");
    assert!(s.execute("sketch.create", &json!({"plane":"Top"})).unwrap_err().to_string().contains("ambiguous"));
    run(&mut s, "sketch.create", json!({"plane":top["feature"]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[3,3],"p1":[97,30]}));
    run(&mut s, "sketch.finish", json!({}));
    let before = s.doc.to_json();
    run(&mut s, "solid.extrude", json!({"distance":12.7,"direction":"negative","operation":"cut","name":"Pocket"}));
    let saved = s.doc.to_json();
    let expected = 100.0 * 200.0 * 19.05 - 94.0 * 27.0 * 12.7;
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{measured}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.to_json(), saved);
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    let measured = run(&mut reopened, "inspect.measure", json!({}));
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - expected).abs() < 1e-6, "{measured}");
}

/// #25221: a base plane given by its feature id, which stays when the plane is renamed.
#[test]
fn offset_plane_and_plane_at_angle_take_a_base_plane_by_feature_id_and_say_so() {
    let mut s = crate::session();
    let shelf = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"}))["feature"].as_u64().unwrap();
    // 5 above the plane at z = 10.
    run(&mut s, "construct.plane.offset", json!({"base": shelf, "offset": 5, "name": "Upper"}));
    let upper = plane(&s, "Upper");
    assert!(parallel(upper.normal(), Vec3::Z) && on_plane(&upper, Vec3::Z * 15.0), "{upper:?}");
    // The plane at z = 10 turned a quarter turn about X: its normal lies along Y.
    run(&mut s, "construct.plane.at_angle", json!({"base": shelf, "axis": "X", "angle": "90 deg", "name": "Turned"}));
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::Y), "{turned:?}");
    for id in ["construct.plane.offset", "construct.plane.at_angle"] {
        let spec = crate::cmd::find_command(id).unwrap();
        assert!(spec.params.contains("construction plane name or id"), "{id}: {}", spec.params);
    }
}

/// Plane at Angle with "use axis direction only": the axis direction is projected onto the base
/// and the plane turns about a pivot on that plane (#12041).
#[test]
fn plane_at_angle_direction_only_projects_the_axis_and_pivots() {
    let mut s = crate::session();
    // An axis that does not lie on XY: only its in-plane direction is used, about the origin.
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "direction_only": true,
            "name": "AboutY"
        }),
    );
    let about_y = plane(&s, "AboutY");
    assert!(near(about_y.origin, Vec3::ZERO), "{about_y:?}");
    assert!(parallel(about_y.normal(), Vec3::X), "{about_y:?}");
    assert!(on_plane(&about_y, Vec3::Y * 10.0), "{about_y:?}");

    // Same skewed axis without the option still turns about the full line (origin moves).
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "name": "AboutLine"
        }),
    );
    let about_line = plane(&s, "AboutLine");
    assert!(!near(about_line.origin, Vec3::ZERO), "{about_line:?}");

    // An explicit pivot: turn about Y through (5, 0, 0).
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({
            "base": "XY",
            "axis": {"origin": [10, 0, 5], "dir": [0, 1, 1]},
            "angle": "90 deg",
            "direction_only": true,
            "pivot": {"point": [5, 0, 0]},
            "name": "Pivoted"
        }),
    );
    let pivoted = plane(&s, "Pivoted");
    assert!(near(pivoted.origin, Vec3::new(5.0, 0.0, 5.0)), "{pivoted:?}");
    assert!(parallel(pivoted.normal(), Vec3::X), "{pivoted:?}");

    // A direction square to the base has no in-plane component.
    let before = s.doc.to_json();
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Z", "angle": "30 deg", "direction_only": true}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("square to the plane") || error.contains("no direction"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // The origin is unused with the option, so a parameter in it is refused rather than kept as
    // a dependency the plane never reads.
    run(&mut s, "parameters.add", json!({"name": "unused_r", "expression": "12 mm"}));
    let before = s.doc.to_json();
    let error = s
        .execute(
            "construct.plane.at_angle",
            &json!({"base": "XY", "axis": {"origin": ["unused_r", 0, 0], "dir": [0, 1, 0]}, "angle": "10 deg", "direction_only": true}),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("direction_only") && error.contains("pivot"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // A pivot without the option is refused.
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Y", "angle": "10 deg", "pivot": {"point": [1, 0, 0]}}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("direction_only"), "{error}");
    assert_eq!(s.doc.to_json(), before);

    // Saved fields reopen and keep the pivot.
    let saved = s.doc.to_json();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(near(plane(&reopened, "Pivoted").origin, Vec3::new(5.0, 0.0, 5.0)));
}

/// Plane at Angle about `{origin, dir}` with length expressions in the origin: the plane is where
/// the same numbers put it, and it follows the parameters as they change, are renamed and reopen.
#[test]
fn plane_at_angle_axis_origin_expressions_follow_their_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "r", "expression": "12 mm"}));
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
    let axis = |origin: Value| json!({"origin": origin, "dir": [0, 1, 0]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!(["r", "0 mm", "h"])), "angle": "30 deg", "name": "Expr"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!([12, 0, 5])), "angle": "30 deg", "name": "Numbers"}));
    let same = |a: Plane, b: Plane| near(a.origin, b.origin) && near(a.x, b.x) && near(a.y, b.y);
    assert!(same(plane(&s, "Expr"), plane(&s, "Numbers")), "{:?} {:?}", plane(&s, "Expr"), plane(&s, "Numbers"));
    // XY turned 30 deg about the line through (r, 0, h) along Y: its origin, which is (-r, 0, -h)
    // from that point, turns about the line. Worked out by hand for each (r, h) used below, with
    // cos 30 deg = 0.8660254 and sin 30 deg = 0.5: (r - r cos - h sin, 0, h + r sin - h cos).
    let at_r12_h5 = Vec3::new(-0.892_304_8, 0.0, 6.669_873_0);
    let at_r20_h5 = Vec3::new(0.179_491_9, 0.0, 10.669_873_0);
    let at_r20_h8 = Vec3::new(-1.320_508_1, 0.0, 11.071_796_8);
    assert!(near(plane(&s, "Expr").origin, at_r12_h5), "{:?}", plane(&s, "Expr"));
    // The saved origin keeps the expressions; plain numbers stay numbers.
    let saved = |s: &Session, name: &str| {
        let f = s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        serde_json::to_value(&f.kind).unwrap()["plane"]["axis_origin"].clone()
    };
    assert_eq!(saved(&s, "Expr"), json!(["r", "0 mm", "h"]));
    assert_eq!(saved(&s, "Numbers"), json!([12.0, 0.0, 5.0]));
    run(&mut s, "parameters.change", json!({"name": "r", "expression": "20 mm"}));
    assert!(near(plane(&s, "Expr").origin, at_r20_h5), "{:?}", plane(&s, "Expr"));
    assert!(near(plane(&s, "Numbers").origin, at_r12_h5), "{:?}", plane(&s, "Numbers"));
    run(&mut s, "parameters.rename", json!({"name": "h", "new_name": "height"}));
    run(&mut s, "parameters.change", json!({"name": "height", "expression": "8 mm"}));
    assert!(near(plane(&s, "Expr").origin, at_r20_h8), "{:?}", plane(&s, "Expr"));
    assert_eq!(saved(&s, "Expr"), json!(["r", "0 mm", "height"]));
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(near(plane(&reopened, "Expr").origin, at_r20_h8), "{:?}", plane(&reopened, "Expr"));
}

/// A design saved before the axis origin took expressions can hold a coordinate of exactly 1e9 mm,
/// the largest number a design file allows. Such a plane rebuilds as it did then, with and
/// without `direction_only`; an origin past 1e9 mm is still refused.
#[test]
fn plane_at_angle_far_numeric_axis_origin_of_an_older_design_rebuilds() {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = crate::session();
    let axis = |origin: Value| json!({"origin": origin, "dir": [1, 0, 0]});
    run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis(json!([5, 0, 0])), "angle": "90 deg", "name": "Far"}));
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": "XY", "axis": axis(json!([5, 0, 0])), "angle": "90 deg", "direction_only": true, "name": "FarDirection"}),
    );
    // As the older design holds them: the origin exactly 1e9 mm along the axis.
    for name in ["Far", "FarDirection"] {
        let id = s.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}")).id;
        let FeatureKind::ConstructionPlane { plane: PlaneRef::AtAngle { axis_origin, .. } } = &mut s.doc_mut().feature_mut(id).unwrap().kind else {
            panic!("{name} is not a Plane at Angle")
        };
        *axis_origin = solidcraft_doc::point_expr(Vec3::new(1e9, 0.0, 0.0));
    }
    let saved = s.doc.to_json();
    let reopened = crate::session_new(solidcraft_doc::Document::from_json(&saved).unwrap());
    for name in ["Far", "FarDirection"] {
        let f = reopened.doc.features.iter().find(|f| f.name == name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(serde_json::to_value(&f.kind).unwrap()["plane"]["axis_origin"], json!([1e9, 0.0, 0.0]), "{name}");
        // The axis is the X axis itself: XY turned a quarter turn about it stands on XZ.
        let turned = plane(&reopened, name);
        assert!(near(turned.origin, Vec3::ZERO) && parallel(turned.normal(), Vec3::Y), "{name}: {turned:?}");
    }
    // Past the largest number a design file holds, the origin is refused as before.
    let mut s = reopened;
    let before = s.doc.to_json();
    let error = s
        .execute("construct.plane.at_angle", &json!({"base": "XY", "axis": axis(json!(["1000000001 mm", 0, 0])), "angle": "90 deg"}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("out of range"), "{error}");
    assert_eq!(s.doc.to_json(), before);
}

/// A sketch on XY with the line `l` from (0, 0) to (30, 0), and `r` drawn the other way, from
/// (30, 10) to (0, 10): the sketch's id.
fn sketch_with_two_lines(s: &mut Session) -> u64 {
    let sketch = run(s, "sketch.create", json!({"plane": "XY", "name": "S"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["l"]}));
    run(s, "sketch.line", json!({"points": [[30, 10], [0, 10]], "ids": ["r"]}));
    run(s, "sketch.finish", json!({}));
    sketch
}

/// #17274: Plane at Angle from one sketch line, with no base: through the line, square to its
/// sketch at 0 degrees, turned about the line by the angle (right hand about the line's axis,
/// which points the same way however the line was drawn).
#[test]
fn plane_at_angle_from_one_sketch_line_is_square_to_its_sketch_and_turns_about_it() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    let l = json!({"sketch": sketch, "curve": "l"});
    run(&mut s, "construct.plane.at_angle", json!({"axis": l, "angle": 0, "name": "Square"}));
    run(&mut s, "construct.plane.at_angle", json!({"axis": l, "angle": "30 deg", "name": "Turned"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": null, "axis": {"sketch": "S", "curve": "r"}, "angle": "30 deg", "name": "Back"}));
    let square = plane(&s, "Square");
    assert!(parallel(square.normal(), Vec3::Y), "square to XY through the line: {square:?}");
    // The square plane's normal, ±Y, turned 30 degrees about +X.
    let (c, n) = (30_f64.to_radians().det_cos(), 30_f64.to_radians().det_sin());
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::new(0.0, c, n)), "{turned:?}");
    for p in [Vec3::ZERO, Vec3::X * 30.0] {
        assert!(square.height(p).abs() < 1e-9 && turned.height(p).abs() < 1e-9, "the line lies on both: {p:?}");
    }
    // Drawn the other way, the line turns the plane the same way.
    let back = plane(&s, "Back");
    assert!(parallel(back.normal(), Vec3::new(0.0, c, n)), "{back:?}");
    assert!(back.height(Vec3::new(0.0, 10.0, 0.0)).abs() < 1e-9 && back.height(Vec3::new(30.0, 10.0, 0.0)).abs() < 1e-9, "{back:?}");
    // Saved: a perpendicular plane through the line, square to the sketch's plane, turned about the line.
    let f = s.doc.find_feature("Turned").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::AtAngle { base, line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    use solidcraft_doc::construct::GeoRef;
    let curve = GeoRef::SketchCurve { sketch, curve: "l".into() };
    assert_eq!(line.as_deref(), Some(&curve));
    assert!(
        matches!(base.as_ref(), solidcraft_doc::PlaneRef::Perpendicular { plane, line } if **plane == GeoRef::SketchPlane { sketch } && **line == curve),
        "{base:?}"
    );
}

/// #17274: a plane from one sketch line follows the line when it is moved, and the sketch when it
/// goes onto another plane; undo, redo, save and open keep it on the line.
#[test]
fn plane_at_angle_from_one_sketch_line_follows_the_line_its_sketch_undo_and_reopen() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": 0, "name": "P"}));
    // The line turned to (30, 30) in its sketch: the plane holds it and the sketch's normal, Z.
    run(&mut s, "sketch.edit", json!({"sketch": "S"}));
    run(&mut s, "sketch.move_point", json!({"point": "l.end", "to": [30, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    let p = plane(&s, "P");
    assert!(parallel(p.normal(), Vec3::new(1.0, -1.0, 0.0)) && on_plane(&p, Vec3::new(30.0, 30.0, 0.0)), "{p:?}");
    // The sketch moved onto XZ (its y runs down Z): the line runs from the origin to (30, 0, -30),
    // and the plane holds it and the sketch's normal, Y.
    run(&mut s, "sketch.redefine", json!({"sketch": "S", "plane": "XZ"}));
    let on_xz = |s: &Session| {
        let p = plane(s, "P");
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert!(parallel(p.normal(), Vec3::new(1.0, 0.0, 1.0)) && on_plane(&p, Vec3::new(30.0, 0.0, -30.0)) && on_plane(&p, Vec3::ZERO), "{p:?}");
    };
    on_xz(&s);
    run(&mut s, "edit.undo", json!({}));
    assert!(parallel(plane(&s, "P").normal(), Vec3::new(1.0, -1.0, 0.0)), "{:?}", plane(&s, "P"));
    run(&mut s, "edit.redo", json!({}));
    on_xz(&s);
    let mut cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    cold.refresh();
    on_xz(&cold);
}

/// #17274: a plane at 30 degrees from one sketch line whose direction an angle dimension drives
/// (the parameter `A`, from a fixed line along X) turns with the line when `A` changes, and stays
/// there after save and open. The line `l` runs from (10, 10) at `A` to X; the plane holds it,
/// and its normal is the square plane's, Z x l, turned 30 degrees about l:
/// (-sin A cos 30, cos A cos 30, sin 30), worked out by hand for A = 30 and 60 degrees.
#[test]
fn plane_at_angle_from_one_sketch_line_follows_a_dimension_that_turns_the_line() {
    let mut s = crate::session();
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "30 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [50, 10]], "ids": ["ref"], "infer": false}));
    run(&mut s, "sketch.line", json!({"points": [[10, 10], [36, 25]], "ids": ["l"], "infer": false}));
    run(&mut s, "sketch.constraint.coincident", json!({"a": "ref.start", "b": "l.start"}));
    run(&mut s, "sketch.constraint.fix", json!({"entities": ["ref"]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["ref", "l"], "type": "angle", "value": "A"}));
    run(&mut s, "sketch.finish", json!({}));
    let sketch = s.doc.find_feature("S").unwrap().id;
    run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": "30 deg", "name": "P"}));
    let corner = Vec3::new(10.0, 10.0, 0.0);
    let holds = |s: &Session, along: Vec3, normal: Vec3| {
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let p = plane(s, "P");
        assert!(on_plane(&p, corner) && on_plane(&p, corner + along * 20.0), "the plane holds the line: {p:?}");
        assert!(parallel(p.normal(), normal), "turned 30 degrees from square about the line: {p:?}");
    };
    // A = 30: l along (cos 30, sin 30, 0).
    holds(&s, Vec3::new(0.866_025_4, 0.5, 0.0), Vec3::new(-0.433_012_7, 0.75, 0.5));
    // A = 60: l along (cos 60, sin 60, 0).
    run(&mut s, "parameters.change", json!({"name": "A", "expression": "60 deg"}));
    let turned = (Vec3::new(0.5, 0.866_025_4, 0.0), Vec3::new(-0.75, 0.433_012_7, 0.5));
    holds(&s, turned.0, turned.1);
    let mut cold = crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
    cold.refresh();
    holds(&cold, turned.0, turned.1);
}

/// #17274: a plane from one sketch line at a half turn is the square plane seen from its other
/// side, and at a whole turn the square plane itself; both hold the line.
#[test]
fn plane_at_angle_from_one_sketch_line_at_a_half_and_a_whole_turn_is_square_to_its_sketch() {
    let mut s = crate::session();
    let sketch = sketch_with_two_lines(&mut s);
    for (angle, name) in [("0 deg", "Square"), ("180 deg", "Half"), ("360 deg", "Whole")] {
        run(&mut s, "construct.plane.at_angle", json!({"axis": {"sketch": sketch, "curve": "l"}, "angle": angle, "name": name}));
    }
    let (square, half, whole) = (plane(&s, "Square"), plane(&s, "Half"), plane(&s, "Whole"));
    assert!(square.normal().dist(-half.normal()) < 1e-9, "a half turn reverses the normal: {square:?} {half:?}");
    assert!(square.normal().dist(whole.normal()) < 1e-9 && near(square.origin, whole.origin), "a whole turn is no turn: {square:?} {whole:?}");
    for p in [Vec3::ZERO, Vec3::X * 30.0] {
        assert!(on_plane(&half, p) && on_plane(&whole, p), "the line lies on both: {p:?}");
    }
}

/// The warning and error of the feature `id` after the last rebuild.
fn feature_notes(s: &Session, id: u64) -> (Option<String>, Option<String>) {
    let r = s.model.results.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no result for feature {id}"));
    (r.warning.clone(), r.error.clone())
}

/// `a` and `b` within the same-point tolerance, 1e-6 mm.
fn same_point(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < solidcraft_geom::LINEAR_TOL
}

/// A multi-turn angle builds the plane of its remainder after whole turns. Past a million degrees
/// the stored angle is still within 1e-9 rad of the typed one up to 1.72e8 deg
/// (`AT_ANGLE_EXACT_LIMIT`), so the plane is the remainder's to far below the same-point
/// tolerance here, and it builds without a warning.
#[test]
fn plane_at_angle_past_a_million_degrees_builds_the_plane_of_its_remainder() {
    let mut s = crate::session();
    let axis = json!({"origin": [10, 0, 5], "dir": [0, 1, 0]});
    // 1000001 = 2777 * 360 + 281, 3600000 = 10000 * 360, 1e8 = 277777 * 360 + 280,
    // 1.72e8 = 477777 * 360 + 280.
    let cases = [
        ("1000001 deg", "281 deg"),
        ("-1000001 deg", "-281 deg"),
        ("3600000 deg", "0 deg"),
        ("-3600000 deg", "0 deg"),
        ("1e6 deg", "280 deg"),
        ("1e7 deg", "280 deg"),
        ("1e8 deg", "280 deg"),
        ("1.72e8 deg", "280 deg"),
    ];
    for (idx, (angle, remainder)) in cases.into_iter().enumerate() {
        let big = run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": angle, "name": format!("Big{idx}")}));
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": axis, "angle": remainder, "name": format!("Rem{idx}")}));
        let big_id = big["feature"].as_u64().unwrap();
        assert_eq!(feature_notes(&s, big_id), (None, None), "{angle}");
        let (got, want) = (plane(&s, &format!("Big{idx}")), plane(&s, &format!("Rem{idx}")));
        assert!(
            same_point(got.origin, want.origin) && same_point(got.x, want.x) && same_point(got.y, want.y),
            "{angle} vs {remainder}: {got:?} vs {want:?}"
        );
    }
}

/// An angle too large for its stored value to stand for the typed one (past 1.72e8 deg) builds
/// the plane it always built, as an older design holds it too, and says so with the angle. Only
/// a value that is not a finite number is refused.
#[test]
fn plane_at_angle_too_large_to_be_exact_builds_as_before_and_warns() {
    use solidcraft_doc::{Document, expr::Kind};
    let mut s = crate::session();
    let vals = std::collections::BTreeMap::new();
    // About world Y through the origin, XY's x axis turns to (cos a, 0, -sin a) and y stays Y:
    // the plane as it was built before this check, from the stored angle `a`.
    let as_before = |angle: &str| {
        let a = Document::eval_in(&vals, angle, Kind::Angle).unwrap();
        (Vec3::ZERO, Vec3::new(a.det_cos(), 0.0, -a.det_sin()), Vec3::Y)
    };
    let cases = [
        ("1e308 deg", "1.000e308 deg"),
        ("-1e308 deg", "-1.000e308 deg"),
        ("1e308 rad", "1.000e308 rad"),
        ("1e9 deg", "1.000e9 deg"),
        ("1.721e8 deg", "1.721e8 deg"),
    ];
    for (idx, (angle, shown)) in cases.into_iter().enumerate() {
        for direction_only in [false, true] {
            let name = format!("Huge{idx}{}", if direction_only { "D" } else { "" });
            let mut params = json!({"base": "XY", "axis": "Y", "angle": angle, "name": name});
            if direction_only {
                params["direction_only"] = json!(true);
            }
            let id = run(&mut s, "construct.plane.at_angle", params)["feature"].as_u64().unwrap();
            let (warning, error) = feature_notes(&s, id);
            assert_eq!(error, None, "{angle}");
            let warning = warning.unwrap_or_else(|| panic!("{angle}: no warning"));
            assert!(warning.contains("too large to be held exactly") && warning.contains(shown), "{angle}: {warning}");
            let (origin, x, y) = as_before(angle);
            let got = plane(&s, &name);
            assert!(same_point(got.origin, origin) && same_point(got.x, x) && same_point(got.y, y), "{name} {angle}: {got:?}");
        }
    }

    // A design saved with such an angle opens and rebuilds to the same planes and warnings.
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    for f in s.doc.features.iter() {
        assert_eq!(feature_notes(&reopened, f.id), feature_notes(&s, f.id), "{}", f.name);
        let (a, b) = (plane(&reopened, &f.name), plane(&s, &f.name));
        assert!(same_point(a.origin, b.origin) && same_point(a.x, b.x) && same_point(a.y, b.y), "{}: {a:?} vs {b:?}", f.name);
    }

    // A parameter edited past the limit: the edit goes through, the plane and what is built on
    // it rebuild, and the plane warns with the value the parameter now has.
    run(&mut s, "parameters.add", json!({"name": "tilt", "expression": "45 deg"}));
    let tilt =
        run(&mut s, "construct.plane.at_angle", json!({"base": "XY", "axis": "Y", "angle": "tilt", "name": "Tilt"}))["feature"].as_u64().unwrap();
    run(&mut s, "sketch.create", json!({"plane": "Tilt", "name": "Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [5, 0], "p1": [10, 5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": "Y", "angle": "360 deg", "body_name": "Turned"}));
    assert_eq!(feature_notes(&s, tilt), (None, None));
    run(&mut s, "parameters.change", json!({"name": "tilt", "expression": "1e308 deg"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let warning = feature_notes(&s, tilt).0.unwrap_or_else(|| panic!("Tilt: no warning"));
    assert!(warning.contains("1.000e308 deg") && warning.contains("past 1.720e8 deg") && warning.contains("1e-9 rad"), "{warning}");

    // Not a finite number: refused, the design unchanged.
    for angle in ["1e308 rad * 10", "-1e308 rad * 10"] {
        let before = s.doc.to_json();
        let error = s.execute("construct.plane.at_angle", &json!({"base": "XY", "axis": "Y", "angle": angle})).unwrap_err().to_string();
        assert!(error.contains("finite"), "{angle}: {error}");
        assert_eq!(s.doc.to_json(), before, "{angle}");
    }
}

/// A construction plane named like an origin plane, as an older saved design can hold.
fn legacy_plane_name(s: &mut Session, id: u64, name: &str) {
    s.doc_mut().feature_mut(id).unwrap().name = name.to_string();
}

#[test]
fn construction_planes_cannot_take_origin_plane_names() {
    let mut s = crate::session();
    let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
    let id = made["feature"].as_u64().unwrap();
    for alias in ["XY", "XZ", "YZ", "Top", "Front", "Right", " top ", "xz"] {
        let before = s.doc.to_json();
        let history = s.undo.len();
        let created = s.execute("construct.plane.offset", &json!({"base":"XY","offset":10,"name":alias})).unwrap_err();
        assert!(created.to_string().contains("reserved for an origin plane"), "{created}");
        let renamed = s.execute("timeline.rename", &json!({"feature":id,"name":alias})).unwrap_err();
        assert!(renamed.to_string().contains("reserved for an origin plane"), "{renamed}");
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), history);
    }
    // Other features may still use the names; only a plane parameter could confuse them.
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.rename", json!({"feature":"Sketch1","name":"Top"}));
    run(&mut s, "timeline.rename", json!({"feature":id,"name":"Topside"}));
}

#[test]
fn ambiguity_error_names_the_other_origin_alias() {
    for (name, other) in [("Top", "XY"), ("XY", "Top"), ("Front", "XZ"), ("XZ", "Front"), ("Right", "YZ"), ("YZ", "Right")] {
        let mut s = crate::session();
        let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
        legacy_plane_name(&mut s, made["feature"].as_u64().unwrap(), name);
        let error = s.execute("sketch.create", &json!({"plane":name})).unwrap_err().to_string();
        assert!(error.contains(&format!("use `{other}` for the origin plane")), "{error}");
        // The suggested alias is unambiguous and reaches the origin plane.
        run(&mut s, "sketch.create", json!({"plane":other}));
        let inspected = run(&mut s, "sketch.inspect", json!({}));
        assert_eq!(inspected["plane"]["origin"], json!([0.0, 0.0, 0.0]));
    }
}

/// An offset plane through a point instead of at a distance: parallel to its base, through a
/// vertex, a sketch point or a construction point, and moving with the point.
#[test]
fn offset_plane_through_a_point_follows_the_point() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    // Through the box's top corner, parallel to XY: the top face's plane.
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "through": {"vertex": [40, 30, 20]}, "name": "Lid"}));
    let lid = plane(&s, "Lid");
    assert!(parallel(lid.normal(), Vec3::Z) && near(lid.origin, Vec3::new(0.0, 0.0, 20.0)), "{lid:?}");
    // Through a point of a sketch on XZ, parallel to the box's side face at x = 40.
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XZ"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.point", json!({"point": [70, 5], "id": "mark"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [40, 15, 10]}, "through": {"sketch": sketch, "point": "mark"}, "name": "Side"}));
    let side = plane(&s, "Side");
    assert!(parallel(side.normal(), Vec3::X) && on_plane(&side, Vec3::new(70.0, 9.0, 3.0)), "{side:?}");
    // Through a construction point, parallel to another construction plane.
    run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [0, 30, 20]}, "name": "Corner"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XZ", "offset": 5, "name": "Fore"}));
    run(&mut s, "construct.plane.offset", json!({"base": "Fore", "through": {"construct_point": "Corner"}, "name": "Back"}));
    let back = plane(&s, "Back");
    assert!(parallel(back.normal(), Vec3::Y) && on_plane(&back, Vec3::new(3.0, 30.0, 7.0)), "{back:?}");
    // The box gets taller: the planes through its corners follow.
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(on_plane(&plane(&s, "Lid"), Vec3::new(1.0, 2.0, 50.0)), "{:?}", plane(&s, "Lid"));
    assert!(on_plane(&plane(&s, "Back"), Vec3::new(1.0, 30.0, 2.0)), "{:?}", plane(&s, "Back"));
    // Saved and opened again, the planes come back where they were.
    let restored = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::unit::session_with_doc(restored.into());
    cold.refresh();
    assert!(near(plane(&cold, "Lid").origin, plane(&s, "Lid").origin));
    assert!(near(plane(&cold, "Side").origin, plane(&s, "Side").origin));
    // A distance and a point at once is refused.
    assert!(s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 5, "through": {"vertex": [0, 0, 0]}})).is_err());
}

#[test]
fn offset_plane_redefine_maps_world_geometry_into_its_owning_component() {
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}));
    let base = json!({"origin":[0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]});
    let made = run(&mut s, "construct.plane.offset", json!({"base":base,"offset":5,"name":"Side"}));
    let id = made["feature"].as_u64().unwrap();
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base: saved, .. } } = s.doc.feature(id).unwrap().kind.clone() else {
        panic!("offset plane");
    };
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"CONSTRUCT.PLANE.OFFSET","params":{"base":base,"offset":9}}));
    let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base: edited, .. } } = &s.doc.feature(id).unwrap().kind else {
        panic!("offset plane");
    };
    assert_eq!(edited, &saved, "the explicit base returns to the feature's local frame");
    assert!(near(plane(&s, "Side").origin, Vec3::X * 9.));
    assert!(near(plane(&s, "Side").normal(), Vec3::X));
    run(&mut s, "timeline.redefine", json!({"feature":id,"command":"construct.plane.offset","params":{"base":base,"through":{"point":[17,20,30]}}}));
    assert!(near(plane(&s, "Side").origin, Vec3::X * 17.));
    assert!(near(plane(&s, "Side").normal(), Vec3::X));
    assert_eq!(s.active_component, 0);
}

/// Hiding the placement a component is shown at hides its construction geometry too, as it
/// hides its bodies and sketches.
#[test]
fn hiding_an_occurrence_hides_its_construction_geometry() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "5 mm", "name": "Shelf"}));
    run(&mut s, "construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "name": "Spine"}));
    run(&mut s, "construct.point.three_planes", json!({"a": "XY", "b": "XZ", "c": "YZ", "name": "Pin"}));
    let component = s.doc.features.iter().find(|f| f.name == "Shelf").map(|f| f.component).unwrap();
    assert_ne!(component, 0);
    let path = s.doc.first_path(component);
    run(&mut s, "component.activate", json!({"component": 0}));
    for name in ["Shelf", "Spine", "Pin"] {
        assert!(s.construction_visible(name), "{name}");
    }
    run(&mut s, "browser.visibility", json!({"paths": [path], "visible": false}));
    for name in ["Shelf", "Spine", "Pin"] {
        assert!(!s.construction_visible(name), "{name} shows in a hidden placement");
    }
}

/// #10127: an axis and a point built on a component's cylinder turn with it when Move/Copy
/// turns the cylinder, as its faces do. One also pinned to a fixed point stays where it is.
#[test]
fn construction_on_a_moved_body_moves_with_it() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Pin"], "component": "Part"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 20]}, "name": "PinTop"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "PinTop"}, "b": {"point": [0, 50, 20]}, "name": "Tether"}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
    // A quarter turn about Y through the origin, then 10 mm along X: the top centre (0, 0, 20)
    // goes to (30, 0, 0), and the cylinder's axis lies along X.
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [10, 0, 0], "axis": [0, 1, 0], "angle": "90 deg"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(30.0, 0.0, 0.0)), "{o:?} {d:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(30.0, 0.0, 0.0)), "{:?}", point(&s, "PinTop"));
    let (o, d) = axis(&s, "Tether");
    assert!(on_line(o, d, Vec3::new(0.0, 0.0, 20.0)) && on_line(o, d, Vec3::new(0.0, 50.0, 20.0)), "{o:?} {d:?}");
}

/// `view.plane_size` is one undo step saved with the design; `extent: null` undoes the size.
#[test]
fn a_construction_plane_keeps_the_size_it_is_given() {
    let mut s = part();
    let made = run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":5,"name":"Lid"}));
    let id = made["feature"].as_u64().unwrap_or_else(|| s.doc.find_feature("Lid").unwrap().id);
    let undo = s.undo.len();
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":[-5,-2,45,32]}));
    assert_eq!(s.doc.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
    assert_eq!(s.undo.len(), undo + 1);
    let saved = s.doc.to_json();
    let back = solidcraft_doc::Document::from_json(&saved).unwrap();
    assert_eq!(back.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
    assert!(near(plane(&s, "Lid").origin, Vec3::new(0.0, 0.0, 5.0)));
    for bad in [
        json!({"plane":"Lid","extent":[0,0,0,10]}),
        json!({"plane":"Lid","extent":[0,0,10]}),
        json!({"plane":"Nope","extent":[0,0,1,1]}),
        json!({"plane":"Lid","extent":[0,0,1e9,1]}),
        json!({"plane":"Lid"}),
        json!({"plane":"Lid","extent":[-5,-2,45,32]}),
    ] {
        assert!(s.execute("view.plane_size", &bad).is_err(), "{bad}");
    }
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.plane_extents.is_empty());
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":null}));
    assert!(s.doc.plane_extents.is_empty());
    // Deleting a plane drops its size; undo brings both back.
    run(&mut s, "view.plane_size", json!({"plane":"Lid","extent":[-5,-2,45,32]}));
    run(&mut s, "timeline.delete", json!({"feature":"Lid"}));
    assert!(s.doc.plane_extents.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.plane_extents.get(&id), Some(&[-5.0, -2.0, 45.0, 32.0]));
}

/// #6074: a tangent plane on a face that is not a plane, cylinder, cone, sphere or torus, here
/// a sheet extruded from a spline. The spline's control points (0, 0), (10, 0), (20, 0),
/// (30, 30) make one cubic Bézier with x = 30t and y = 30t³, so the wall is y = x³/900 for
/// every z, its slope is x²/300 and its normal runs along (-x²/300, 1, 0).
#[test]
fn plane_tangent_to_a_spline_wall_takes_its_exact_normal() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let cubic = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 30]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Curve", "curves": [cubic], "distance": 10, "body_name": "Wall"}));
    let wall = |x: f64| (x * x * x / 900.0, Vec3::new(-x * x / 300.0, 1.0, 0.0));
    let touches = |t: &Plane, x: f64| {
        let (y, n) = wall(x);
        // The plane's origin is the touching point: on the wall itself, not only on the plane.
        parallel(t.normal(), n) && (t.origin.x - x).abs() < 1e-6 && (t.origin.y - y).abs() < 1e-6
    };
    // At x = 15: y = 3.75 and the slope is 0.75, so the normal runs along (-0.6, 0.8, 0). The
    // plane faces the side the wall does: a Surface Extrude's wall faces its curve's direction
    // crossed with the sketch normal, (0.8, 0.6, 0) × Z = (0.6, -0.8, 0).
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15, 3.75, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(touches(&t, 15.0) && near(t.normal(), Vec3::new(0.6, -0.8, 0.0)), "{t:?}");
    // A pick 0.02 mm off the wall along that normal, as one on the display mesh is: the same
    // plane, through the wall and not through the pick.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15.0 - 0.012, 3.75 + 0.016, 5]}, "name": "Off"}));
    let off = plane(&s, "Off");
    assert!(touches(&off, 15.0), "{off:?}");
    // `at` moves the touching point along the face: at x = 24, y = 15.36 and the slope is 1.92.
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [15, 3.75, 5]}, "at": [24, 15.36, 2], "name": "At"}));
    let at = plane(&s, "At");
    assert!(touches(&at, 24.0) && (at.origin.z - 2.0).abs() < 1e-6, "{at:?}");

    // A reference turns the plane about a round face's axis, which this face has not: refused
    // with that reason, and nothing is added.
    for extra in [json!({"reference": {"plane": "XZ"}}), json!({"reference": {"plane": "XZ"}, "angle": "30 deg"})] {
        let mut p = json!({"face": {"face": [15, 3.75, 5]}, "name": "R"});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let err = s.execute("construct.plane.tangent", &p).expect_err("no axis to turn about").to_string();
        assert!(err.contains("reference") && err.contains("cylinder, cone, sphere or torus"), "{err}");
    }
    assert!(construction_planes(&s).iter().all(|p| p.1 != "R"));
}

/// #6074 on a solid: the wall of an extruded ellipse x²/400 + y²/100 = 1. Its outward normal is
/// the gradient (x/200, y/50, 0); at (12, 8), a point of the ellipse (0.36 + 0.64 = 1), that is
/// (0.06, 0.16, 0), along (3, 8, 0). The plane faces out of the material, as it does on a
/// cylinder.
#[test]
fn plane_tangent_to_an_elliptic_wall_faces_out_of_the_solid() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Oval"}));
    run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [20, 0], "minor_radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Oval", "distance": 10, "body_name": "Post"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [12, 8, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    let out = Vec3::new(3.0, 8.0, 0.0);
    assert!(parallel(t.normal(), out) && t.normal().dot(out) > 0.0 && near(t.origin, Vec3::new(12.0, 8.0, 5.0)), "{t:?}");
}

/// #6074 on a loft: between the line (0, 0, 0)…(10, 0, 0) and the line (0, 0, 10)…(10, 10, 10)
/// a loft of two sections is ruled, S(u, v) = (10u, 10uv, 10v): the saddle y = xz/10. Its normal
/// runs along the gradient of xz/10 - y, (z/10, -1, x/10); at (5, 2.5, 5) that is
/// (0.5, -1, 0.5), along (1, -2, 1).
#[test]
fn plane_tangent_to_a_loft_face() {
    let mut s = crate::session();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Upper"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "A"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["a"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "Upper", "name": "B"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 10]], "ids": ["b"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.loft", json!({"sections": [{"sketch": "A", "curves": ["a"]}, {"sketch": "B", "curves": ["b"]}], "body_name": "Saddle"}));
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [5, 2.5, 5]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), Vec3::new(1.0, -2.0, 1.0)) && near(t.origin, Vec3::new(5.0, 2.5, 5.0)), "{t:?}");
}

/// A Move's `carry` takes along an axis held by fixed points (a Center Pole), and its `leave`
/// keeps one built on the body where it was; both survive a reopen.
#[test]
fn move_carries_and_leaves_the_constructions_it_lists() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 20]}, "name": "Pole"}));
    let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap();
    run(&mut s, "solid.move", json!({"bodies": [body], "translate": [30, 0, 0], "carry": ["Pole"], "leave": ["PinAxis"]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let check = |s: &Session| {
        let (o, d) = axis(s, "Pole");
        assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(30.0, 0.0, 0.0)), "the pole went with the pin: {o:?} {d:?}");
        let (o, d) = axis(s, "PinAxis");
        assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::ZERO), "the pin axis stayed: {o:?} {d:?}");
    };
    check(&s);
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    check(&cold);
    let error = s.execute("solid.move", &json!({"bodies": ["Pin"], "carry": ["Nope"]})).unwrap_err();
    assert!(error.to_string().contains("no feature `Nope`"), "{error}");
}

/// A carried axis built on a body in another frame is moved once (#16517 review): one Move of a
/// root block and a pin in a turned component is split into a move per frame, and the later
/// move, which moves the pin, leaves the axis the first one already carried.
#[test]
fn a_split_move_carries_an_axis_once() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [45, 0, 10]}, "name": "PinAxis"}));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 0.0, 0.0)), "{o:?} {d:?}");
    run(&mut s, "solid.move", json!({"bodies": ["Block", "Pin"], "translate": [0, 3, 0], "carry": ["PinAxis"]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(40.0, 3.0, 0.0)), "the axis moved once, with the pin: {o:?} {d:?}");
}

/// A Move in one component that carries that component's pole along with a body of another
/// component is evaluated again when the pole's component turns (#16517 review): the carried
/// pole stands where a cold rebuild puts it, not where the cache last left it.
#[test]
fn a_carried_pole_follows_its_component_turning_as_a_cold_rebuild_does() {
    let mut s = crate::session();
    run(&mut s, "component.create", json!({"name": "B", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "center": [20, 0, 5], "body_name": "Pin"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "B:1", "translate": [0, 15, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "A", "grounded": false}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [20, 0, 0]}, "b": {"point": [20, 0, 20]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "translate": [30, 0, 0], "carry": ["Pole"]}));
    run(&mut s, "occurrence.move", json!({"occurrence": "A:1", "axis": [0, 0, 1], "angle": "90 deg", "translate": [5, 0, 0]}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let (o, d) = axis(&s, "Pole");
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    let (co, cd) = axis(&cold, "Pole");
    assert!(parallel(d, cd) && on_line(o, d, co), "cached {o:?} {d:?}, cold {co:?} {cd:?}");
}

/// A name in `carry` is found by its exact name before the feature id it reads as (#20139
/// review): a pole named after another pole's id is the one carried.
#[test]
fn carry_finds_a_name_before_the_id_it_reads_as() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [5, 5, 0]}, "b": {"point": [5, 5, 10]}, "name": "First"}));
    let first = s.doc.features.last().unwrap().id;
    let named = first.to_string();
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [15, 15, 0]}, "b": {"point": [15, 15, 10]}, "name": named}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [30, 0, 0], "carry": [named]}));
    let (o, d) = axis(&s, &named);
    assert!(on_line(o, d, Vec3::new(45.0, 15.0, 0.0)), "the pole named {named} went with the block: {o:?} {d:?}");
    let (o, d) = axis(&s, "First");
    assert!(on_line(o, d, Vec3::new(5.0, 5.0, 0.0)), "feature {first} stayed: {o:?} {d:?}");
}

/// A carried pole's suppression reaches the Move that carries it (#20140 review): suppressed and
/// unsuppressed again, the pole stands where the Move put it, as a cold rebuild puts it, not where
/// it was drawn. Deleting the pole leaves the Move working, with nothing to carry.
#[test]
fn a_carried_pole_unsuppressed_or_deleted_keeps_the_move_right() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Block"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [10, 10, 0]}, "b": {"point": [10, 10, 10]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["Block"], "translate": [30, 0, 0], "carry": ["Pole"], "name": "Shift"}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pole", "suppressed": true}));
    run(&mut s, "timeline.suppress", json!({"feature": "Pole", "suppressed": false}));
    let (o, d) = axis(&s, "Pole");
    assert!(on_line(o, d, Vec3::new(40.0, 10.0, 0.0)), "the pole went with the block again: {o:?} {d:?}");
    let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
    let mut cold = crate::session_new(reopened);
    cold.refresh();
    let (co, cd) = axis(&cold, "Pole");
    assert!(parallel(d, cd) && on_line(o, d, co), "cached {o:?} {d:?}, cold {co:?} {cd:?}");
    run(&mut s, "timeline.delete", json!({"feature": "Pole"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let block = run(&mut s, "inspect.measure", json!({"bodies": ["Block"]}))["bodies"][0]["bbox"]["min"].clone();
    assert_eq!(block, json!([30.0, 0.0, 0.0]), "the block still moves");
}

/// A copied Move carries the copied pole, not the original (#20139 review): Paste New of a
/// component remaps `carry` to the pole copied with it.
#[test]
fn a_pasted_move_carries_its_own_copy_of_the_pole() {
    use solidcraft_doc::FeatureKind;
    let mut s = crate::session();
    let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
    let cid = c["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "ArmBody"}));
    run(&mut s, "construct.axis.two_points", json!({"a": {"point": [10, 10, 0]}, "b": {"point": [10, 10, 10]}, "name": "Pole"}));
    run(&mut s, "solid.move", json!({"bodies": ["ArmBody"], "translate": [30, 0, 0], "carry": ["Pole"]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let pasted = run(&mut s, "component.paste_new", json!({"component": cid, "translate": [0, 50, 0]}));
    let new = pasted["component"].as_u64().expect("the pasted component");
    assert_ne!(new, cid, "{pasted}");
    let in_new = |kind: fn(&FeatureKind) -> bool| s.doc.features.iter().filter(|f| f.component == new && kind(&f.kind)).collect::<Vec<_>>();
    let poles = in_new(|k| matches!(k, FeatureKind::ConstructionAxis { .. }));
    let moves = in_new(|k| matches!(k, FeatureKind::Move { .. }));
    let carry = match &moves[0].kind {
        FeatureKind::Move { carry, .. } => carry.clone(),
        _ => Vec::new(),
    };
    assert_eq!(carry, vec![solidcraft_doc::FeatureId(poles[0].id)], "the copy carries its own pole");
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// #11469: a tangent plane picked on an inserted STL said only "no face at …", as if the pick
/// had missed. A mesh body has no faces to pick; the error says the pick lies on one and what
/// gives it faces (Convert Mesh), and a pick in empty space keeps the plain message.
#[test]
fn plane_tangent_on_a_mesh_body_says_it_has_no_faces() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-tangent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cube.stl");
    let mut cube = crate::session();
    run(&mut cube, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Cube"}));
    run(&mut cube, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let mesh = s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("a mesh body");

    let on = s.execute("construct.plane.tangent", &json!({"face": {"face": [10, 10, 20]}, "name": "T"})).expect_err("a mesh has no face").to_string();
    assert!(on.contains(&mesh) && on.contains("mesh") && on.contains("Convert Mesh"), "{on}");
    let off = s.execute("construct.plane.tangent", &json!({"face": {"face": [100, 100, 100]}, "name": "T"})).expect_err("nothing there").to_string();
    assert!(off.contains("no face at") && !off.contains("Convert Mesh"), "{off}");
}

/// #11469, the converted path the report followed ("convert STL to body"): a finely tessellated
/// cylinder 200 mm tall, inserted as STL and converted, takes a tangent plane on a facet at the
/// picked point, with the facet's normal.
#[test]
fn plane_tangent_on_a_converted_mesh_facet() {
    let dir = std::env::temp_dir().join(format!("solidcraft-mesh-converted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let stl = dir.join("cyl.stl");
    let mut src = crate::session();
    run(&mut src, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 60, "height": 200, "body_name": "Cyl"}));
    run(&mut src, "file.export", json!({"path": stl.to_string_lossy()}));
    let mut s = crate::session();
    run(&mut s, "file.insert_mesh", json!({"path": stl.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let (name, mesh) =
        s.world_state().unwrap().bodies.iter().find(|b| b.body.is_mesh()).map(|b| (b.name.clone(), b.body.clone())).expect("a mesh body");
    // A side facet's centroid and normal, read from the mesh before it is converted.
    let (pos, tris) = mesh.triangle_mesh().unwrap();
    let (c, n) = tris
        .iter()
        .filter_map(|t| {
            let [a, b, c] = t.map(|i| pos[i as usize]);
            let n = (b - a).cross(c - a).normalized()?;
            (n.z.abs() < 1e-6).then(|| ((a + b + c) * (1.0 / 3.0), n))
        })
        .next()
        .expect("a side facet");
    run(&mut s, "mesh.convert", json!({"body": name, "tolerance": "0.01 mm"}));
    assert!(!s.world_state().unwrap().bodies.iter().any(|b| b.body.is_mesh()), "converted");
    run(&mut s, "construct.plane.tangent", json!({"face": {"face": [c.x, c.y, c.z]}, "name": "T"}));
    let t = plane(&s, "T");
    assert!(parallel(t.normal(), n) && on_plane(&t, c), "{t:?} vs facet at {c:?} normal {n:?}");
}

/// A feature named exactly like a component origin item stays reachable: at every resolver that
/// takes a name the feature wins over the datum key (the #9128 mistake the plan calls out).
/// Without the feature the same pick is the component origin's, saved as its datum.
#[test]
fn feature_named_like_a_datum_key_stays_reachable() {
    let mut s = crate::session();
    let made = run(&mut s, "component.create", json!({"name": "Child", "grounded": false}));
    let child = made["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence": child, "translate": [100, 0, 0]}));
    let key = crate::origins::key(&[child], "X");
    run(&mut s, "construct.axis.two_planes", json!({"a": "XY", "b": "XZ", "name": key}));
    // The name resolves the feature, not a frozen line of the origin axis it is spelled like.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": key}, "name": "P"}));
    let f = s.doc.features.iter().find(|f| f.name == "P").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Perpendicular { line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    let solidcraft_doc::construct::GeoRef::Axis { feature } = line.as_ref() else { panic!("{:?}", line) };
    assert_eq!(feature.0, s.doc.find_feature(&key).unwrap().id);
    // Without the feature the same pick is the component origin axis, saved as its datum: it
    // follows the placement instead of staying where it was picked.
    run(&mut s, "construct.plane.perpendicular", json!({"plane": "XY", "line": {"axis": crate::origins::key(&[child], "Y")}, "name": "Q"}));
    let f = s.doc.features.iter().find(|f| f.name == "Q").unwrap();
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane: solidcraft_doc::PlaneRef::Perpendicular { line, .. } } = &f.kind else {
        panic!("{:?}", f.kind)
    };
    let solidcraft_doc::construct::GeoRef::Datum { datum } = line.as_ref() else { panic!("{:?}", line) };
    assert_eq!(datum.item, solidcraft_doc::construct::DatumItem::Y);
    assert_eq!(datum.path, vec![child]);
}

/// Plane, Axis and Point build with the first method of their family that takes the references:
/// the feature is that method's own, and the reply names it.
#[test]
fn plane_axis_and_point_build_with_the_first_method_that_takes_the_references() {
    let mut s = part();
    let top = json!({"face": [20, 15, 20]});
    let x_edge = json!({"edge": [20, 0, 0]});
    let corner = json!({"vertex": [40, 30, 20]});
    let cases = [
        ("construct.plane", json!({"refs": [top], "with": {"offset": 5, "name": "Lid"}}), "construct.plane.offset"),
        ("construct.plane", json!({"refs": [corner, {"plane": "XY"}], "with": {"name": "Corner"}}), "construct.plane.offset"),
        ("construct.plane", json!({"refs": [{"plane": "XY"}, top], "with": {"name": "Mid"}}), "construct.plane.midplane"),
        ("construct.plane", json!({"refs": [{"axis": "Z"}], "with": {"angle": "90 deg", "name": "Upright"}}), "construct.plane.at_angle"),
        (
            "construct.plane",
            json!({"refs": [{"plane": "XY"}, {"axis": "X"}], "with": {"angle": "90 deg", "name": "Turned"}}),
            "construct.plane.at_angle",
        ),
        (
            "construct.plane",
            json!({"refs": [{"point": [0, 0, 7]}, {"point": [1, 0, 7]}, {"point": [0, 1, 7]}], "with": {"name": "Three"}}),
            "construct.plane.three_points",
        ),
        ("construct.axis", json!({"refs": [{"face": [65, 0, 5]}], "with": {"name": "Bore"}}), "construct.axis.through_cylinder"),
        ("construct.axis", json!({"refs": [{"plane": "XZ"}, {"plane": "YZ"}], "with": {"name": "Meet"}}), "construct.axis.two_planes"),
        ("construct.point", json!({"refs": [corner], "with": {"name": "Tip"}}), "construct.point.vertex"),
        (
            "construct.point",
            json!({"refs": [{"plane": "XY"}, {"plane": "XZ"}, {"plane": "YZ"}], "with": {"name": "Zero"}}),
            "construct.point.three_planes",
        ),
        ("construct.point", json!({"refs": [x_edge], "with": {"t": 0.5, "name": "Half"}}), "construct.point.along_path"),
    ];
    for (id, p, method) in cases {
        let features = s.doc.features.len();
        assert_eq!(run(&mut s, id, p.clone())["method"], method, "{id} {p}");
        assert_eq!(s.doc.features.len(), features + 1, "{id} {p}: one feature, the method's own");
    }
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let lid = plane(&s, "Lid");
    assert!(parallel(lid.normal(), Vec3::Z) && on_plane(&lid, Vec3::new(1.0, 1.0, 25.0)), "{lid:?}");
    let corner_plane = plane(&s, "Corner");
    assert!(on_plane(&corner_plane, Vec3::new(1.0, 1.0, 20.0)), "{corner_plane:?}");
    let mid = plane(&s, "Mid");
    assert!(on_plane(&mid, Vec3::new(1.0, 1.0, 10.0)), "{mid:?}");
    let turned = plane(&s, "Turned");
    assert!(parallel(turned.normal(), Vec3::Y), "{turned:?}");
    let upright = plane(&s, "Upright");
    assert!(parallel(upright.normal(), Vec3::X) && on_plane(&upright, Vec3::Z), "{upright:?}");
    let three = plane(&s, "Three");
    assert!(on_plane(&three, Vec3::new(5.0, 5.0, 7.0)), "{three:?}");
    let (o, d) = axis(&s, "Bore");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::new(60.0, 0.0, 3.0)), "{o:?} {d:?}");
    let (o, d) = axis(&s, "Meet");
    assert!(parallel(d, Vec3::Z) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    assert!(near(point(&s, "Tip"), Vec3::new(40.0, 30.0, 20.0)));
    assert!(near(point(&s, "Zero"), Vec3::ZERO));
    assert!(near(point(&s, "Half"), Vec3::new(20.0, 0.0, 0.0)), "{:?}", point(&s, "Half"));
    // One undo step takes the feature away.
    let features = s.doc.features.len();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), features - 1);
}

/// #17274: Plane with one sketch line and an angle builds a Plane at Angle through the line, square
/// to its sketch at 0 degrees. A body edge and an angle build one through the edge too (#20233).
#[test]
fn plane_at_angle_from_one_pick_builds_through_construct_plane_with_an_angle() {
    let mut s = part();
    let sketch = sketch_with_two_lines(&mut s);
    let made = run(&mut s, "construct.plane", json!({"refs": [{"sketch": sketch, "curve": "l"}], "with": {"angle": "90 deg", "name": "Flat"}}));
    assert_eq!(made["method"], "construct.plane.at_angle", "{made}");
    // A quarter turn from square to the sketch: the sketch's own plane.
    let flat = plane(&s, "Flat");
    assert!(parallel(flat.normal(), Vec3::Z) && on_plane(&flat, Vec3::new(7.0, 3.0, 0.0)), "{flat:?}");
    // The box's top front edge: the plane holds the edge.
    let made = run(&mut s, "construct.plane", json!({"refs": [{"edge": [20, 0, 20]}], "with": {"angle": 0, "name": "Fore"}}));
    assert_eq!(made["method"], "construct.plane.at_angle", "{made}");
    let fore = plane(&s, "Fore");
    assert!(on_plane(&fore, Vec3::new(5.0, 0.0, 20.0)) && on_plane(&fore, Vec3::new(35.0, 0.0, 20.0)), "{fore:?}");
    // Without an angle, one line is still a plane along the path.
    let made = run(&mut s, "construct.plane", json!({"refs": [{"sketch": sketch, "curve": "l"}], "with": {"name": "Along"}}));
    assert_eq!(made["method"], "construct.plane.along_path", "{made}");
}

/// References no method builds from, and a `with` key no method takes, are refused and leave the
/// design as it was.
#[test]
fn plane_axis_and_point_refuse_references_no_method_takes() {
    let mut s = part();
    let before = (*s.doc).clone();
    for (id, p) in [
        ("construct.plane", json!({"refs": [{"point": [0, 0, 0]}, {"point": [1, 0, 0]}]})),
        ("construct.plane", json!({"refs": [{"plane": "XY"}, {"plane": "XZ"}], "with": {"bogus": 1}})),
        ("construct.axis", json!({"refs": [{"vertex": [40, 30, 20]}]})),
        ("construct.point", json!({"refs": [{"plane": "XY"}]})),
        ("construct.plane", json!({"refs": []})),
    ] {
        assert!(s.execute(id, &p).is_err(), "{id} {p}");
        assert_eq!(*s.doc, before, "{id} {p}: a refusal changes nothing");
    }
}

/// #12022: a plane made of picks, made in a moved component, goes through its picks in the
/// world, whichever constructor makes it (Plane Through Axis and Point left its point unmapped).
#[test]
fn planes_made_of_picks_in_a_moved_component_go_through_their_world_picks() {
    let cases = [
        ("construct.plane.axis_point", json!({"axis":{"axis":"Mast"},"point":{"point":[60,5,7]},"name":"F"})),
        ("construct.plane.three_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"c":{"point":[60,5,7]},"name":"F"})),
    ];
    for (cmd, params) in cases {
        let mut s = crate::session();
        run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
        run(&mut s, "occurrence.move", json!({"occurrence":"Part:1","translate":[50,0,3]}));
        run(&mut s, "construct.axis.two_points", json!({"a":{"point":[50,0,0]},"b":{"point":[50,0,10]},"name":"Mast"}));
        run(&mut s, cmd, params);
        let pl = plane(&s, "F");
        for p in [Vec3::new(50.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 10.0), Vec3::new(60.0, 5.0, 7.0)] {
            assert!(on_plane(&pl, p), "{cmd}: {p:?} on {pl:?}");
        }
    }
}

/// Snap points (#11228): a construction built from an edge's middle or a hole's centre keeps it
/// as a reference on that edge or face, so it follows the model.
#[test]
fn snapped_centres_and_middles_follow_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 4, "height": "h + 2 mm", "operation": "cut"}));
    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    let top_front = json!({"type": "edge", "at": [10, 0, 20]});
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_front, "middle", [20.0, 0.0, 20.0]), "name": "Mid"}));
    // The hole's wall: the centre of its top end, not its bottom one.
    let wall = json!({"type": "face", "at": [24, 15, 10]});
    run(&mut s, "construct.point.vertex", json!({"point": snap(wall, "centre", [20.0, 15.0, 20.0]), "name": "Top"}));
    let side = json!({"type": "edge", "at": [40, 5, 20]});
    run(&mut s, "construct.axis.two_points", json!({"a": snap(side, "middle", [40.0, 15.0, 20.0]), "b": {"vertex": [0, 0, 0]}, "name": "Diag"}));
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "50 mm"}));
    assert!(near(point(&s, "Mid"), Vec3::new(20.0, 0.0, 50.0)), "{:?}", point(&s, "Mid"));
    assert!(near(point(&s, "Top"), Vec3::new(20.0, 15.0, 50.0)), "{:?}", point(&s, "Top"));
    let (o, d) = axis(&s, "Diag");
    assert!(on_line(o, d, Vec3::new(40.0, 15.0, 50.0)) && on_line(o, d, Vec3::ZERO), "{o:?} {d:?}");
    // A snap point of something with none of that kind is refused when it is built.
    let bad = s.execute("construct.point.vertex", &json!({"point": snap(json!({"type": "origin"}), "middle", [0.0, 0.0, 0.0])}));
    assert!(bad.is_err() || construction_points(&s).len() == 2, "{bad:?}");
}

/// #6959: a turn about a given `origin` carries the constructions built on the body about that
/// origin too, not about the world origin, so they stay on the body.
#[test]
fn construction_on_a_body_turned_about_an_origin_turns_about_it_too() {
    let mut s = crate::session();
    run(&mut s, "solid.cylinder", json!({"radius": 5, "height": 20, "body_name": "Pin"}));
    run(&mut s, "construct.axis.through_cylinder", json!({"face": {"face": [5, 0, 10]}, "name": "PinAxis"}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [5, 0, 20]}, "name": "PinTop"}));
    // A quarter turn about Y through the top centre (0, 0, 20): that centre stays put and the
    // axis lies along X at height 20. About the world origin the top would go to (20, 0, 0).
    run(&mut s, "solid.move", json!({"bodies": ["Pin"], "origin": [0, 0, 20], "axis": [0, 1, 0], "angle": "90 deg"}));
    let errors: Vec<String> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(near(point(&s, "PinTop"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "PinTop"));
    let (o, d) = axis(&s, "PinAxis");
    assert!(parallel(d, Vec3::X) && on_line(o, d, Vec3::new(-20.0, 0.0, 20.0)), "{o:?} {d:?}");
}

/// Flat face snap points (#20677): picking the middle of an edge or the centre of a hole
/// while hovering the flat face builds construction geometry and follows the model.
#[test]
fn flat_face_edge_middle_and_hole_centre_snaps_follow_the_model() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "h", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": "h", "body_name": "Box"}));
    run(&mut s, "solid.cylinder", json!({"base": [20, 15, -1], "radius": 4, "height": "h + 2 mm", "operation": "cut"}));

    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    // Top flat face of the box at Z=10
    let top_face = json!({"type": "face", "at": [5, 5, 10]});

    // 1. Hole centre snapped by picking from the flat top face:
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_face.clone(), "centre", [20.0, 15.0, 10.0]), "name": "HoleCentre"}));

    // 2. Edge middle snapped by picking from the flat top face (front edge [0,0,10]-[40,0,10]):
    run(&mut s, "construct.point.vertex", json!({"point": snap(top_face.clone(), "middle", [20.0, 0.0, 10.0]), "name": "FaceEdgeMid"}));

    // 3. Plane offset through an edge middle snapped from a face (repro case from #20677):
    run(
        &mut s,
        "construct.plane.offset",
        json!({"base": "XY", "through": snap(top_face.clone(), "middle", [20.0, 0.0, 10.0]), "name": "OffsetPlane"}),
    );

    assert!(near(point(&s, "HoleCentre"), Vec3::new(20.0, 15.0, 10.0)), "{:?}", point(&s, "HoleCentre"));
    assert!(near(point(&s, "FaceEdgeMid"), Vec3::new(20.0, 0.0, 10.0)), "{:?}", point(&s, "FaceEdgeMid"));
    assert!(on_plane(&plane(&s, "OffsetPlane"), Vec3::new(20.0, 0.0, 10.0)));

    // Follows the model when parameters change:
    run(&mut s, "parameters.change", json!({"name": "h", "expression": "25 mm"}));
    assert!(near(point(&s, "HoleCentre"), Vec3::new(20.0, 15.0, 25.0)), "{:?}", point(&s, "HoleCentre"));
    assert!(near(point(&s, "FaceEdgeMid"), Vec3::new(20.0, 0.0, 25.0)), "{:?}", point(&s, "FaceEdgeMid"));
    assert!(on_plane(&plane(&s, "OffsetPlane"), Vec3::new(20.0, 0.0, 25.0)));
}

/// Snapping SnapAt::Centre on a spherical cap face returns the center of the sphere,
/// not the center of the circular boundary rim edge.
#[test]
fn spherical_cap_face_centre_snaps_to_sphere_centre_not_circular_rim_edge() {
    let mut s = crate::session();
    run(&mut s, "solid.sphere", json!({"radius": 10, "center": [0, 0, 0], "body_name": "Sphere"}));
    // Cut off the bottom at Z < 6 with a box to create a spherical cap with a circular rim at Z = 6
    run(&mut s, "solid.box", json!({"corner": [-15, -15, -15], "length": 30, "width": 30, "height": 21, "operation": "cut"}));

    let snap = |of: Value, kind: &str, at: [f64; 3]| json!({"type": "snap", "of": of, "kind": kind, "at": at});
    let cap_face = json!({"type": "face", "at": [0, 0, 10]});

    // Centre snap on the spherical cap must resolve to the sphere's analytic centre (0, 0, 0),
    // NOT the rim edge circle centre (0, 0, 6).
    run(&mut s, "construct.point.vertex", json!({"point": snap(cap_face, "centre", [0.0, 0.0, 10.0]), "name": "SphereCentre"}));

    let pt = point(&s, "SphereCentre");
    assert!(near(pt, Vec3::new(0.0, 0.0, 0.0)), "expected sphere centre (0, 0, 0), got {:?}", pt);
    assert!((pt.z - 6.0).abs() > 1.0, "incorrectly snapped to rim circle centre (0, 0, 6)");
}

#[test]
fn an_axis_of_planes_a_hair_from_parallel_refuses_as_parallel() {
    let mut s = part();
    let b = json!({"plane": {"origin": [0, 0, 10], "normal": [0, 2e-9, 1]}});
    let error = s.execute("construct.axis.two_planes", &json!({"a": "XY", "b": b})).unwrap_err().to_string();
    assert!(error.contains("the planes are parallel"), "{error}");
}

/// Two planes a degree apart, facing one way, take the midplane of their normals, the one that
/// tends to their parallel midplane (not the difference of the normals, which is about -Y).
#[test]
fn a_midplane_of_planes_facing_one_way_follows_their_parallel_midplane() {
    let mut s = crate::session();
    let (sin, cos) = (1.0_f64.to_radians().det_sin(), 1.0_f64.to_radians().det_cos());
    run(&mut s, "construct.plane.midplane", json!({"a": "XY", "b": {"plane": {"origin": [0, 0, 10], "normal": [0, sin, cos]}}, "name": "M"}));
    let m = plane(&s, "M");
    let half = 0.5_f64.to_radians();
    assert!(parallel(m.normal(), Vec3::new(0.0, half.det_sin(), half.det_cos())), "{m:?}");
}

/// A plane turned about an axis turns its frame with it: a quarter turn about Y takes x to -Z and keeps y.
#[test]
fn a_plane_at_an_angle_keeps_turning_its_frame() {
    let mut s = crate::session();
    run(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": "XY", "axis": {"origin": [0, 0, 0], "dir": [0, 1, 0]}, "angle": "90 deg", "name": "Turned"}),
    );
    let t = plane(&s, "Turned");
    assert!(near(t.x, Vec3::new(0.0, 0.0, -1.0)) && near(t.y, Vec3::Y), "{t:?}");
}

/// A spline edge has no centre: the centre is refused as not circular, not fitted to its drawn points.
#[test]
fn the_centre_of_a_spline_edge_is_refused_not_fitted() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Curve"}));
    let cubic = run(&mut s, "sketch.spline.control_point", json!({"points": [[0, 0], [10, 0], [20, 0], [30, 30]]}))["curves"][0]
        .as_str()
        .unwrap()
        .to_string();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "surface.extrude", json!({"sketch": "Curve", "curves": [cubic], "distance": 10, "body_name": "Wall"}));
    // The bottom edge of the wall is the cubic itself (y = x³/900 at z = 0).
    let error =
        s.execute("construct.point.center", &json!({"of": {"edge": [15, 3.75, 0]}, "name": "C"})).expect_err("a spline has no centre").to_string();
    assert!(error.contains("the edge is not circular"), "{error}");
    assert!(construction_points(&s).iter().all(|p| p.1 != "C"));
}

/// #30164: Edit Feature can make an offset plane into a plane through three points. It stays the
/// same feature, so an offset plane and a sketch built on it follow it.
#[test]
fn an_offset_plane_redefined_through_three_points_keeps_what_is_built_on_it() {
    let mut s = part();
    let datum = run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "Datum", "offset": 10, "name": "Upper"}));
    run(&mut s, "sketch.create", json!({"plane": "Datum", "name": "Profile"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Datum", "command": "construct.plane.three_points", "params": {"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 20]}}}),
    );
    let f = s.doc.find_feature("Datum").unwrap();
    assert_eq!(f.id, datum, "the same feature");
    assert!(matches!(&f.kind, crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::ThreePoints { .. } }), "{:?}", f.kind);
    assert!(on_plane(&plane(&s, "Datum"), Vec3::new(10.0, 10.0, 20.0)), "{:?}", plane(&s, "Datum"));
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(10.0, 10.0, 30.0)), "the offset plane follows: {:?}", plane(&s, "Upper"));
    assert!(s.doc.find_feature("Profile").is_some(), "the sketch stays");
}

/// #30164: Edit Feature can make an axis through two points into the axis where two planes meet.
/// It stays the same feature, so the plane square to it follows it.
#[test]
fn an_axis_redefined_where_two_planes_meet_keeps_what_is_built_on_it() {
    let mut s = part();
    let spine = run(&mut s, "construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 20]}, "name": "Spine"}))["feature"]
        .as_u64()
        .unwrap();
    run(&mut s, "construct.plane.square_to_line", json!({"line": {"axis": "Spine"}, "point": {"point": [10, 0, 5]}, "name": "Ward"}));
    run(&mut s, "timeline.redefine", json!({"feature": "Spine", "command": "construct.axis.two_planes", "params": {"a": "XY", "b": "XZ"}}));
    let f = s.doc.find_feature("Spine").unwrap();
    assert_eq!(f.id, spine, "the same feature");
    assert!(
        matches!(&f.kind, crate::doc::FeatureKind::ConstructionAxis { def: solidcraft_doc::construct::AxisDef::TwoPlanes { .. }, .. }),
        "{:?}",
        f.kind
    );
    assert!(parallel(axis(&s, "Spine").1, Vec3::new(1.0, 0.0, 0.0)), "{:?}", axis(&s, "Spine"));
    let ward = plane(&s, "Ward");
    assert!(parallel(ward.normal(), Vec3::new(1.0, 0.0, 0.0)), "the plane square to it follows: {ward:?}");
    assert!(on_plane(&ward, Vec3::new(10.0, 7.0, 3.0)), "{ward:?}");
}

/// #30164: Edit Feature can make a point at a vertex into the point where three planes meet. It
/// stays the same feature, so the axis through it follows it.
#[test]
fn a_point_redefined_where_three_planes_meet_keeps_what_is_built_on_it() {
    let mut s = part();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 20, "name": "Lid"}));
    let pin = run(&mut s, "construct.point.vertex", json!({"point": {"vertex": [40, 30, 20]}, "name": "Pin"}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.axis.two_points", json!({"a": {"construct_point": "Pin"}, "b": {"point": [40, 30, 0]}, "name": "Brace"}));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": "Pin", "command": "construct.point.three_planes", "params": {"a": "Lid", "b": "XZ", "c": "YZ"}}),
    );
    let f = s.doc.find_feature("Pin").unwrap();
    assert_eq!(f.id, pin, "the same feature");
    assert!(
        matches!(&f.kind, crate::doc::FeatureKind::ConstructionPoint { def: solidcraft_doc::construct::PointDef::ThreePlanes { .. } }),
        "{:?}",
        f.kind
    );
    assert!(near(point(&s, "Pin"), Vec3::new(0.0, 0.0, 20.0)), "{:?}", point(&s, "Pin"));
    let (origin, dir) = axis(&s, "Brace");
    for p in [Vec3::new(0.0, 0.0, 20.0), Vec3::new(40.0, 30.0, 0.0)] {
        assert!((p - origin).cross(dir).len() / dir.len() < 1e-3, "the axis through it follows: {origin:?} {dir:?}");
    }
}

/// #9015: a plane's offset or origin like `1 - w` reads the bare 1 in the design's unit, as a
/// box's corner or an extrude's distance does. In an inch design with `w` at 0.2 in, `1 - w` is
/// 0.8 in (20.32 mm), where it was 1 mm less 5.08 mm (-4.08 mm).
#[test]
fn a_planes_offset_or_origin_beside_a_parameter_is_in_the_designs_unit() {
    let inch = || {
        let mut s = crate::session();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
        s
    };
    let mut s = inch();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "1 - w", "name": "Shelf"}));
    let z = plane(&s, "Shelf").origin.z;
    assert!((z - 20.32).abs() < 1e-9, "the offset plane is at z {z}");
    // A sketch on XY offset by `1 - w`, and one on an explicit plane whose origin is at that height.
    for plane in [json!({"plane": "XY", "offset": "1 - w"}), json!({"plane": {"origin": [0, 0, "1 - w"], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})] {
        let mut s = inch();
        run(&mut s, "sketch.create", plane.clone());
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"distance": 1}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let low = m["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
        assert!((low - 20.32).abs() < 1e-6, "{plane}: the sketch's block starts at z {low}");
    }
}

/// #31221: a sketch on a box's top offset by `1 - w` in an inch design (`w` at 0.2 in): its face
/// attachment status gives the plane where the sketch is built, 0.8 in (20.32 mm) above the top,
/// not at the millimetre reading (-4.08 mm).
#[test]
fn a_sketch_on_a_face_offset_beside_a_parameter_reports_its_plane_in_the_designs_unit() {
    let mut s = crate::session();
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "0.2"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 1}));
    let m = run(&mut s, "inspect.measure", json!({}));
    let corner = |i: usize, end: &str| m["bodies"][0]["bbox"][end][i].as_f64().unwrap_or(f64::NAN);
    let top = corner(2, "max");
    let at = [(corner(0, "min") + corner(0, "max")) / 2.0, (corner(1, "min") + corner(1, "max")) / 2.0, top];
    let id = run(&mut s, "sketch.create", json!({"plane": {"face": at}, "offset": "1 - w", "project_edges": false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } = s.placed_document().sketch_face_attachment(id, &s.model) else {
        panic!("the sketch stays on the box's top")
    };
    let above = plane.origin.z - top;
    assert!((above - 20.32).abs() < 1e-6, "the attachment's plane is {above} mm above the top");
}

/// #31221: `plane-offset-beside-parameter-0.62.0.sc`, saved by 0.62.0: an inch design with `w` at
/// 0.2 in, a plane Shelf on XY offset by `1 - w`, and a 10 mm square sketched on XY offset by
/// `1 - w`, extruded 1 in as Block. 0.62.0 read the bare 1 in millimetres: Shelf and Block's
/// bottom at z -4.08 mm. A window shows that model at once and rebuilds the design beside itself.
/// The rebuild must not keep that build's Shelf and sketch (their kernel results are numbered as
/// this build's): it builds them at the inch reading (20.32 mm), so Block came out differently,
/// the saved Block is kept and the open says so; Undo shows the rebuilt one. A script's open,
/// which rebuilds first, says the same.
#[test]
fn an_inch_design_saved_by_0_62_with_a_plane_offset_beside_a_parameter_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/plane-offset-beside-parameter-0.62.0.sc");
    let low = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["Block"]}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(f64::NAN);
    let mut s = crate::session();
    s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut s, "doc.open", json!({"path": path.to_string_lossy()}));
    let shown = low(&mut s);
    assert!((shown + 4.08).abs() < 1e-6, "shown as saved at once: bottom at z {shown}");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Block") && said.contains("came out differently") && said.contains("Undo"), "{said}");
    let names: Vec<&str> = s.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Shelf", "Sketch1", "Extrude1", "Remove Block", "Block Saved Model"], "{said}");
    let z = plane(&s, "Shelf").origin.z;
    assert!((z - 20.32).abs() < 1e-9, "Shelf is rebuilt at the inch reading: z {z}");
    let kept = low(&mut s);
    assert!((kept + 4.08).abs() < 1e-6, "Block as saved: bottom at z {kept}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.features.len(), 3);
    let rebuilt = low(&mut s);
    assert!((rebuilt - 20.32).abs() < 1e-6, "Block as rebuilt: bottom at z {rebuilt}");

    let mut scripted = crate::session();
    let reply = run(&mut scripted, "doc.open", json!({"path": path.to_string_lossy()}));
    assert!(reply["warnings"].to_string().contains("came out differently"), "{reply}");
    assert!((plane(&scripted, "Shelf").origin.z - 20.32).abs() < 1e-9);
}

/// #34710: `scale-about-cap-face-before-34710.sc`, saved with its model by a build of main from
/// before the change (da0f968e064). `Stock` is read from STEP (no make-family result before the
/// Scale): a cylinder of radius 10 from z = 0 to 5 with a through bore of radius 2 at x = 3,
/// scaled by 10 about a pick on its top cap. That build took the cap's centre from its mesh; the
/// cap's area centroid is x = -(4 pi * 3) / (96 pi) = -0.125, z = 5, so the scaled body runs from
/// x = -0.125 + 10 * (-10 + 0.125) = -98.875 to 101.125 and from z = -45 to 5. Only the salt in the
/// Scale's fingerprint has it evaluated again: the design is shown as saved at first, the rebuild
/// beside the window says `Stock` came out differently, and Undo shows it rebuilt there.
#[test]
fn a_scale_about_a_flat_face_saved_with_its_mesh_centre_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/scale-about-cap-face-before-34710.sc");
    let bounds = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({"bodies": ["Stock"]}));
        let at = |end: &str, i: usize| m["bodies"][0]["bbox"][end][i].as_f64().unwrap_or(f64::NAN);
        [at("min", 0), at("max", 0), at("min", 2), at("max", 2)]
    };
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path.to_string_lossy()}));
    let saved = bounds(&mut opened);
    assert!((saved[0] + 98.875).abs() > 1e-3, "shown as saved at first, scaled about the mesh's centre: {saved:?}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Stock came out differently") && said.contains("Undo shows the rebuilt one"), "{said}");
    assert!((bounds(&mut opened)[0] - saved[0]).abs() < 1e-9, "kept as saved");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = bounds(&mut opened);
    for (got, want) in rebuilt.into_iter().zip([-98.875, 101.125, -45.0, 5.0]) {
        assert!((got - want).abs() < 1e-6, "rebuilt about the cap's area centroid: {rebuilt:?}");
    }
}

/// A pick 0.01 mm below the rim is on the seam, whose endpoints are z=0 and z=20.
#[test]
fn seam_near_rim_keeps_its_path_and_straight_axis() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    let pick = json!({"edge": [10, 0, 19.99]});
    run(&mut s, "construct.point.along_path", json!({"path": pick, "t": 0.5, "name": "Middle"}));
    run(&mut s, "construct.axis.edge", json!({"edge": pick, "name": "Seam"}));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": pick, "angle": "10 deg", "name": "Hinge"}));
    let check = |s: &Session| {
        // Half the straight seam's length gives (10,0,10), not a point on either rim.
        assert!(near(point(s, "Middle"), Vec3::new(10.0, 0.0, 10.0)));
        let (origin, dir) = axis(s, "Seam");
        assert!(parallel(dir, Vec3::Z));
        assert!(on_line(origin, dir, Vec3::new(10.0, 0.0, 0.0)));
        let hinge = plane(s, "Hinge");
        assert!(on_plane(&hinge, Vec3::new(10.0, 0.0, 0.0)));
        assert!(on_plane(&hinge, Vec3::new(10.0, 0.0, 20.0)));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    };
    check(&s);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    check(&cold);
}

#[test]
fn recovered_half_rim_centre_follows_its_moved_body() {
    let mut s = crate::session_new(solidcraft_doc::Document::default());
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 20}));
    run(&mut s, "construct.point.center", json!({"of": {"edge": [10, 0, 20]}, "name": "Centre"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let centre = saved["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "Centre").unwrap();
    let old = centre["def"]["of"]["name"].as_str().unwrap().replace(":side:c1", ":side:c1#2");
    centre["def"]["of"]["name"] = json!(old);
    let mut cold = crate::session_new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    cold.model.no_cache = true;
    cold.refresh();
    assert!(near(point(&cold, "Centre"), Vec3::new(0.0, 0.0, 20.0)));
    let body = cold.model.state().bodies[0].name.clone();
    run(&mut cold, "solid.move", json!({"bodies": [body], "translate": [30, 0, 0]}));
    // Translation adds (30,0,0) to the recovered circle's centre (0,0,20).
    assert!(near(point(&cold, "Centre"), Vec3::new(30.0, 0.0, 20.0)));
    let mut reopened = crate::session_new(solidcraft_doc::Document::from_json(&cold.doc.to_json()).unwrap());
    reopened.refresh();
    assert!(near(point(&reopened, "Centre"), Vec3::new(30.0, 0.0, 20.0)));
    assert!(reopened.model.results.iter().all(|r| r.error.is_none()));
}

/// #30164: Reverse normal turns a construction plane over where it is, and what is built on it
/// follows: a sketch on it faces the other way and an offset plane from it goes to the other side.
/// Turning it back through Edit Feature puts everything back, and the plane stays the same feature.
#[test]
fn a_reversed_plane_turns_over_the_sketches_and_offset_planes_built_on_it() {
    let mut s = part();
    let datum =
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum", "reverse": true}))["feature"].as_u64().unwrap();
    run(&mut s, "construct.plane.offset", json!({"base": "Datum", "offset": 10, "name": "Upper"}));
    let sketch = run(&mut s, "sketch.create", json!({"plane": "Datum", "name": "Profile"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let sketch_normal = |s: &Session| s.world_state().unwrap().sketch(sketch).map(|r| r.plane.normal()).unwrap();
    // Reversed: XY's normal +Z turned to -Z, in the same place; 10 along -Z from z = 5 is z = -5.
    let pl = plane(&s, "Datum");
    assert!(near(pl.normal(), -Vec3::Z) && on_plane(&pl, Vec3::new(3.0, 4.0, 5.0)), "{pl:?}");
    assert!(near(sketch_normal(&s), -Vec3::Z), "the sketch turns over with it");
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(1.0, 2.0, -5.0)), "{:?}", plane(&s, "Upper"));
    assert!(matches!(
        &s.doc.feature(datum).unwrap().kind,
        crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::Flipped { about_y: false, .. } }
    ));
    // Edit Feature with Reverse normal off: as made without it.
    run(&mut s, "timeline.redefine", json!({"feature": "Datum", "command": "construct.plane.offset", "params": {"base": "XY", "offset": 5}}));
    let f = s.doc.find_feature("Datum").unwrap();
    assert_eq!(f.id, datum, "the same feature");
    assert!(matches!(&f.kind, crate::doc::FeatureKind::ConstructionPlane { plane: crate::doc::PlaneRef::Offset { .. } }), "{:?}", f.kind);
    assert!(near(plane(&s, "Datum").normal(), Vec3::Z));
    assert!(near(sketch_normal(&s), Vec3::Z));
    assert!(on_plane(&plane(&s, "Upper"), Vec3::new(1.0, 2.0, 15.0)), "{:?}", plane(&s, "Upper"));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #30164: a reversed plane keeps Reverse normal when Edit Feature makes it another kind of plane
/// (its Type row), and when the design is saved and opened again.
#[test]
fn a_reversed_plane_stays_reversed_through_a_new_method_and_reopening() {
    let mut s = part();
    run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": 5, "name": "Datum", "reverse": true}));
    let corners = json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"vertex": [40, 30, 20]}, "reverse": true});
    run(&mut s, "timeline.redefine", json!({"feature": "Datum", "command": "construct.plane.three_points", "params": corners}));
    let mut plain = corners.clone();
    plain["reverse"] = json!(false);
    plain["name"] = json!("Plain");
    run(&mut s, "construct.plane.three_points", plain);
    // Through three corners of the top, facing the other way from the same plane made plainly.
    let pl = plane(&s, "Datum");
    assert!(near(pl.normal(), -plane(&s, "Plain").normal()) && parallel(pl.normal(), Vec3::Z), "{pl:?}");
    assert!(on_plane(&pl, Vec3::new(10.0, 10.0, 20.0)), "{pl:?}");
    let saved = serde_json::to_vec(&*s.doc).unwrap();
    let mut reopened = crate::session_new(serde_json::from_slice(&saved).unwrap());
    reopened.refresh();
    assert_eq!(plane(&reopened, "Datum"), pl);
}

/// #30164: Reverse direction points a construction axis the other way, and what turns about it
/// follows: a plane at an angle about it turns the other way, as do the copies of a circular
/// pattern of less than a whole turn. Off again through Edit Feature, they come back.
#[test]
fn a_reversed_axis_turns_planes_at_an_angle_and_circular_patterns_the_other_way() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [40, 0, 0], "body_name": "Cube"}));
    let up = json!({"a": {"point": [30, 0, 0]}, "b": {"point": [30, 0, 10]}});
    let mut reversed = up.clone();
    reversed["reverse"] = json!(true);
    reversed["name"] = json!("Hinge");
    let hinge = run(&mut s, "construct.axis.two_points", reversed)["feature"].as_u64().unwrap();
    assert!(near(axis(&s, "Hinge").1.normalized().unwrap(), -Vec3::Z), "{:?}", axis(&s, "Hinge"));
    run(&mut s, "construct.plane.at_angle", json!({"base": "XZ", "axis": "Hinge", "angle": "30 deg", "name": "Leaf"}));
    run(&mut s, "solid.pattern.circular", json!({"bodies": ["Cube"], "axis": "Hinge", "count": 2, "angle": "90 deg"}));
    // The copy of the cube a quarter turn about x = 30 (the cube is 10…12 from the axis along x).
    let copy_y = |s: &Session| {
        let st = s.model.state();
        let boxes: Vec<_> = st.bodies.iter().filter_map(|mb| solidcraft_kernel::measure(&mb.body).ok()).map(|m| m.bbox).collect();
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        boxes.iter().map(|b| (b.min.y + b.max.y) / 2.0).find(|y| y.abs() > 5.0).unwrap()
    };
    let (leaf, y) = (plane(&s, "Leaf").normal(), copy_y(&s));
    run(&mut s, "timeline.redefine", json!({"feature": "Hinge", "command": "construct.axis.two_points", "params": up}));
    assert_eq!(s.doc.find_feature("Hinge").unwrap().id, hinge, "the same feature");
    assert!(near(axis(&s, "Hinge").1.normalized().unwrap(), Vec3::Z));
    // A turn about -Z is the opposite turn about +Z: XZ's normal and the copy swing to the other
    // side of where they start (the normal along -Y, the cube on the x axis).
    let (leaf_up, y_up) = (plane(&s, "Leaf").normal(), copy_y(&s));
    assert!((leaf.x + leaf_up.x).abs() < 1e-9 && (leaf.y - leaf_up.y).abs() < 1e-9 && leaf.x.abs() > 0.1, "{leaf:?} vs {leaf_up:?}");
    assert!((y + y_up).abs() < 1e-6 && (y.abs() - 11.0).abs() < 1e-6, "{y} vs {y_up}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
}

/// #30164: `reverse` is true or false; anything else is refused and leaves the design as it was.
#[test]
fn reverse_must_be_true_or_false() {
    let mut s = part();
    let before = (*s.doc).clone();
    for (command, params) in [
        ("construct.plane.offset", json!({"base": "XY", "offset": 5, "reverse": "yes"})),
        ("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ", "reverse": 1})),
    ] {
        assert!(s.execute(command, &params).is_err(), "{command} {params}");
        assert_eq!(*s.doc, before);
    }
}
