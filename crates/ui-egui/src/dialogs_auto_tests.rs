//! The Plane, Axis and Point windows stand in for one method of their family. These cover
//! changing that method in the open window (#17274), rather than cancelling it and running
//! another command.

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

use super::*;
use crate::dialogs::Kind;

/// A sketch holding one line, that line selected, and the Plane window open on it. One sketch
/// line chooses Plane Along Path, as the engine's `construct.plane` does without an angle.
fn plane_window_on_one_line() -> (crate::scenario::Harness, Sel) {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,40],[30,40]],"ids":["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let hinge = Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) };
    h.app.session.selection = vec![hinge.clone()];
    h.app.start("construct.plane");
    h.frames(2);
    (h, hinge)
}

#[test]
fn the_plane_window_lists_its_family_and_marks_the_method_its_picks_chose() {
    let (h, _) = plane_window_on_one_line();
    let d = h.app.dialog.as_ref().unwrap();
    let (family, now) = methods(d).expect("the Plane window stands in for a method");
    let labels: Vec<&str> = family.iter().map(|m| m.label).collect();
    assert!(labels.contains(&"Plane at Angle"), "{labels:?}");
    assert!(labels.contains(&"Plane Along Path"), "{labels:?}");
    assert_eq!(family[now.expect("its picks chose one")].id, "construct.plane.along_path");
}

#[test]
fn cancelling_a_rebuilt_plane_dialog_restores_the_original_preselection() {
    let (mut h, hinge) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    h.app.dialog = Some(d);
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(h.app.session.selection, vec![hinge]);
}

#[test]
fn the_method_changes_to_plane_at_angle_in_the_window_and_keeps_the_line() {
    let (mut h, hinge) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    assert_eq!(d.command(), Some("construct.plane.at_angle"));
    assert!(matches!(d.kind, Kind::AnglePlane { .. }), "{:?}", d.kind);
    assert_eq!(d.inputs[1].items, vec![hinge], "the line it was opened on is its axis");
    assert!(d.auto.is_some(), "it still stands in for the Plane tool");
}

#[test]
fn the_method_changes_back_to_the_one_the_picks_chose() {
    let (mut h, hinge) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    set_method(&h.app, &mut d, "construct.plane.along_path");
    assert_eq!(d.command(), Some("construct.plane.along_path"));
    assert!(d.inputs.iter().any(|i| i.items == vec![hinge.clone()]), "the line is its path: {:?}", d.inputs);
}

#[test]
fn the_method_asked_for_holds_the_window_when_more_is_picked() {
    // Without this the next pick chooses again from the family, and the window the user asked
    // for is taken from under them.
    let (mut h, hinge) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    if let Some(a) = &mut d.auto {
        a.toggle(Sel::Plane { name: "XY".into(), feature: None });
    }
    sync(&h.app, &mut d);
    assert_eq!(d.command(), Some("construct.plane.at_angle"));
    assert_eq!(d.inputs[0].items, vec![Sel::Plane { name: "XY".into(), feature: None }], "the plane is its base");
    assert_eq!(d.inputs[1].items, vec![hinge], "the line is still its axis");
}

#[test]
fn a_pick_the_asked_method_can_hold_fills_its_row_though_an_older_one_cannot() {
    // Offset Plane takes no sketch line. Picking a plane after asking for it must show that
    // plane: placing all the picks or none would leave the row empty and the click look dead.
    let (mut h, _) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.offset");
    let xy = Sel::Plane { name: "XY".into(), feature: None };
    if let Some(a) = &mut d.auto {
        a.toggle(xy.clone());
    }
    sync(&h.app, &mut d);
    assert_eq!(d.command(), Some("construct.plane.offset"));
    assert_eq!(d.inputs[0].items, vec![xy], "the plane it can hold shows: {:?}", d.inputs);
}

#[test]
fn automatic_hands_the_method_back_to_the_picks() {
    let (mut h, _) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    set_automatic(&h.app, &mut d);
    assert_eq!(d.command(), Some("construct.plane.along_path"), "one sketch line chooses Plane Along Path again");
}

#[test]
fn ok_runs_the_method_asked_for() {
    let (mut h, _) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    let cmds = apply_commands(&h.app, &d).expect("it builds from the line alone");
    assert_eq!(cmds.first().map(|c| c.0.as_str()), Some("construct.plane.at_angle"));
}

#[test]
fn a_method_that_cannot_hold_the_picks_leaves_them_with_the_tool() {
    // Plane Through Three Points takes points, and a line is none: its rows come up empty, and
    // the line is still the tool's, so a method that takes it has it again.
    let (mut h, hinge) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.three_points");
    assert_eq!(d.command(), Some("construct.plane.three_points"));
    assert!(d.inputs.iter().all(|i| i.items.is_empty()), "a line is no point: {:?}", d.inputs);
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    assert_eq!(d.inputs[1].items, vec![hinge], "the line came back from the tool");
}

#[test]
fn the_point_window_builds_a_point_from_two_crossing_construction_axes() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20, "center": [30, 20, 10], "operation": "new"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [60, 40, 20]}, "name": "DiagA"})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a": {"vertex": [60, 0, 20]}, "b": {"vertex": [0, 40, 20]}, "name": "DiagB"})).unwrap();
    let feature = |name: &str| h.app.session.doc.find_feature(name).map(|f| f.id);
    let (diag_a, diag_b) = (feature("DiagA"), feature("DiagB"));
    let axis_a = Sel::Axis { name: "DiagA".into(), feature: diag_a };
    let axis_b = Sel::Axis { name: "DiagB".into(), feature: diag_b };

    // Preselected axes choose Point Through Two Edges and build their intersection.
    h.app.session.selection = vec![axis_a.clone(), axis_b.clone()];
    h.app.start("construct.point");
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the Point window opens");
    assert_eq!(d.command(), Some("construct.point.two_edges"));
    assert_eq!(d.inputs[0].items, vec![axis_a.clone()]);
    assert_eq!(d.inputs[1].items, vec![axis_b.clone()]);
    let cmds = apply_commands(&h.app, d).expect("two crossing axes build a point");
    assert_eq!(cmds[0].0, "construct.point.two_edges");
    assert_eq!(cmds[0].1["a"], json!({"axis": Sel::pick_key("DiagA", diag_a)}));
    assert_eq!(cmds[0].1["b"], json!({"axis": Sel::pick_key("DiagB", diag_b)}));
    for (command, params) in cmds {
        h.app.run(&command, params).unwrap();
    }
    let points = solidcraft_engine::view::construction_points(&h.app.session);
    assert_eq!(points.len(), 1);
    assert!(points[0].2.dist(Vec3::new(30.0, 20.0, 20.0)) < 1e-9, "{:?}", points[0].2);

    // Picking the two axes one by one after opening Point also chooses Point Through Two Edges.
    h.app.dialog = None;
    h.app.session.selection.clear();
    h.app.start("construct.point");
    h.frames(2);
    let mut d = h.app.dialog.take().expect("the Point window opens empty");
    assert_eq!(d.command(), Some("construct.point"));
    if let Some(a) = &mut d.auto {
        a.toggle(axis_a.clone());
    }
    sync(&h.app, &mut d);
    assert_eq!(d.command(), Some("construct.point"), "one axis waits for a second reference");
    if let Some(a) = &mut d.auto {
        a.toggle(axis_b.clone());
    }
    sync(&h.app, &mut d);
    assert_eq!(d.command(), Some("construct.point.two_edges"));
    assert_eq!(d.inputs[0].items, vec![axis_a]);
    assert_eq!(d.inputs[1].items, vec![axis_b]);
}

/// #30164: a construction plane's Edit Feature form has the Type row. Another method there makes
/// the same feature that method's plane, so the offset plane built on it follows it.
#[test]
fn edit_feature_changes_a_planes_method_and_keeps_what_is_built_on_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let datum = h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Datum"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("construct.plane.offset", json!({"base":"Datum","offset":10,"name":"Upper"})).unwrap();
    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the plane's editor opens");
    let (family, now) = methods(&d).expect("the editor has the Type row");
    assert_eq!(now.map(|i| family[i].id), Some("construct.plane.offset"), "it shows the plane's own method");
    set_method(&h.app, &mut d, "construct.plane.three_points");
    assert_eq!(d.command(), Some("construct.plane.three_points"));
    assert_eq!(d.editing.map(|(id, _)| id), Some(datum), "it is still the edit of the plane");
    assert_eq!(d.extra.get("feature_edit_name"), Some(&json!("Datum")), "with its name");
    let corner = |x: f64, y: f64| Sel::Vertex { body: "Box".into(), point: Vec3::new(x, y, 20.0) };
    for (input, pick) in d.inputs.iter_mut().zip([corner(0.0, 0.0), corner(40.0, 0.0), corner(40.0, 30.0)]) {
        input.items = vec![pick];
    }
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    let f = h.app.session.doc.find_feature("Datum").unwrap();
    assert_eq!(f.id, datum, "the same feature");
    assert!(
        matches!(&f.kind, solidcraft_engine::doc::FeatureKind::ConstructionPlane { plane: solidcraft_engine::doc::PlaneRef::ThreePoints { .. } }),
        "{:?}",
        f.kind
    );
    let height = |name: &str| {
        solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.1 == name).map(|p| p.2.origin.z).unwrap_or(f64::NAN)
    };
    assert!((height("Datum") - 20.0).abs() < 1e-6, "{}", height("Datum"));
    assert!((height("Upper") - 30.0).abs() < 1e-6, "the offset plane follows: {}", height("Upper"));
}

/// #30164: Automatic in a construction plane's Edit Feature form hands the method back to the
/// picks, as in the Plane tool: with its rows cleared, three corners picked make the same
/// feature a plane through three points.
#[test]
fn automatic_in_edit_feature_lets_the_picks_choose_the_method() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let datum = h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Datum"})).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the plane's editor opens");
    for input in &mut d.inputs {
        input.items.clear();
    }
    set_automatic(&h.app, &mut d);
    assert_eq!(d.editing.map(|(id, _)| id), Some(datum), "still the edit of the plane");
    for (x, y) in [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0)] {
        d.pick(&h.app.session, Sel::Vertex { body: "Box".into(), point: Vec3::new(x, y, 20.0) });
        sync(&h.app, &mut d);
    }
    assert_eq!(d.command(), Some("construct.plane.three_points"), "the picks chose the method");
    assert_eq!(d.editing.map(|(id, _)| id), Some(datum), "and it is still the edit of the plane");
    let cmds = apply_commands(&h.app, &d).expect("it builds");
    assert_eq!(cmds.first().map(|c| (c.0.as_str(), c.1["feature"].as_u64())), Some(("timeline.redefine", Some(datum))), "{cmds:?}");
}

/// #30164: an axis's Edit Feature form has the Axis tool's Type row. Another method there makes
/// the same feature that method's axis, so the plane square to it follows it.
#[test]
fn edit_feature_changes_an_axiss_method_and_keeps_what_is_built_on_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let spine = h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,0,20]},"name":"Spine"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    h.app.run("construct.plane.square_to_line", json!({"line":{"axis":"Spine"},"point":{"point":[10,0,5]},"name":"Ward"})).unwrap();
    h.app.edit_feature(spine);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the axis's editor opens");
    let (family, now) = methods(&d).expect("the editor has the Type row");
    assert_eq!(now.map(|i| family[i].id), Some("construct.axis.two_points"), "it shows the axis's own method");
    set_method(&h.app, &mut d, "construct.axis.two_planes");
    assert_eq!(d.command(), Some("construct.axis.two_planes"));
    assert_eq!(d.editing.map(|(id, _)| id), Some(spine), "it is still the edit of the axis");
    assert_eq!(d.extra.get("feature_edit_name"), Some(&json!("Spine")), "with its name");
    for (input, name) in d.inputs.iter_mut().zip(["XY", "XZ"]) {
        input.items = vec![Sel::Plane { name: name.into(), feature: None }];
    }
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    let f = h.app.session.doc.find_feature("Spine").unwrap();
    assert_eq!(f.id, spine, "the same feature");
    assert!(
        matches!(
            &f.kind,
            solidcraft_engine::doc::FeatureKind::ConstructionAxis { def: solidcraft_engine::doc::construct::AxisDef::TwoPlanes { .. }, .. }
        ),
        "{:?}",
        f.kind
    );
    let ward = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.1 == "Ward").map(|p| p.2).expect("Ward");
    assert!(ward.normal().cross(Vec3::new(1.0, 0.0, 0.0)).len() < 1e-6, "the plane square to it follows: {ward:?}");
    assert!((ward.origin.x - 10.0).abs() < 1e-6, "{ward:?}");
}

/// #30164: a point's Edit Feature form has the Point tool's Type row. Another method there makes
/// the same feature that method's point, so the axis through it follows it.
#[test]
fn edit_feature_changes_a_points_method_and_keeps_what_is_built_on_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":20,"name":"Lid"})).unwrap();
    let pin = h.app.run("construct.point.vertex", json!({"point":{"point":[40,30,20]},"name":"Pin"})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"construct_point":"Pin"},"b":{"point":[40,30,0]},"name":"Brace"})).unwrap();
    h.app.edit_feature(pin);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the point's editor opens");
    let (family, now) = methods(&d).expect("the editor has the Type row");
    assert_eq!(now.map(|i| family[i].id), Some("construct.point.vertex"), "it shows the point's own method");
    set_method(&h.app, &mut d, "construct.point.three_planes");
    assert_eq!(d.command(), Some("construct.point.three_planes"));
    assert_eq!(d.editing.map(|(id, _)| id), Some(pin), "it is still the edit of the point");
    assert_eq!(d.extra.get("feature_edit_name"), Some(&json!("Pin")), "with its name");
    let lid = h.app.session.doc.find_feature("Lid").map(|f| f.id);
    let planes = [
        Sel::Plane { name: "Lid".into(), feature: lid },
        Sel::Plane { name: "XZ".into(), feature: None },
        Sel::Plane { name: "YZ".into(), feature: None },
    ];
    for (input, pick) in d.inputs.iter_mut().zip(planes) {
        input.items = vec![pick];
    }
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    let f = h.app.session.doc.find_feature("Pin").unwrap();
    assert_eq!(f.id, pin, "the same feature");
    assert!(
        matches!(
            &f.kind,
            solidcraft_engine::doc::FeatureKind::ConstructionPoint { def: solidcraft_engine::doc::construct::PointDef::ThreePlanes { .. } }
        ),
        "{:?}",
        f.kind
    );
    let at = solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.1 == "Pin").map(|p| p.2).expect("Pin");
    assert!(at.dist(Vec3::new(0.0, 0.0, 20.0)) < 1e-6, "{at:?}");
    let (origin, dir) =
        solidcraft_engine::view::construction_axes(&h.app.session).into_iter().find(|a| a.1 == "Brace").map(|a| (a.2, a.3)).expect("Brace");
    assert!((at - origin).cross(dir).len() / dir.len() < 1e-6, "the axis through it follows: {origin:?} {dir:?}");
}

/// #30164: a fixed point refers to nothing, so a point made at one and changed to another method
/// in Edit Feature leaves it behind: Point at Average of Points starts empty and averages only
/// what is picked for it.
#[test]
fn a_fixed_point_is_left_behind_when_edit_feature_changes_the_method() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let q = h.app.run("construct.point.vertex", json!({"point":{"point":[20,0,0]},"name":"Q"})).unwrap()["feature"].as_u64().unwrap();
    let pin = h.app.run("construct.point.vertex", json!({"point":{"point":[5,0,0]},"name":"Pin"})).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(pin);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the point's editor opens");
    assert_eq!(d.items().len(), 1, "the fixed point shows in its own method's row");
    set_method(&h.app, &mut d, "construct.point.average");
    assert_eq!(d.command(), Some("construct.point.average"));
    assert!(d.items().is_empty(), "the fixed point is left behind: {:?}", d.items());
    d.inputs[0].items =
        vec![Sel::ConstructionPoint { name: "Q".into(), feature: Some(q) }, Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 20.0) }];
    let cmds = apply_commands(&h.app, &d).expect("it builds");
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    let at = solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == pin).map(|p| p.2).expect("Pin");
    assert!(at.dist(Vec3::new(30.0, 15.0, 10.0)) < 1e-6, "the average of Q and the corner only: {at:?} {cmds:?}");
}

/// #30164: a reference carried to another method keeps what it refers to. A point at the middle
/// of an edge, snapped there, changed to Point at Average of Points in Edit Feature, still
/// follows the edge, rather than becoming the body vertex nearest its old place.
#[test]
fn a_reference_carried_to_another_method_keeps_what_it_refers_to() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name":"h","expression":"10 mm"})).unwrap();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":"h","body_name":"Box"})).unwrap();
    let snap = json!({"type":"snap","of":{"type":"face","at":[5,5,10]},"kind":"middle","at":[20,0,10]});
    let mid = h.app.run("construct.point.vertex", json!({"point":snap,"name":"Mid"})).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(mid);
    h.settle();
    h.frames(30);
    let mut d = h.app.dialog.take().expect("the point's editor opens");
    set_method(&h.app, &mut d, "construct.point.average");
    assert_eq!(d.command(), Some("construct.point.average"));
    assert_eq!(d.items().len(), 1, "the edge's middle is carried: {:?}", d.items());
    d.inputs[0].items.push(Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 10.0) });
    let cmds = apply_commands(&h.app, &d).expect("it builds");
    assert_eq!(cmds.first().map(|c| c.1["params"]["points"][0]["type"].clone()), Some(json!("snap")), "{cmds:?}");
    h.app.dialog = Some(d);
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    let at = |h: &crate::scenario::Harness| {
        solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == mid).map(|p| p.2).unwrap_or(Vec3::new(
            f64::NAN,
            0.0,
            0.0,
        ))
    };
    assert!(at(&h).dist(Vec3::new(30.0, 15.0, 10.0)) < 1e-6, "{:?}", at(&h));
    h.app.run("parameters.change", json!({"name":"h","expression":"25 mm"})).unwrap();
    h.settle();
    assert!(at(&h).dist(Vec3::new(30.0, 15.0, 25.0)) < 1e-6, "it follows the edge: {:?}", at(&h));
}

/// The text of the open window's value `key`.
fn axis_value<'a>(h: &'a mut crate::scenario::Harness, key: &str) -> &'a mut String {
    let d = h.app.dialog.as_mut().expect("the window is open");
    let Kind::Construct { values, .. } = &mut d.kind else { panic!("not a construction window") };
    &mut values.iter_mut().find(|v| v.key == key).unwrap_or_else(|| panic!("no value {key}")).text
}

fn one_axis(h: &crate::scenario::Harness) -> (cad_values::Vec3, cad_values::Vec3) {
    let axes = solidcraft_engine::view::construction_axes(&h.app.session);
    let [(_, _, origin, dir)] = axes.as_slice() else { panic!("{axes:?}") };
    (*origin, *dir)
}

/// #33874: Offset Axis from X takes its two expressions with no plane picked, names its distances
/// after the axes they run along, and opens again with the expressions as typed.
#[test]
fn offset_axis_takes_expressions_along_the_other_axes_and_edits_them() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.add", json!({"name": "spacing", "expression": "25 mm"})).unwrap();
    h.app.start("construct.axis.offset");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    *axis_value(&mut h, "across") = "spacing - 3 mm".into();
    *axis_value(&mut h, "out") = "4 mm".into();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Construct { values, .. } = &d.kind else { panic!("{:?}", d.kind) };
    let letter = crate::dialogs::axis_values::origin_letter(d);
    assert_eq!(values.iter().map(|v| v.label_from(letter)).collect::<Vec<_>>(), ["Y Distance", "Z Distance"]);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let (origin, dir) = one_axis(&h);
    assert!(origin.dist(Vec3::new(0.0, 22.0, 4.0)) < 1e-9 && dir.dist(Vec3::X) < 1e-12, "{origin:?} {dir:?}");
    let saved = h.app.session.doc.to_json();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(axis_value(&mut h, "across"), "spacing - 3 mm");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(h.app.session.doc.to_json(), saved, "an unchanged edit changes nothing");
    h.app.edit_feature(id);
    h.frames(2);
    *axis_value(&mut h, "out") = "9 mm".into();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert!(one_axis(&h).0.dist(Vec3::new(0.0, 22.0, 9.0)) < 1e-9, "{:?}", one_axis(&h));
    assert_eq!(h.app.session.doc.features.len(), 1, "edited in place");
}

/// The handles stand on the axis they make: each arrow's tip is at the distance typed, and a drag
/// writes the distance it was dragged to.
#[test]
fn the_handles_of_an_axis_from_an_axis_drag_its_values() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.settle();
    h.call("ui.view", json!({"view": "home"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.app.start("construct.axis.offset");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    *axis_value(&mut h, "across") = "20 mm".into();
    *axis_value(&mut h, "out") = "15 mm".into();
    h.frames(2);
    h.step(&json!({"drag": [{"handle": "arrow"}, {"world": [0, 30, 0]}]})).unwrap();
    let doc = h.app.session.doc.clone();
    let read = |text: &str| crate::length_input::eval(&doc, text, super::super::ValueKind::Length).unwrap();
    let across = read(axis_value(&mut h, "across"));
    assert!((across - 30.0).abs() < 1.0, "dragged along Y: {across}");
    assert_eq!(read(axis_value(&mut h, "out")), 15.0);
    h.step(&json!({"drag": [{"handle": "arrow2"}, {"world": [0, across, 25]}]})).unwrap();
    let out = read(axis_value(&mut h, "out"));
    assert!((out - 25.0).abs() < 1.0, "dragged along Z: {out}");
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.start("construct.axis.at_angle");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    h.frames(2);
    h.step(&json!({"drag": [{"handle": "axis_tilt"}, {"world": [0, 20, 0]}]})).unwrap();
    assert_eq!(axis_value(&mut h, "angle"), "90 deg", "towards Y from X");
    h.step(&json!({"drag": [{"handle": "axis_turn"}, {"world": [0, 0, 20]}]})).unwrap();
    assert_eq!(axis_value(&mut h, "turn"), "90 deg", "towards Z");
}

/// The value boxes of Axis at Angle stand clear of each other where their handles are close.
#[test]
fn the_value_boxes_of_an_axis_at_an_angle_do_not_overlap() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 8})).unwrap();
    h.settle();
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.app.start("construct.axis.at_angle");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    *axis_value(&mut h, "angle") = "30 deg".into();
    *axis_value(&mut h, "distance") = "20 mm".into();
    h.frames(4);
    let first = egui::Id::unique("sc_canvas_area");
    let boxes: Vec<_> = [first, egui::Id::unique(("sc_canvas_area_axis", "turn")), egui::Id::unique(("sc_canvas_area_axis", "distance"))]
        .into_iter()
        .map(|id| h.ctx.memory(|m| m.area_rect(id)).expect("the box is drawn"))
        .collect();
    for (i, a) in boxes.iter().enumerate() {
        assert!(boxes[i + 1..].iter().all(|b| !a.intersects(*b)), "{boxes:?}");
    }
}

/// A number typed straight after a drag edits the value dragged, not the one that had the keyboard
/// before: the turn after its ring, the distance out after its arrow.
#[test]
fn a_dragged_axis_value_keeps_the_keyboard() {
    for (command, handle, to, dragged, first) in [
        ("construct.axis.at_angle", "axis_turn", [0, 0, 20], "turn", "angle"),
        ("construct.axis.at_angle", "arrow2", [30, 0, 0], "distance", "angle"),
        ("construct.axis.offset", "arrow2", [0, 10, 25], "out", "across"),
    ] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.settle();
        h.call("ui.view", json!({"view": "home"}));
        h.call("ui.view", json!({"view": "fit"}));
        h.app.start(command);
        h.frames(1);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
        h.frames(4);
        let before = axis_value(&mut h, first).clone();
        // The first value has the keyboard, as after a click in its box.
        h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("sc_canvas_value")));
        h.frames(2);
        h.step(&json!({"drag": [{"handle": handle}, {"world": to}]})).unwrap();
        h.frames(4);
        let focused = h.ctx.memory(|m| m.focused());
        assert_eq!(focused, Some(egui::Id::unique(("sc_canvas_value_axis", dragged))), "{command}: the box of `{dragged}` has the keyboard");
        h.step(&json!({"text": "45"})).unwrap();
        h.frames(2);
        assert_eq!(axis_value(&mut h, dragged), "45", "{command}");
        assert_eq!(*axis_value(&mut h, first), before, "{command}: `{first}` is left as it was");
    }
}

/// The handles read a value as the axis is built from it: a bare number beside a parameter is in
/// the design's unit, a written unit is kept.
#[test]
fn an_axis_handle_stands_where_an_inch_design_builds_the_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "spacing", "expression": "2 in"})).unwrap();
    h.call("ui.view", json!({"view": "home"}));
    h.app.start("construct.axis.offset");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    for text in ["spacing - 1", "spacing - 1 in", "1"] {
        *axis_value(&mut h, "across") = text.into();
        h.frames(2);
        let tip = h.at(&json!({"handle": "arrow"})).unwrap();
        let built = h.at(&json!({"world": [0, 25.4, 0]})).unwrap();
        let (dx, dy) = (tip[0] - built[0], tip[1] - built[1]);
        assert!(dx * dx + dy * dy < 1.0, "{text}: the arrow ends at {tip:?}, the axis is built at {built:?}");
    }
    *axis_value(&mut h, "across") = "spacing - 1".into();
    h.frames(1);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert!((one_axis(&h).0.y - 25.4).abs() < 1e-9, "{:?}", one_axis(&h));
}

/// In perspective a value can put its handle behind the eye. Its box stays in the view, so the
/// value can still be typed there.
#[test]
fn an_axis_value_box_stays_when_its_handle_is_behind_the_eye() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.settle();
    h.app.ui.perspective = true;
    h.call("ui.view", json!({"view": "iso"}));
    h.call("ui.view", json!({"view": "fit"}));
    let drawn = |h: &crate::scenario::Harness, area: egui::Id| h.ctx.memory(|m| m.areas().visible_layer_ids().iter().any(|l| l.id == area));
    for (command, key, area) in [
        ("construct.axis.offset", "across", egui::Id::unique("sc_canvas_area")),
        ("construct.axis.offset", "out", egui::Id::unique(("sc_canvas_area_axis", "out"))),
        ("construct.axis.at_angle", "distance", egui::Id::unique(("sc_canvas_area_axis", "distance"))),
        // The rings stand round the point the distance gives, so they go behind the eye with it.
        ("construct.axis.at_angle", "distance", egui::Id::unique("sc_canvas_area")),
        ("construct.axis.at_angle", "distance", egui::Id::unique(("sc_canvas_area_axis", "turn"))),
    ] {
        // One of the two ways along the value is towards the eye.
        for far in ["100 m", "-100 m"] {
            h.app.start(command);
            h.frames(1);
            h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "X".into(), feature: None }];
            h.frames(3);
            assert!(drawn(&h, area), "{command}: the box is there to begin with");
            *axis_value(&mut h, key) = far.into();
            h.frames(3);
            assert!(drawn(&h, area), "{command}: `{key}` at {far} keeps the box");
            h.app.dialog = None;
            h.frames(2);
        }
    }
}

/// A flat face picked as the plane is the face of the body it was picked on: the two halves of a
/// split body hold the cut face at one point, and each half's face looks its own way.
#[test]
fn an_axis_measured_from_a_cut_face_keeps_the_half_picked() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"})).unwrap();
    h.app.run("solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}})).unwrap();
    h.settle();
    let point = Vec3::new(10.0, 17.5, 5.5);
    let mut sides = Vec::new();
    for body in ["Body1", "Body1 (1)"] {
        let index = (0..12)
            .find(|f| crate::dialogs::planar_face(&h.app.session, body, *f).is_some_and(|(at, n)| n.x.abs() > 0.999 && (at.x - 10.0).abs() < 1e-6))
            .expect("the half has the cut face");
        h.app.start("construct.axis.offset");
        h.frames(1);
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
        d.inputs[1].items = vec![Sel::Face { body: body.into(), index, point }];
        *axis_value(&mut h, "across") = "0 mm".into();
        *axis_value(&mut h, "out") = "5 mm".into();
        h.frames(2);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{body}: {:?}", h.app.dialog);
        sides.push(solidcraft_engine::view::construction_axes(&h.app.session).last().unwrap().2.x);
    }
    sides.sort_by(f64::total_cmp);
    assert!((sides[0] + 5.0).abs() < 1e-9 && (sides[1] - 5.0).abs() < 1e-9, "each half's face looks away from it: {sides:?}");
}

/// A construction axis has no plane to measure from: OK keeps the window open and says what to pick.
#[test]
fn offset_axis_from_a_construction_axis_asks_for_a_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("construct.axis.two_points", json!({"a": {"point": [0, 0, 0]}, "b": {"point": [0, 0, 9]}, "name": "Post"})).unwrap();
    let id = h.app.session.doc.features[0].id;
    h.app.start("construct.axis.offset");
    h.frames(1);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Axis { name: "Post".into(), feature: Some(id) }];
    h.step(&json!({"key": "Enter"})).unwrap();
    let error = h.app.dialog.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
    assert!(error.contains("pick a plane"), "{error}");
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Plane { name: "XZ".into(), feature: None }];
    // A pick in the view is followed by frames before a key: the value boxes appear then.
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
}

/// Owner, 2026-12-17: a mode switch keeps what was typed. A method left and asked for again
/// finds the values typed in it: Plane at Angle -> Plane Along Path -> Plane at Angle keeps the
/// angle, and the Along Path position comes back too.
#[test]
fn a_method_asked_for_again_keeps_the_values_typed_in_it() {
    let (mut h, _) = plane_window_on_one_line();
    let mut d = h.app.dialog.take().unwrap();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    let Kind::AnglePlane { angle, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *angle = "37 deg".into();
    set_method(&h.app, &mut d, "construct.plane.along_path");
    let Kind::PathPlane { t, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *t = "0.25".into();
    set_method(&h.app, &mut d, "construct.plane.at_angle");
    assert!(matches!(&d.kind, Kind::AnglePlane { angle, .. } if angle == "37 deg"), "{:?}", d.kind);
    set_method(&h.app, &mut d, "construct.plane.along_path");
    assert!(matches!(&d.kind, Kind::PathPlane { t, .. } if t == "0.25"), "{:?}", d.kind);
}

/// Waits for the open window's live preview to be built.
fn previewed(h: &mut crate::scenario::Harness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        h.frames(2);
        if !h.app.preview.busy && (h.app.preview.active || h.app.preview.error.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.preview.active && !h.app.preview.busy && h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
}

/// The normal of the construction plane `name`.
fn plane_of(h: &crate::scenario::Harness, name: &str) -> cad_values::Plane {
    solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.1 == name).map(|p| p.2).expect(name)
}

/// #30164: Edit Feature of a reversed plane opens its method's own form with Reverse normal
/// ticked, and an unchanged OK keeps the plane as it was saved. Unticked, the plane and the
/// offset plane built on it turn back.
#[test]
fn edit_feature_of_a_reversed_plane_shows_reverse_normal_and_unticking_it_turns_it_back() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let datum =
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":"5 mm","name":"Datum","reverse":true})).unwrap()["feature"].as_u64().unwrap();
    h.app.run("construct.plane.offset", json!({"base":"Datum","offset":10,"name":"Upper"})).unwrap();
    assert!((plane_of(&h, "Upper").origin.z + 5.0).abs() < 1e-6, "reversed, the offset plane is below: {:?}", plane_of(&h, "Upper"));
    let saved = h.app.session.doc.feature(datum).unwrap().kind.clone();
    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    let d = h.app.dialog.as_ref().expect("the plane's editor opens");
    assert_eq!(d.command(), Some("construct.plane.offset"), "its method's own form");
    assert!(d.reverse, "with Reverse normal ticked");
    let cmds = apply_commands(&h.app, d).expect("it builds");
    assert_eq!(cmds.first().map(|c| c.1["params"]["reverse"].clone()), Some(json!(true)), "{cmds:?}");
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    assert_eq!(h.app.session.doc.feature(datum).unwrap().kind, saved, "an unchanged OK keeps the plane as saved");

    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    h.step(&json!({"click": {"handle": "dialog:checkbox:Reverse normal"}})).unwrap();
    h.frames(2);
    assert!(!h.app.dialog.as_ref().unwrap().reverse, "the row unticks it");
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    assert_eq!(h.app.session.doc.feature(datum).unwrap().id, datum, "the same feature");
    assert!(plane_of(&h, "Datum").normal().dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-9, "{:?}", plane_of(&h, "Datum"));
    assert!((plane_of(&h, "Upper").origin.z - 15.0).abs() < 1e-6, "the offset plane follows: {:?}", plane_of(&h, "Upper"));
}

/// #30164: the window's arrow shows the way the plane faces: Offset Plane's from the window's
/// values, another method's from its preview. Reverse normal stays ticked when the Type row makes
/// the plane another kind of plane.
#[test]
fn reverse_normal_stays_through_a_new_method_and_the_preview_arrow_shows_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let datum = h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Datum"})).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    let arrow_z = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        crate::canvas::normal_arrows(&h.app, d).iter().map(|(_, n)| n.z.round() as i32).collect::<Vec<_>>()
    };
    assert_eq!(arrow_z(&h), [1], "Offset Plane faces the way of its base");
    h.step(&json!({"click": {"handle": "dialog:checkbox:Reverse normal"}})).unwrap();
    h.frames(2);
    assert_eq!(arrow_z(&h), [-1], "the arrow shows the plane turned over");
    let mut d = h.app.dialog.take().unwrap();
    assert!(d.reverse);
    set_method(&h.app, &mut d, "construct.plane.three_points");
    assert!(d.reverse, "Reverse normal stays ticked for the new method");
    let corner = |x: f64, y: f64| Sel::Vertex { body: "Box".into(), point: Vec3::new(x, y, 20.0) };
    for (input, pick) in d.inputs.iter_mut().zip([corner(0.0, 0.0), corner(40.0, 0.0), corner(40.0, 30.0)]) {
        input.items = vec![pick];
    }
    h.app.dialog = Some(d);
    previewed(&mut h);
    let turned = arrow_z(&h);
    h.step(&json!({"click": {"handle": "dialog:checkbox:Reverse normal"}})).unwrap();
    previewed(&mut h);
    let plain = arrow_z(&h);
    assert!(turned.len() == 1 && plain.len() == 1 && turned[0] == -plain[0] && turned[0] != 0, "{turned:?} vs {plain:?}");
    h.step(&json!({"click": {"handle": "dialog:checkbox:Reverse normal"}})).unwrap();
    previewed(&mut h);
    assert_eq!(arrow_z(&h), turned);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    let f = h.app.session.doc.find_feature("Datum").unwrap();
    let solidcraft_engine::doc::FeatureKind::ConstructionPlane { plane } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(matches!(plane.unreversed(), (solidcraft_engine::doc::PlaneRef::ThreePoints { .. }, Some(false))), "{plane:?}");
}

/// #30164: an Offset Plane made through a construction point opens in Edit Feature with its
/// arrow on the plane, at the point's height, not at a Distance the window keeps unused.
#[test]
fn an_offset_plane_through_a_construction_point_has_its_arrow_on_the_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":25,"body_name":"Box"})).unwrap();
    h.app.run("construct.point.vertex", json!({"point":{"vertex":[40,30,25]},"name":"P"})).unwrap();
    let datum = h.app.run("construct.plane.offset", json!({"base":"XY","through":{"construct_point":"P"},"name":"Datum"})).unwrap()["feature"]
        .as_u64()
        .unwrap();
    assert!((plane_of(&h, "Datum").origin.z - 25.0).abs() < 1e-6, "{:?}", plane_of(&h, "Datum"));
    h.app.edit_feature(datum);
    h.settle();
    h.frames(30);
    let d = h.app.dialog.as_ref().expect("the plane's editor opens");
    assert!(matches!(crate::dialogs::offset_through_point(d), Some(Sel::ConstructionPoint { .. })), "{:?}", d.inputs);
    let arrows = crate::canvas::normal_arrows(&h.app, d);
    assert!(arrows.len() == 1 && (arrows[0].0.z - 25.0).abs() < 1e-6 && arrows[0].1.z > 0.999, "{arrows:?}");
}

/// #30164: an axis's Edit Feature form has Reverse direction, ticked for a reversed axis; the
/// window says so in its row, its preview draws the axis with its arrow at the head, the way it
/// points, and OK keeps it.
#[test]
fn edit_feature_of_a_reversed_axis_shows_reverse_direction() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let spine = h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,0,20]},"name":"Spine","reverse":true})).unwrap()
        ["feature"]
        .as_u64()
        .unwrap();
    let saved = h.app.session.doc.feature(spine).unwrap().kind.clone();
    assert!(matches!(saved, solidcraft_engine::doc::FeatureKind::ConstructionAxis { reverse: true, .. }), "{saved:?}");
    h.app.edit_feature(spine);
    h.settle();
    h.frames(30);
    let d = h.app.dialog.as_ref().expect("the axis's editor opens");
    assert_eq!(d.command(), Some("construct.axis.two_points"));
    assert!(d.reverse, "with Reverse direction ticked");
    assert!(crate::scenario::handle_at("dialog:checkbox:Reverse direction").is_some(), "the row is shown");
    previewed(&mut h);
    let shown = crate::viewport::preview_axis_segments(&h.app);
    assert_eq!(shown.len(), 1, "the preview shows the axis it makes: {shown:?}");
    let (a, b) = shown[0];
    assert!([a.x, a.y, b.x, b.y].iter().all(|c| c.abs() < 1e-9) && b.z < a.z, "on the axis, from its tail to its head (down): {shown:?}");
    // The canvas takes the dialog out of the app while it draws the arrows, so ask as it does.
    let d = h.app.dialog.take().unwrap();
    let arrows = crate::canvas::normal_arrows(&h.app, &d);
    h.app.dialog = Some(d);
    assert!(arrows.len() == 1 && arrows[0].0 == b && arrows[0].1.z < -0.999, "one arrow, at the head, pointing on: {arrows:?}");
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none(), "OK closes the editor");
    assert_eq!(h.app.session.doc.feature(spine).unwrap().kind, saved, "an unchanged OK keeps the axis as saved");
}
