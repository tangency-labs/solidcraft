//! Pre-selection fills every input of a command, each item going to the input that takes its
//! type, whether the command starts from a shortcut, the toolbar or a menu.

use crate::test_support::app_with_script as app_with;
use cad_geom::det::DetMath;
use cad_values::{Vec2, Vec3};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::geom::prelude::*;

#[test]
fn material_selector_starts_with_the_assigned_material() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":10,"width":10,"height":10}},
        {"command":"material.assign","params":{"bodies":["Body1"],"material":"Aluminum"}}
    ]));
    app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    let before = app.session.doc.to_json();
    let d = crate::dialogs::Dialog::for_command(&app, "material.assign").unwrap();
    let commands = crate::dialogs::apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["material"], "Aluminum");
    assert_eq!(app.session.doc.to_json(), before);
}

fn material_selector_fixture() -> crate::SolveApp {
    app_with(json!([
        {"command":"solid.box","params":{"length":10,"width":10,"height":10,"body_name":"Plate"}},
        {"command":"solid.box","params":{"corner":[30,0,0],"length":10,"width":10,"height":10,"body_name":"Block"}},
        {"command":"material.assign","params":{"bodies":["Plate"],"material":"Aluminum"}},
        {"command":"material.assign","params":{"bodies":["Block"],"material":"Steel"}}
    ]))
}

fn material_body(name: &str) -> Sel {
    Sel::Body { name: name.into() }
}

#[test]
fn material_selector_mixed_and_empty_targets_require_an_explicit_choice() {
    solidcraft_engine_app::install();
    let mut app = material_selector_fixture();
    let before = app.session.doc.to_json();
    for selected in [vec![], vec![material_body("Plate"), material_body("Block")]] {
        app.session.selection = selected;
        let d = crate::dialogs::Dialog::for_command(&app, "material.assign").unwrap();
        assert!(crate::dialogs::apply_commands(&app, &d).is_err());
    }
    assert_eq!(app.session.doc.to_json(), before);
}

#[test]
fn material_selector_follows_target_changes_until_a_material_is_chosen() {
    solidcraft_engine_app::install();
    let mut app = material_selector_fixture();
    app.session.selection = vec![material_body("Plate")];
    let mut d = crate::dialogs::Dialog::for_command(&app, "material.assign").unwrap();
    d.active = 0;
    d.take_box(&app.session, vec![material_body("Block")], false);
    assert_eq!(crate::dialogs::apply_commands(&app, &d).unwrap()[0].1["material"], "Steel");
    d.take_box(&app.session, vec![material_body("Plate"), material_body("Block")], false);
    assert!(crate::dialogs::apply_commands(&app, &d).is_err());
    d.pick(&app.session, material_body("Block"));
    assert_eq!(crate::dialogs::apply_commands(&app, &d).unwrap()[0].1["material"], "Aluminum");
    let crate::dialogs::Kind::Material { index, .. } = &mut d.kind else { panic!("material dialog") };
    *index = app.session.doc.material_names().iter().position(|name| name == "Copper").unwrap();
    d.take_box(&app.session, vec![material_body("Block")], false);
    let commands = crate::dialogs::apply_commands(&app, &d).unwrap();
    assert_eq!(commands[0].1["material"], "Copper");
    assert_eq!(commands[0].1["bodies"], json!(["Block"]));
}

#[test]
fn material_selector_supports_custom_materials_faces_and_default_without_editing_the_document() {
    let mut app = material_selector_fixture();
    app.run("material.create", json!({"name":"Synthetic material","density_g_cm3":0.8})).unwrap();
    app.run("material.assign", json!({"bodies":["Plate","Block"],"material":"Synthetic material"})).unwrap();
    app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
    for selection in [vec![material_body("Plate"), material_body("Block")], vec![Sel::Face { body: "Plate".into(), index: 0, point: Vec3::ZERO }]] {
        app.session.selection = selection;
        let before = app.session.doc.to_json();
        let d = crate::dialogs::Dialog::for_command(&app, "material.assign").unwrap();
        assert_eq!(crate::dialogs::apply_commands(&app, &d).unwrap()[0].1["material"], "Synthetic material");
        assert_eq!(app.session.doc.to_json(), before);
    }
    app.run("material.assign", json!({"bodies":["Plate"],"material":"Default"})).unwrap();
    app.session.selection = vec![material_body("Plate")];
    let d = crate::dialogs::Dialog::for_command(&app, "material.assign").unwrap();
    assert_eq!(crate::dialogs::apply_commands(&app, &d).unwrap()[0].1["material"], "Default");
}

#[test]
fn confirming_coplanar_body_faces_uses_one_atomic_extrusion() {
    let mut h = crate::scenario::Harness::new();
    let parent = h.app.run("component.create", json!({"name":"Imported assembly"})).unwrap()["component"].clone();
    h.app.run("component.create", json!({"name":"Part"})).unwrap();
    h.app.run("solid.box", json!({"length":30,"width":20,"height":20,"body_name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"origin":[0,0,20],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap();
    for x in [2, 10] {
        h.app.run("sketch.rectangle.two_point", json!({"p0":[x,2],"p1":[x+4,6]})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance":6,"operation":"join"})).unwrap();
    h.app.run("component.activate", json!({"component":parent})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let body = world.body("Plate").unwrap();
    h.app.session.selection = body
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .filter(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99) && (face.centroid.z - 26.0).abs() < 1e-8)
        .map(|face| Sel::Face { body: "Plate".into(), index: face.index, point: face.centroid })
        .collect();
    assert_eq!(h.app.session.selection.len(), 2);
    h.app.start("solid.extrude");
    if let Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *distance = "-7".into();
    }
    h.frames(3);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands.first().unwrap().1["faces"].as_array().unwrap().len(), 2);
    assert_eq!(commands.first().unwrap().1["face_body"], "Plate");
    assert_eq!(commands.first().unwrap().1["operation"], "cut");
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    let undo = h.app.session.undo.len();
    h.frames(3);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "busy={}, dialog={:?}", h.app.applying.is_some(), h.app.dialog);
    assert_eq!(h.app.session.doc.features.len(), 5);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let volume = solidcraft_engine::doc::kernel::measure(&h.app.session.model.state().body("Plate").unwrap().body).unwrap().volume;
    assert!((volume - 11_968.0).abs() < 1e-5, "{volume}");
}

/// #11492: faces in different planes extrude each by itself, from the body as it was picked.
/// The top, a side and an end of a 40 x 25 x 3 block, each out 10 mm: a face already grown by an
/// earlier pick would have taken a taller wall with it.
#[test]
fn confirming_faces_in_different_planes_extrudes_each_from_the_picked_body() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":25,"height":3,"body_name":"Block"})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let faces = world.body("Block").unwrap().body.faces(0.01).unwrap();
    let pick = |axis: usize, sign: f64| {
        let face = faces
            .iter()
            .find(|f| f.plane_normal.is_some_and(|n| [n.x, n.y, n.z][axis] * sign > 0.99))
            .unwrap_or_else(|| panic!("no face with normal {sign} on axis {axis}"));
        Sel::Face { body: "Block".into(), index: face.index, point: face.centroid }
    };
    h.app.session.selection = vec![pick(2, 1.0), pick(1, -1.0), pick(0, 1.0)];
    h.app.start("solid.extrude");
    if let Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *distance = "10".into();
    }
    h.frames(3);
    let undo = h.app.session.undo.len();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "dialog={:?}", h.app.dialog);
    let volume = solidcraft_engine::doc::kernel::measure(&h.app.session.model.state().body("Block").unwrap().body).unwrap().volume;
    // The block, and a prism of 10 mm on each of the three faces: 3000 + 10000 + 1200 + 750.
    assert!((volume - 14_950.0).abs() < 1e-5, "{volume}");
    assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
}

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, apply_commands};

#[test]
fn feature_mirror_and_patterns_reopen_as_feature_replays_even_for_body_creators() {
    for (cmd, params) in [
        ("solid.mirror", json!({"features":["Base"],"plane":"YZ"})),
        (
            "solid.pattern.rectangular",
            json!({"features":["Base"],"dir1":[1,0,0],"count1":4,"spacing1":20,
            "dir2":[0.6,0.8,0],"count2":2,"spacing2":20,"alignment":"center","alignment2":"center","reversed":true,"reversed2":true}),
        ),
        ("solid.pattern.circular", json!({"features":["Base"],"axis":"Z","count":6,"angle":90,"alignment":"center","reversed":true})),
    ] {
        let mut app = app_with(json!([
            {"command":"solid.box","params":{"corner":[40,0,0],"length":2,"width":2,"height":2,"name":"Base"}}
        ]));
        app.session.execute(cmd, &params).unwrap();
        let feature = app.session.doc.features.last().unwrap().clone();
        // Exercise the save/reopen boundary as well as reopening the feature editor.
        app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
        let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::FEATURES, "{cmd}");
        assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: app.session.doc.features[0].id }]);
        let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(edit, "timeline.redefine");
        assert_eq!(p["params"]["features"], json!(["Base"]));
        assert!(p["params"].get("bodies").is_none());
        app.session.execute(&edit, &p).unwrap();
        assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind, "{cmd}: accepting the reopened editor preserves its definition");
    }
}

/// #8207: a Mirror of bodies reopens with its bodies and its Operation (Join or New Body), and OK
/// keeps it so, also when the editor opens with the feature selected in the timeline (which
/// otherwise turns a pattern's objects into features). A body pattern reopens with bodies too.
#[test]
fn a_body_mirror_reopens_with_its_bodies_and_operation() {
    for (combine, from_timeline) in [(true, false), (true, true), (false, true)] {
        let mut app = app_with(json!([
            {"command":"solid.box","params":{"corner":[40,0,0],"length":2,"width":2,"height":2,"name":"Base"}}
        ]));
        let body = crate::open_meshing::session_world(&app.session).bodies[0].name.clone();
        app.session.execute("solid.mirror", &json!({"bodies":[body],"plane":"YZ","combine":combine})).unwrap();
        let feature = app.session.doc.features.last().unwrap().clone();
        app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
        if from_timeline {
            app.session.selection = vec![Sel::Feature { id: feature.id }];
        }
        let at = format!("combine {combine}, from the timeline {from_timeline}");
        let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::BODIES, "{at}: the Object Type stays Bodies");
        assert_eq!(d.inputs[0].items, vec![Sel::Body { name: body.clone() }], "{at}");
        assert_eq!(d.extra.get("combine"), Some(&json!(combine)), "{at}: the Operation stays as it was made");
        let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(edit, "timeline.redefine");
        assert_eq!(p["params"]["bodies"], json!([body]), "{at}");
        app.session.execute(&edit, &p).unwrap();
        assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind, "{at}: accepting the reopened editor preserves it");
    }
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"corner":[40,0,0],"length":2,"width":2,"height":2,"name":"Base"}}
    ]));
    let body = crate::open_meshing::session_world(&app.session).bodies[0].name.clone();
    app.session.execute("solid.pattern.rectangular", &json!({"bodies":[body],"dir1":[1,0,0],"count1":3,"spacing1":5})).unwrap();
    let feature = app.session.doc.features.last().unwrap().clone();
    app.session.selection = vec![Sel::Feature { id: feature.id }];
    let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES, "a body pattern reopens with bodies");
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: body }]);
}

/// #3567: an Offset Plane built on a face reopened with its Plane input empty when the face's
/// plane origin lay off the face (here the world origin's foot, beside the box), so OK asked to
/// pick a plane first. It reopens with the face, and OK keeps the plane on it.
#[test]
fn offset_plane_on_a_face_reopens_with_the_face() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":40,"width":30,"height":20,"corner":[10,0,0],"body_name":"Plate"}},
        {"command":"construct.plane.offset","params":{"base":{"face":[30,0,10]},"offset":10,"name":"Side"}}
    ]));
    let side = app.session.doc.find_feature("Side").unwrap().clone();
    let d = crate::dialogs::for_feature(&app, side.id, None).unwrap();
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { body, .. }] if body == "Plate"), "{:?}", d.inputs[0].items);
    let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(edit, "timeline.redefine");
    app.session.execute(&edit, &p).unwrap();
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    let state = app.session.model.state();
    let plane = state.construct.iter().find(|c| c.name == "Side").map(|c| c.geom.clone());
    assert!(matches!(plane, Some(solidcraft_engine::doc::construct::ConstructGeom::Plane(pl)) if (pl.origin.y + 10.0).abs() < 1e-9), "{plane:?}");
}

/// Offset Plane from a sketch: a sketch selected before the tool starts, or clicked in the
/// Browser or History while its Plane waits, is the plane it is built on; the arrow sits at the
/// middle of the sketch's geometry, and the plane comes out there.
#[test]
fn offset_plane_takes_a_sketch_as_its_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Outline"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [100, 100], "p1": [140, 120]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Outline").unwrap().id;
    h.app.session.selection = vec![Sel::Feature { id: sketch }];
    h.app.start("construct.plane.offset");
    h.frames(1);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: sketch }]);
    let (at, n) = crate::canvas::anchor(&h.app, d).unwrap();
    assert!((at - Vec3::new(120.0, 110.0, 0.0)).len() < 1e-9 && n.is_some_and(|n| (n.z - 1.0).abs() < 1e-9), "{at:?} {n:?}");
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["base"], json!({"sketch": sketch}));
    // Cleared and Plane made the active pick again, then the sketch clicked in the Browser.
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items.clear();
    d.active = 0;
    assert!(crate::browser::pick_sketch_into_dialog(&mut h.app, sketch));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Feature { id: sketch }]);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (id, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    assert!((pl.origin.x - 120.0).abs() < 1e-6 && (pl.origin.y - 110.0).abs() < 1e-6, "{pl:?}");
    // It reopens with the sketch picked.
    let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(reopened.inputs[0].items, vec![Sel::Feature { id: sketch }]);
    // A curve of the sketch selected first stands for the sketch too.
    h.app.session.selection = vec![Sel::SketchCurve { id: "l1".into(), sketch: Some(sketch) }];
    h.app.start("construct.plane.offset");
    h.frames(1);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Feature { id: sketch }]);
}

/// #31406: a circle of a finished sketch selected in the view is no axis for Circular Pattern.
#[test]
fn a_selected_sketch_circle_is_not_a_circular_patterns_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Ring"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[40,0],"diameter":10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Ring").unwrap().id;
    let circle = h.app.session.doc.sketch(sketch).unwrap().curves[0].id.clone();
    h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: circle }];
    h.app.start("solid.pattern.circular");
    h.frames(1);
    let d = h.app.dialog.as_ref().unwrap();
    let axis = d.inputs.iter().find(|i| i.label == "Axis").unwrap();
    assert!(axis.items.is_empty(), "{:?}", axis.items);
}

/// #39318: a line of a finished sketch selected in the view before the window opens is its axis or
/// direction, as a click on it in the open window is.
#[test]
fn a_selected_sketch_line_fills_the_axis_or_direction() {
    for (command, label) in [("solid.pattern.circular", "Axis"), ("solid.revolve", "Axis"), ("solid.pattern.rectangular", "Direction")] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Guide"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[40,0],[40,30]],"ids":["guide"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("Guide").unwrap().id;
        h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: "guide".into() }];
        h.app.start(command);
        h.frames(1);
        let line = Sel::SketchCurve { id: "guide".into(), sketch: Some(sketch) };
        let d = h.app.dialog.as_ref().unwrap();
        let filled: Vec<_> = d.inputs.iter().filter(|i| i.items.contains(&line)).map(|i| i.label).collect();
        assert_eq!(filled, [label], "{command}: {:?}", d.inputs);
    }
}

/// #39318: a window that takes sketch curves as well as an axis keeps taking a selected line as
/// its curve.
#[test]
fn a_selected_sketch_line_stays_the_curve_of_a_surface_revolve() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Guide"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[40,0],[40,30]],"ids":["guide"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Guide").unwrap().id;
    h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: "guide".into() }];
    h.app.start("surface.revolve");
    h.frames(1);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::SketchCurve { id: "guide".into(), sketch: Some(sketch) }]);
    assert!(d.inputs[1].items.is_empty(), "{:?}", d.inputs[1].items);
}

/// #39318: a point of a finished sketch selected before the window opens fills its point input.
/// Editing a plane made without a point takes none from the selection.
#[test]
fn a_selected_sketch_point_fills_the_point_input() {
    let mut app = app_with(json!([
        {"command":"construct.plane.offset","params":{"base":"XY","offset":5,"name":"Shelf"}},
        {"command":"sketch.create","params":{"plane":"XY","offset":10,"name":"Marks"}},
        {"command":"sketch.point","params":{"point":[10,10],"id":"mark"}},
        {"command":"sketch.finish","params":{}}
    ]));
    let sketch = app.session.doc.find_feature("Marks").unwrap().id;
    let selected = Sel::ExternalSketchPoint { sketch, id: "mark".into() };
    let point = Sel::SketchPoint { id: format!("{sketch}:mark") };
    let xy = Sel::Plane { name: "XY".into(), feature: None };

    let d = start(&mut app, vec![selected.clone(), xy.clone()], "construct.plane.offset");
    assert_eq!(d.inputs[0].items, vec![xy]);
    assert_eq!(d.inputs[1].items, vec![point.clone()], "Through point");
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["through"], json!({"sketch": sketch, "point": "mark"}));

    for (command, input) in [("construct.plane.tangent", 2), ("construct.point.vertex", 0), ("construct.axis.two_points", 0)] {
        app.dialog = None;
        let d = start(&mut app, vec![selected.clone()], command);
        assert_eq!(d.inputs[input].items, vec![point.clone()], "{command}");
    }

    app.dialog = None;
    app.session.selection = vec![selected];
    let shelf = app.session.doc.find_feature("Shelf").unwrap().id;
    let d = crate::dialogs::for_feature(&app, shelf, None).unwrap();
    assert!(d.inputs[1].items.is_empty(), "{:?}", d.inputs[1].items);
}

/// #39318: a selected line is no joint alignment before the joint's sides are picked, one line or
/// point is no datum of Align Scan, and a sketch's own origin is no loft section.
#[test]
fn a_selected_sketch_line_or_point_stays_out_of_inputs_that_cannot_use_it() {
    let mut app = app_with(json!([
        {"command":"sketch.create","params":{"plane":"XY","offset":10,"name":"Marks"}},
        {"command":"sketch.line","params":{"points":[[40,0],[40,30]],"ids":["guide"]}},
        {"command":"sketch.point","params":{"point":[10,10],"id":"mark"}},
        {"command":"sketch.finish","params":{}}
    ]));
    let sketch = app.session.doc.find_feature("Marks").unwrap().id;
    let line = Sel::ExternalSketchCurve { sketch, id: "guide".into() };
    let point = |id: &str| Sel::ExternalSketchPoint { sketch, id: id.into() };
    for (command, selection) in [("joint.create", vec![line.clone()]), ("scan.align", vec![line, point("mark")])] {
        app.session.selection = selection;
        let d = crate::dialogs::Dialog::for_command(&app, command).unwrap();
        assert!(d.inputs.iter().all(|i| i.items.is_empty()), "{command}: {:?}", d.inputs);
    }
    app.session.selection = vec![point("origin"), point("mark")];
    let d = crate::dialogs::Dialog::for_command(&app, "solid.loft").unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::SketchPoint { id: format!("{sketch}:mark") }]);
}

/// #31406: a line of a finished sketch selected in the view before Rib or Web opens is the
/// window's curve.
#[test]
fn rib_and_web_start_with_the_selected_sketch_line() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Ribs"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[30,0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("Ribs").unwrap().id;
        // A click on the line in the view selects it as a curve of that sketch.
        h.app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: "l1".into() }];
        h.app.start(command);
        h.frames(1);
        let line = Sel::SketchCurve { id: "l1".into(), sketch: Some(sketch) };
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![line], "{command}");
    }
}

/// An Offset Plane on a face from a design saved before planes took the face's middle: editing it
/// with its face still picked keeps its origin where it was (`centred: false`), so what is
/// sketched on it stays put; a new face pick takes the face's middle.
#[test]
fn an_older_offset_plane_on_a_face_keeps_its_origin_when_edited() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":40,"width":20,"height":10,"body_name":"Plate"}},
        {"command":"construct.plane.offset","params":{"base":{"face":[30,15,10]},"offset":5,"centred":false,"name":"Old"}}
    ]));
    let old = app.session.doc.find_feature("Old").unwrap().clone();
    let d = crate::dialogs::for_feature(&app, old.id, None).unwrap();
    let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["params"]["centred"], json!(false), "{p}");
    assert!(p["params"].get("keep_origin").is_none(), "{p}");
    app.session.execute(&edit, &p).unwrap();
    let state = app.session.model.state();
    let plane = state.construct.iter().find(|c| c.name == "Old").map(|c| c.geom.clone());
    assert!(
        matches!(plane, Some(solidcraft_engine::doc::construct::ConstructGeom::Plane(pl)) if pl.origin.len() < 15.0 + 1e-9 && (pl.origin.z - 15.0).abs() < 1e-9),
        "{plane:?}"
    );
    // The face picked again: the edit takes its middle.
    let mut d = crate::dialogs::for_feature(&app, old.id, None).unwrap();
    let face = d.inputs[0].items[0].clone();
    d.inputs[0].items.clear();
    d.pick(&app.session, face);
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(p["params"].get("centred").is_none(), "{p}");
}

/// #15151: the preview used the design's YZ plane, but OK offset the active component's YZ.
#[test]
fn offset_plane_in_a_rotated_component_keeps_the_picked_world_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Part:1","axis":[0,1,0],"angle":"90 deg"})).unwrap();
    h.call("ui.camera", json!({"distance":1200}));
    h.call("ui.set", json!({"showOrigin":true}));
    h.step(&json!({"click":{"plane":"YZ"}})).unwrap();
    h.app.start("construct.plane.offset");
    h.settle();
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[-380,0,0]}],"ctrl":true})).unwrap();
    let (origin, normal) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(origin.dist(Vec3::ZERO) < 1e-8);
    assert!(normal.unwrap().dist(Vec3::X) < 1e-8);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let planes = solidcraft_engine::view::construction_planes(&h.app.session);
    let (_, _, plane) = planes.iter().find(|(_, name, _)| name == "Plane1").unwrap();
    assert!(plane.normal().dist(Vec3::X) < 1e-8, "{plane:?}");
    assert!(plane.origin.dist(Vec3::new(-380., 0., 0.)) < 1e-3, "{plane:?}");

    let id = h.app.session.doc.find_feature("Plane1").unwrap().id;
    h.app.edit_feature(id);
    h.frames(3);
    assert!(crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).is_some());
    h.step(&json!({"click":{"handle":"dialog:clear:Plane"}})).unwrap();
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, Sel::Plane { name: "XY".into(), feature: None });
    h.app.dialog = Some(d);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.app.applying.is_some() && std::time::Instant::now() < deadline {
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.settle();
    assert!(h.app.dialog.is_none() && h.app.applying.is_none(), "{:?}", h.app.dialog);
    let planes = solidcraft_engine::view::construction_planes(&h.app.session);
    let (_, _, plane) = planes.iter().find(|(_, name, _)| name == "Plane1").unwrap();
    assert!(plane.normal().dist(Vec3::Z) < 1e-8, "a replacement pick must discard the saved base: {plane:?}");
}

#[test]
fn offset_plane_world_bases_reopen_after_the_component_moves_again() {
    for name in ["XY", "XZ", "YZ"] {
        let mut app = app_with(json!([
            {"command":"component.create","params":{"name":"Part","grounded":false}},
            {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}}
        ]));
        app.session.selection = vec![Sel::Plane { name: name.into(), feature: None }];
        let mut d = crate::dialogs::Dialog::for_command(&app, "construct.plane.offset").unwrap();
        d.kind = Kind::OffsetPlane { offset: "-12 mm".into() };
        let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
        app.session.execute(&command, &params).unwrap();
        let world_plane =
            |app: &crate::SolveApp| solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == "Plane1").unwrap().2;
        let picked = cad_values::Plane::named(name).unwrap();
        let made = world_plane(&app);
        assert!(made.origin.dist(picked.normal() * -12.) < 1e-8, "{name}: {made:?}");
        assert!(made.normal().dist(picked.normal()) < 1e-8, "{name}: {made:?}");
        app.session.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[3,4,5],"axis":[1,0,0],"angle":"25 deg"})).unwrap();
        let before = world_plane(&app);
        let id = app.session.doc.find_feature("Plane1").unwrap().id;
        let mut d = crate::dialogs::for_feature(&app, id, None).unwrap();
        let (origin, normal) = crate::canvas::anchor(&app, &d).unwrap();
        assert!(normal.unwrap().dist(before.normal()) < 1e-8);
        assert!(origin.dist(before.origin + before.normal() * 12.) < 1e-8);
        d.kind = Kind::OffsetPlane { offset: "9 mm".into() };
        let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
        app.session.execute(&command, &params).unwrap();
        let after = world_plane(&app);
        assert!(after.normal().dist(before.normal()) < 1e-8, "{name}: {after:?}");
        assert!(after.origin.dist(before.origin + before.normal() * 21.) < 1e-8, "{name}: {after:?}");
    }
}

#[test]
fn offset_plane_local_origin_edits_keep_the_component_frame() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}},
        {"command":"construct.plane.offset","params":{"base":"YZ","offset":"10 mm"}}
    ]));
    let feature = app.session.doc.find_feature("Plane1").unwrap().clone();
    let key = solidcraft_engine::origins::key(&app.session.doc.first_path(feature.component), "YZ");
    let base = app.session.origin_plane(&key).unwrap();
    let mut d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Plane { name: key.clone(), feature: None }]);
    let (origin, normal) = crate::canvas::anchor(&app, &d).unwrap();
    assert!(origin.dist(base.origin) < 1e-8);
    assert!(normal.unwrap().dist(base.normal()) < 1e-8);
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
    d.active = 0;
    d.pick(&app.session, Sel::Plane { name: "YZ".into(), feature: None });
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    let (_, _, plane) = solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == "Plane1").unwrap();
    assert!(plane.origin.dist(Vec3::X * 10.) < 1e-8);
    assert!(plane.normal().dist(Vec3::X) < 1e-8);

    // A fresh pick of the active component's own datum remains local, without a self-reference.
    app.session.selection = vec![Sel::Plane { name: key, feature: None }];
    let d = crate::dialogs::Dialog::for_command(&app, "construct.plane.offset").unwrap();
    let (_, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(params["base"], "YZ");
    assert!(crate::canvas::anchor(&app, &d).unwrap().1.unwrap().dist(base.normal()) < 1e-8);
}

/// #28326: Mirror inside a moved active component picking the viewport's design origin plane ("YZ")
/// mirrors across that world plane rather than the moved component's own local YZ plane, and
/// preserves the plane when reopened for editing (whether the component or root is active).
#[test]
fn mirror_in_moved_component_uses_shown_world_origin_plane() {
    let world_box = |app: &SolveApp, body: &str| {
        let b = app.session.world_state().unwrap().body(body).unwrap_or_else(|| panic!("no body `{body}`")).mesh().bounds();
        (b.min, b.max)
    };
    let assert_box = |got: (Vec3, Vec3), want: (Vec3, Vec3)| {
        assert!(got.0.dist(want.0) < 1e-6 && got.1.dist(want.1) < 1e-6, "got {got:?}, want {want:?}");
    };

    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Desk","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Desk:1","translate":[200,30,40],"axis":[0,1,0],"angle":"90 deg"}},
        {"command":"component.create","params":{"name":"Leg","grounded":false}},
        {"command":"solid.box","params":{"corner":[-5,-5,0],"length":10,"width":10,"height":40,"body_name":"LegBody"}},
        {"command":"occurrence.move","params":{"occurrence":"Leg:1","translate":[0,0,50]}},
        {"command":"component.activate","params":{"component":"Desk"}}
    ]));
    let desk = app.session.active_component;
    let desk_key = solidcraft_engine::origins::key(&app.session.doc.first_path(desk), "YZ");
    let (src_lo, src_hi) = world_box(&app, "LegBody");
    let want_world_yz = (Vec3::new(-src_hi.x, src_lo.y, src_lo.z), Vec3::new(-src_lo.x, src_hi.y, src_hi.z));

    // Picking the design root origin plane ("YZ", as shown in the viewport) mirrors across world YZ.
    let mut d = crate::dialogs::Dialog::for_command(&app, "solid.mirror").unwrap();
    d.active = 0;
    d.pick(&app.session, Sel::Body { name: "LegBody".into() });
    d.active = 1;
    d.pick(&app.session, Sel::Plane { name: "YZ".into(), feature: None });
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(command, "solid.mirror");
    assert!(params["plane"].is_object(), "world origin plane must be passed explicitly for moved active component: {params}");
    assert_eq!(app.session.mirror_meets(&params).unwrap(), Some(false), "leg far from world YZ defaults to New Body");
    let reply = app.session.execute(&command, &params).unwrap();
    let mirror_id = reply["feature"].as_u64().unwrap();
    let copy = reply["created_bodies"][0].as_str().unwrap().to_string();
    assert_box(world_box(&app, &copy), want_world_yz);

    // Reopening the Mirror for editing (both while Desk is active and while root is active) and
    // clicking OK unchanged keeps the exact world YZ mirror plane.
    for active in [desk, 0] {
        app.session.execute("component.activate", &json!({"component": active})).unwrap();
        let edit = crate::dialogs::for_feature(&app, mirror_id, None).unwrap();
        let (edit_cmd, edit_params) = apply_commands(&app, &edit).unwrap().remove(0);
        app.session.execute(&edit_cmd, &edit_params).unwrap();
        assert_box(world_box(&app, &copy), want_world_yz);
    }

    // Picking the active component's own origin datum stays local (PlaneRef::Origin) and reopens
    // showing the component's own datum key rather than the world origin plane.
    app.session.execute("component.activate", &json!({"component": desk})).unwrap();
    let mut local_d = crate::dialogs::Dialog::for_command(&app, "solid.mirror").unwrap();
    local_d.active = 0;
    local_d.pick(&app.session, Sel::Body { name: "LegBody".into() });
    local_d.active = 1;
    local_d.pick(&app.session, Sel::Plane { name: desk_key.clone(), feature: None });
    let (local_cmd, local_params) = apply_commands(&app, &local_d).unwrap().remove(0);
    assert_eq!(local_params["plane"], json!("YZ"));
    let local_reply = app.session.execute(&local_cmd, &local_params).unwrap();
    let local_id = local_reply["feature"].as_u64().unwrap();
    let local_copy = local_reply["created_bodies"][0].as_str().unwrap().to_string();
    let local_saved = app.session.doc.feature(local_id).unwrap().kind.clone();
    let mut reopened_local = crate::dialogs::for_feature(&app, local_id, None).unwrap();
    assert_eq!(reopened_local.inputs[1].items, vec![Sel::Plane { name: desk_key, feature: None }]);
    let (re_cmd, re_params) = apply_commands(&app, &reopened_local).unwrap().remove(0);
    app.session.execute(&re_cmd, &re_params).unwrap();
    assert_eq!(app.session.doc.feature(local_id).unwrap().kind, local_saved);

    // Re-picking world "YZ" while editing that local-origin mirror (even while root is active)
    // replaces it with the world YZ plane.
    app.session.execute("component.activate", &json!({"component": 0})).unwrap();
    reopened_local.active = 1;
    reopened_local.pick(&app.session, Sel::Plane { name: "YZ".into(), feature: None });
    let (switch_cmd, switch_params) = apply_commands(&app, &reopened_local).unwrap().remove(0);
    app.session.execute(&switch_cmd, &switch_params).unwrap();
    assert_box(world_box(&app, &local_copy), want_world_yz);
}

#[test]
fn offset_plane_foreign_datum_edits_keep_the_reference() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Source","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Source:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}}
    ]));
    let key = solidcraft_engine::origins::key(&app.session.doc.first_path(app.session.active_component), "YZ");
    app.session.execute("component.activate", &json!({"component":0})).unwrap();
    app.session.execute("component.create", &json!({"name":"Part","grounded":false})).unwrap();
    app.session.selection = vec![Sel::Plane { name: key.clone(), feature: None }];
    let mut d = crate::dialogs::Dialog::for_command(&app, "construct.plane.offset").unwrap();
    d.kind = Kind::OffsetPlane { offset: "10 mm".into() };
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(params["base"], key);
    app.session.execute(&command, &params).unwrap();
    let feature = app.session.doc.find_feature("Plane1").unwrap().clone();
    let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Plane { name: key.clone(), feature: None }]);
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
    app.session.execute("occurrence.move", &json!({"occurrence":"Source:1","translate":[3,4,5]})).unwrap();
    let base = app.session.origin_plane(&key).unwrap();
    let (_, _, plane) = solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == "Plane1").unwrap();
    assert!(plane.origin.dist(base.origin + base.normal() * 10.) < 1e-8);
    assert!(plane.normal().dist(base.normal()) < 1e-8);
}

#[test]
fn offset_plane_local_origin_aliases_reopen_with_their_arrows() {
    for (alias, item) in [("Top", "XY"), ("Front", "XZ"), ("Right", "YZ")] {
        let mut app = app_with(json!([
            {"command":"component.create","params":{"name":"Part","grounded":false}},
            {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}},
            {"command":"construct.plane.offset","params":{"base":alias,"offset":"10 mm"}}
        ]));
        let feature = app.session.doc.find_feature("Plane1").unwrap().clone();
        let key = solidcraft_engine::origins::key(&app.session.doc.first_path(feature.component), item);
        let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
        assert_eq!(d.inputs[0].items, vec![Sel::Plane { name: key.clone(), feature: None }]);
        let expected = app.session.origin_plane(&key).unwrap();
        let (origin, normal) = crate::canvas::anchor(&app, &d).unwrap();
        assert!(origin.dist(expected.origin) < 1e-8);
        assert!(normal.unwrap().dist(expected.normal()) < 1e-8);
        let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
        app.session.execute(&command, &params).unwrap();
        assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
    }
}

#[test]
fn offset_plane_through_a_fixed_point_reopens_in_world_coordinates() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40],"axis":[0,1,0],"angle":"90 deg"}},
        {"command":"construct.plane.offset","params":{"base":{"origin":[0,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"through":{"point":[17,20,30]}}}
    ]));
    let feature = app.session.doc.find_feature("Plane1").unwrap().clone();
    let mut d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert!(matches!(&d.inputs[1].items[..], [Sel::Vertex { point, .. }] if point.dist(Vec3::new(17.,20.,30.)) < 1e-8));
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(params["params"]["through"]["type"], "point");
    app.session.execute(&command, &params).unwrap();
    let (_, _, plane) = solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == "Plane1").unwrap();
    assert!(plane.normal().dist(Vec3::X) < 1e-8);
    assert!(plane.origin.dist(Vec3::X * 17.) < 1e-8);
    d.active = 1;
    d.pick(&app.session, Sel::Vertex { body: String::new(), point: Vec3::new(18., 20., 30.) });
    assert!(!d.extra.contains_key("through"), "a new point must discard the saved reference");
}

#[test]
fn offset_plane_on_a_moved_face_keeps_its_through_point_when_edited() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,0,0]}},
        {"command":"solid.box","params":{"corner":[20,0,0],"length":10,"width":10,"height":10}},
        {"command":"construct.plane.offset","params":{"base":{"face":[30,5,5]},"through":{"point":[25,5,5]}}}
    ]));
    let world_plane =
        |app: &crate::SolveApp| solidcraft_engine::view::construction_planes(&app.session).into_iter().find(|(_, n, _)| n == "Plane1").unwrap().2;
    let before = world_plane(&app);
    assert!((before.origin.x - 25.).abs() < 1e-8, "{before:?}");
    let id = app.session.doc.find_feature("Plane1").unwrap().id;
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    assert!(matches!(&d.inputs[0].items[..], [Sel::Face { .. }]));
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    let after = world_plane(&app);
    assert!(after.origin.dist(before.origin) < 1e-8, "{after:?}");
    assert!(after.normal().dist(before.normal()) < 1e-8);
}

#[test]
fn feature_pattern_controls_preview_without_committing_and_cancel_cleanly() {
    for command in ["solid.pattern.rectangular", "solid.pattern.circular"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"corner":[40,0,0],"length":2,"width":2,"height":2,"name":"Base"})).unwrap();
        let source = h.app.session.doc.features[0].id;
        h.app.session.selection = vec![Sel::Feature { id: source }];
        h.step(&json!({"start":command})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[1].items = vec![Sel::Axis { name: if command.ends_with("rectangular") { "X".into() } else { "Z".into() }, feature: None }];
        if command.ends_with("rectangular") {
            d.inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
        }
        let saved = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.frames(3);
        for handle in ["dialog:Alignment:Center", "dialog:Alignment:Flip direction"] {
            h.step(&json!({"click":{"handle":handle}})).unwrap();
        }
        if command.ends_with("rectangular") {
            for handle in ["dialog:Alignment 2:Center", "dialog:Alignment 2:Flip direction"] {
                h.step(&json!({"click":{"handle":handle}})).unwrap();
            }
        }
        let d = h.app.dialog.as_ref().unwrap();
        let (_, p) = apply_commands(&h.app, d).unwrap().remove(0);
        assert_eq!(p["alignment"], json!("center"));
        assert_eq!(p["reversed"], json!(true));
        if command.ends_with("rectangular") {
            assert_eq!(p["alignment2"], json!("center"));
            assert_eq!(p["reversed2"], json!(true));
        }
        assert_eq!(h.app.session.doc.to_json(), saved);
        assert_eq!(h.app.session.undo.len(), undo);
        wait_feature_preview(&mut h);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(3);
        assert!(h.app.dialog.is_none());
        assert!(!h.app.preview.active);
        assert_eq!(h.app.session.doc.to_json(), saved);
    }
}

#[test]
fn circular_body_pattern_direction_controls_preview_and_survive_reopening() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.add", json!({"name":"arc_angle","expression":"90 deg"})).unwrap();
    h.app.run("solid.box", json!({"corner":[40,0,0],"length":2,"width":2,"height":2,"body_name":"Peg"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Peg".into() }, Sel::Axis { name: "Z".into(), feature: None }];
    h.step(&json!({"start":"solid.pattern.circular"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::PatternCirc { count, angle } = &mut d.kind else { panic!("circular pattern dialog") };
    *count = "3".into();
    *angle = "arc_angle".into();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.frames(3);
    for handle in ["dialog:Alignment:Flip direction", "dialog:Alignment:Center"] {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
    }
    let (command, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(params["bodies"], json!(["Peg"]));
    assert!(params.get("features").is_none());
    assert_eq!(params["angle"], "arc_angle");
    assert_eq!(params["count"], "3");
    assert_eq!(params["reversed"], true);
    assert_eq!(params["alignment"], "center");
    wait_feature_preview(&mut h);
    assert_eq!(h.app.session.doc.to_json(), before, "the controls only change the preview until OK");
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none());
    assert!(!h.app.preview.active);
    assert_eq!(h.app.session.doc.to_json(), before, "Cancel keeps the source design");

    h.app.run(&command, params).unwrap();
    let feature = h.app.session.doc.features.last().unwrap().clone();
    h.app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap());
    h.app.session.selection = vec![Sel::Feature { id: feature.id }];
    let d = crate::dialogs::for_feature(&h.app, feature.id, None).unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Peg".into() }]);
    let (edit, params) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!(edit, "timeline.redefine");
    assert_eq!(params["params"]["reversed"], true);
    assert_eq!(params["params"]["alignment"], "center");
    assert_eq!(params["params"]["angle"], "arc_angle");
    h.app.run(&edit, params).unwrap();
    assert_eq!(h.app.session.doc.feature(feature.id).unwrap().kind, feature.kind);

    h.app.dialog = crate::dialogs::for_feature(&h.app, feature.id, None);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Alignment:Flip direction"}})).unwrap();
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(params["params"]["reversed"], false, "the reopened body pattern can change direction again");
}

/// #36068: a Rectangular Pattern of bodies set by Quantity and Total Length takes no negative
/// length, so each direction has Flip direction, as a pattern of features has. It is off until
/// clicked, the preview goes where the applied copies do, and editing the pattern keeps it.
#[test]
fn rectangular_body_pattern_total_length_flips_each_direction_and_survives_reopening() {
    use solidcraft_engine::doc::{FeatureKind, PatternDistance, PatternKind};
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Block".into() }];
    h.step(&json!({"start":"solid.pattern.rectangular"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES);
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    d.inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    d.extra.insert("distance1".into(), json!("count_total"));
    d.extra.insert("distance2".into(), json!("count_total"));
    let Kind::PatternRect { count, extent, count2, extent2, .. } = &mut d.kind else { panic!("rectangular pattern dialog") };
    (*count, *extent, *count2, *extent2) = ("3".into(), "59.74 mm".into(), "2".into(), "40 mm".into());
    let before = h.app.session.doc.to_json();
    h.frames(3);
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    for key in ["reversed", "reversed2"] {
        assert_ne!(params[key], true, "off until it is clicked: {params}");
    }
    for row in ["dialog:row:Alignment", "dialog:row:Alignment 2"] {
        assert!(crate::scenario::rect_of(row).is_some(), "a pattern of bodies shows {row}");
    }
    for handle in ["dialog:Alignment:Flip direction", "dialog:Alignment 2:Flip direction"] {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let (command, params) = commands[0].clone();
    assert_eq!(params["bodies"], json!(["Block"]));
    assert_eq!((&params["distance1"], &params["extent1"], &params["reversed"]), (&json!("count_total"), &json!("59.74 mm"), &json!(true)));
    assert_eq!((&params["distance2"], &params["extent2"], &params["reversed2"]), (&json!("count_total"), &json!("40 mm"), &json!(true)));
    wait_feature_preview(&mut h);
    // The seed fills 0 to 10 mm each way. The copies end 59.74 mm and 40 mm back from its far
    // sides: at x = 10 - 59.74 and y = 10 - 40.
    let low = |state: &solidcraft_engine::doc::ModelState| {
        state.bodies.iter().map(|b| b.mesh().bounds().min).fold([f64::INFINITY; 2], |low, min| [low[0].min(min.x), low[1].min(min.y)])
    };
    let preview = h.app.session.preview_world(&commands).unwrap();
    let previewed = low(&preview.after);
    assert_eq!(preview.after.bodies.len(), 6);
    assert!((previewed[0] + 49.74).abs() < 1e-6 && (previewed[1] + 30.0).abs() < 1e-6, "{previewed:?}");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.to_json(), before, "Cancel keeps the source design");

    h.app.run(&command, params).unwrap();
    let applied = h.app.session.world_state().unwrap();
    assert_eq!(applied.bodies.len(), 6);
    assert_eq!(low(&applied), previewed, "the result is where the preview was");

    // Reopened and redefined with nothing changed, both directions stay flipped.
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.dialog = crate::dialogs::for_feature(&h.app, id, None);
    h.frames(3);
    let (edit, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(edit, "timeline.redefine");
    h.app.dialog = None;
    h.app.run(&edit, params).unwrap();
    let kind = &h.app.session.doc.feature(id).unwrap().kind;
    assert!(
        matches!(
            kind,
            FeatureKind::Pattern {
                pattern: PatternKind::Rectangular {
                    distance1: PatternDistance::CountTotal,
                    distance2: PatternDistance::CountTotal,
                    reversed: true,
                    reversed2: true,
                    ..
                },
                ..
            }
        ),
        "{kind:?}"
    );
    assert_eq!(low(&h.app.session.world_state().unwrap()), previewed);

    // And one direction can be turned back on its own.
    h.app.dialog = crate::dialogs::for_feature(&h.app, id, None);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Alignment:Flip direction"}})).unwrap();
    let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!((&params["params"]["reversed"], &params["params"]["reversed2"]), (&json!(false), &json!(true)));
}

#[track_caller]
fn wait_feature_preview(h: &mut crate::scenario::Harness) {
    // A large faceted thread can outlive 300 UI frames on a busy CI host. This checks
    // completion, not preview speed; use a bounded wall-clock wait for the worker.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while std::time::Instant::now() < deadline {
        h.frames(2);
        if !h.app.preview.busy && (h.app.preview.active || h.app.preview.error.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        h.app.preview.active && !h.app.preview.busy,
        "preview failed: active={} busy={} error={:?} dialog={:?}",
        h.app.preview.active,
        h.app.preview.busy,
        h.app.preview.error,
        h.app.dialog
    );
    assert!(h.app.preview.error.is_none());
}

#[test]
fn transform_face_preview_rotates_about_the_pick_and_cancel_leaves_the_block_intact() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    let point = Vec3::new(4.0, 2.0, 10.0);
    let body = h.app.session.model.state();
    let index = body.body("Body1").unwrap().body.face_at_point(point).unwrap().unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Body1".into(), index, point }];
    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.app.start("solid.transform_face");
    let dialog = h.app.dialog.as_mut().unwrap();
    let Kind::TransformFace { translate, axis, angle, explicit_pivot, .. } = &mut dialog.kind else { panic!("expected face form") };
    assert!(!*explicit_pivot);
    assert_eq!(*axis, 2);
    translate[2] = "2 mm".into();
    *axis = 0;
    *angle = "45 deg".into();
    wait_feature_preview(&mut h);
    assert_eq!(h.app.preview.replaced, ["Body1"]);
    assert!(h.app.preview.moving_layer().is_none());
    // Tilt about y=2, z=10 then raise by 2: the roof is z=10+y. The bottom stays at zero.
    assert!((h.app.preview.bounds.max.z - 20.0).abs() < 1e-7 && h.app.preview.bounds.min.z.abs() < 1e-7, "{:?}", h.app.preview.bounds);
    let volume = |app: &SolveApp| solidcraft_engine::kernel::measure(&app.session.model.state().body("Body1").unwrap().body).unwrap().volume;
    assert!((volume(&h.app) - 1000.0).abs() < 1e-6);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none() && !h.app.preview.active && h.app.preview.replaced.is_empty());
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!((volume(&h.app) - 1000.0).abs() < 1e-6);
}

#[test]
fn transform_face_dragging_an_arrow_then_a_ring_keeps_both_motions_until_ok() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    let point = Vec3::new(5.0, 2.0, 10.0);
    h.app.cam = h.app.cam.looking_from(Vec3::X); // See the Z arrow and the X ring face-on.
    h.app.cam.target = point;
    h.app.cam.distance = 100.0;
    h.app.session.selection = vec![picked(&h.app, Vec3::new(5.0, 5.0, 10.0), point)];
    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let count = h.app.session.doc.features.len();
    h.app.start("solid.transform_face");
    h.frames(3);

    // Move four world millimetres from the published arrow grip, rather than clicking on the face.
    let grip = h.at(&json!({"handle":"move_z"})).unwrap();
    let from = h.at(&json!({"world":[5,2,10]})).unwrap();
    let to = h.at(&json!({"world":[5,2,14]})).unwrap();
    let end = [grip[0] + to[0] - from[0], grip[1] + to[1] - from[1]];
    h.step(&json!({"drag":[grip,end],"steps":12,"ctrl":true})).unwrap();
    wait_feature_preview(&mut h);
    assert!((h.app.preview.bounds.max.z - 14.0).abs() < 1e-5, "{:?}", h.app.preview.bounds);
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);

    // Looking from +X, 45° about X is counterclockwise on screen (screen Y points down).
    let centre = h.at(&json!({"handle":"move_ball"})).unwrap();
    let grip = h.at(&json!({"handle":"move_rx"})).unwrap();
    let (dx, dy) = (grip[0] - centre[0], grip[1] - centre[1]);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let end = [centre[0] + s * (dx + dy), centre[1] + s * (dy - dx)];
    h.step(&json!({"drag":[grip,end],"steps":12})).unwrap();
    wait_feature_preview(&mut h);
    // The roof is z = 10 + (y - 2) + 4. Dropping the first drag would leave it 4 mm too low.
    assert!((h.app.preview.bounds.max.z - 22.0).abs() < 1e-5, "{:?}", h.app.preview.bounds);
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), count + 1);
    let volume = solidcraft_engine::kernel::measure(&h.app.session.model.state().body("Body1").unwrap().body).unwrap().volume;
    // The unsnapped arrow was positioned in screen pixels. Compare mean height at the
    // same length tolerance as the preview, not volume at that length tolerance.
    assert!((volume / 100.0 - 17.0).abs() < 1e-5, "expected mean height 17 mm, got {}", volume / 100.0);
}

#[test]
fn transform_face_ring_drags_restore_expressions_and_compose_about_world_axes() {
    use crate::dialogs::transform_face::drag;
    use crate::gizmo::{self, Change, Drag, Handle};

    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":10,"width":10,"height":10}},
        {"command":"parameters.add","params":{"name":"tilt","expression":"0 deg"}}
    ]));
    app.session.selection = vec![face(&app, Vec3::new(5.0, 5.0, 10.0))];
    app.start("solid.transform_face");
    let mut d = app.dialog.take().unwrap();
    let Kind::TransformFace { angle, .. } = &mut d.kind else { panic!("expected face form") };
    *angle = "tilt".into();
    let ring = |d: &mut Dialog, axis, degrees: f64, started, done| {
        drag(
            &app,
            d,
            Drag { handle: Handle::Ring(axis), change: Change::Rotate { axis, angle: degrees.to_radians() }, started, done },
            solidcraft_engine::view::GridDrawContext::default(),
        );
    };
    let params = |d: &Dialog| apply_commands(&app, d).unwrap().remove(0).1;
    let before = params(&d);
    assert_eq!(before["angle"], "tilt");
    ring(&mut d, 0, 30.0, true, false);
    assert_ne!(params(&d)["angle"], "tilt");
    ring(&mut d, 0, 0.0, false, true);
    assert_eq!(params(&d), before);

    ring(&mut d, 0, 90.0, true, true);
    ring(&mut d, 1, 30.0, true, false);
    ring(&mut d, 1, 90.0, false, true);
    let p = params(&d);
    let [x, y, z]: [f64; 3] = serde_json::from_value(p["axis"].clone()).unwrap();
    let angle = app.session.doc.eval(p["angle"].as_str().unwrap(), ValueKind::Angle).unwrap();
    let rotation = gizmo::rotation(Vec3::new(x, y, z), angle);
    // First X then world Y: X -> -Z, Y -> X, Z -> -Y. The second ring travelled
    // 90 degrees total, not 30 degrees followed by another 90.
    for (basis, expected) in [(Vec3::X, -Vec3::Z), (Vec3::Y, Vec3::X), (Vec3::Z, -Vec3::Y)] {
        assert!(gizmo::apply(&rotation, basis).dist(expected) < 1e-12, "{p}");
    }
}

#[test]
fn transform_face_ring_snaps_write_whole_degrees() {
    use crate::dialogs::transform_face::drag;
    use crate::gizmo::{Change, Drag, Handle};

    let mut app = app_with(json!([{"command":"solid.box","params":{"length":10,"width":10,"height":10}}]));
    app.session.selection = vec![face(&app, Vec3::new(5.0, 5.0, 10.0))];
    app.start("solid.transform_face");
    let mut d = app.dialog.take().unwrap();
    // The ring snaps in 5° steps held in radians; 3 and 6 steps do not convert back exactly.
    let ring = |d: &mut Dialog, axis, steps: f64| {
        let change = Change::Rotate { axis, angle: steps * 5f64.to_radians() };
        drag(&app, d, Drag { handle: Handle::Ring(axis), change, started: true, done: true }, solidcraft_engine::view::GridDrawContext::default());
    };
    let written = |d: &Dialog| apply_commands(&app, d).unwrap().remove(0).1["angle"].clone();
    for (steps, expected) in [(3.0, "15 deg"), (6.0, "30 deg")] {
        let Kind::TransformFace { angle, .. } = &mut d.kind else { panic!("expected face form") };
        *angle = "0 deg".into();
        ring(&mut d, 0, steps);
        assert_eq!(written(&d), expected);
    }
    // A turn about another world axis composes into a custom axis; its angle is rounded too.
    ring(&mut d, 1, 6.0);
    let text = written(&d);
    let degrees = text.as_str().and_then(|t| t.strip_suffix(" deg")).unwrap_or_else(|| panic!("an angle in degrees: {text}"));
    assert!(degrees.split_once('.').map_or(0, |(_, f)| f.len()) <= 4, "{text}");
    let Kind::TransformFace { axis, .. } = &d.kind else { panic!("expected face form") };
    assert_eq!(*axis, 3, "the turn composes into a custom axis");
}

#[test]
fn transform_face_pick_pivot_on_corner_middle_and_face_center() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.preferences.snap_points = false; // Explicit picking does not require background hover snaps.
    let pick = picked(&h.app, Vec3::new(5.0, 5.0, 10.0), Vec3::new(3.0, 4.0, 10.0));
    h.app.session.selection = vec![pick.clone()];
    h.app.cam = h.app.cam.looking_from(Vec3::Z);
    h.app.cam.target = Vec3::new(5.0, 5.0, 10.0);
    h.app.cam.distance = 48.0;
    h.app.start("solid.transform_face");
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::TransformFace { translate, axis, angle, .. } = &mut d.kind else { panic!("expected face form") };
    translate[2] = "2 mm".into();
    *axis = 0;
    *angle = "45 deg".into();
    let original = h.app.session.doc.to_json();
    // A +45° tilt about (x,y0,10), then +2 in Z, has its highest point at z = 22 - y0.
    for (x, y) in [(5., 5.), (5., 0.), (10., 0.)] {
        wait_feature_preview(&mut h);
        h.step(&json!({"click":{"handle":"dialog:Pivot"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Pivot:ui.transform_face.pick_on_face"}})).unwrap();
        h.frames(3);
        assert!(!h.app.preview.active, "pick the pivot on the untransformed face");
        if (x, y) == (5.0, 5.0) {
            // Inside the face but not on one of its markers. It must not replace the face or pivot.
            h.step(&json!({"click":{"world":[2.5,2.5,10]}})).unwrap();
            assert!(crate::dialogs::transform_face::pivot_face(h.app.dialog.as_ref().unwrap()).is_some());
        }
        h.step(&json!({"click":{"world":[x,y,10]}})).unwrap();
        assert!(crate::dialogs::transform_face::pivot_face(h.app.dialog.as_ref().unwrap()).is_none(), "click at ({x},{y}) must set the pivot");
        wait_feature_preview(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items.as_slice(), std::slice::from_ref(&pick));
        let triad = crate::dialogs::transform_face::triad(&h.app, d).unwrap();
        assert!(triad.center.dist(Vec3::new(x, y, 12.0)) < 1e-7, "pivot after translation: {:?}", triad.center);
        assert!((h.app.preview.bounds.max.z - (22.0 - y)).abs() < 1e-7);
        assert_eq!(h.app.session.doc.to_json(), original, "repicking only changes the preview");
    }
    h.step(&json!({"key":"Enter"})).unwrap();
    let feature = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let triad = crate::dialogs::transform_face::triad(&h.app, d).unwrap();
    assert!(triad.center.dist(Vec3::new(10.0, 0.0, 12.0)) < 1e-7, "reopened corner pivot: {:?}", triad.center);
}

#[test]
fn transform_face_ok_creates_one_feature_and_edit_redefines_the_same_face_and_motion() {
    let mut h = crate::scenario::Harness::new();
    for (name, expression) in [("lift", "2 mm"), ("halfspan", "5 mm"), ("tilt", "8 deg")] {
        h.app.run("parameters.add", json!({"name":name,"expression":expression})).unwrap();
    }
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    let count = h.app.session.doc.features.len();
    let pick = face(&h.app, Vec3::new(5.0, 5.0, 10.0));
    h.app.session.selection = vec![pick];
    h.app.start("solid.transform_face");
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::TransformFace { translate, axis, custom_axis, explicit_pivot, origin, angle } = &mut d.kind else { panic!("expected face form") };
    translate[2] = "lift".into();
    *axis = 3;
    *custom_axis = ["0.6", "0.8", "0"].map(String::from);
    *explicit_pivot = true;
    *origin = ["halfspan", "halfspan", "2 * halfspan"].map(String::from);
    *angle = "tilt".into();
    h.frames(3);
    // Accept with Enter so the following timeline double-click starts a fresh click sequence.
    // A click on OK within the same multi-click interval counts toward egui's triple-click.
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), count + 1);
    let feature = h.app.session.doc.features.last().unwrap().clone();
    let saved_names = feature.face_names.clone();
    assert_eq!(saved_names.len(), 1);
    let volume =
        |h: &crate::scenario::Harness| solidcraft_engine::kernel::measure(&h.app.session.model.state().body("Body1").unwrap().body).unwrap().volume;
    // Pivot in the middle of the top: its mean height remains 10 + lift despite the tilt.
    assert!((volume(&h) - 1200.0).abs() < 1e-6);
    h.step(&json!({"click":{"handle":format!("timeline:{}",feature.name)},"double":true})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.editing, Some((feature.id, None)));
    assert!(matches!(&d.inputs[0].items[..], [Sel::Face { body, .. }] if body == "Body1"));
    let cmds = apply_commands(&h.app, d).unwrap();
    let [(cmd, edit)] = cmds.as_slice() else { panic!("expected one redefine") };
    assert_eq!(cmd, "timeline.redefine");
    assert_eq!(edit["feature"], feature.id);
    assert_eq!(edit["command"], "solid.transform_face");
    let p = &edit["params"];
    assert_eq!(p["body"], "Body1");
    assert_eq!(p["translate"][2], "lift");
    let axis: [f64; 3] = serde_json::from_value(p["axis"].clone()).unwrap();
    for (component, expected) in axis.into_iter().zip([0.6, 0.8, 0.0]) {
        assert!((component - expected).abs() < 1e-14, "restored axis: {axis:?}");
    }
    assert_eq!(p["angle"], "tilt");
    assert_eq!(p["origin"], json!(["halfspan", "halfspan", "2 * halfspan"]));
    let Kind::TransformFace { translate, axis, explicit_pivot, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("expected face form") };
    assert!(*explicit_pivot && *axis == 3);
    translate[2] = "2 * lift".into();
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), count + 1);
    assert_eq!(h.app.session.doc.feature(feature.id).unwrap().face_names, saved_names);
    assert!((volume(&h) - 1400.0).abs() < 1e-6);
}

#[test]
fn saved_feature_pattern_vectors_are_visible_clearable_and_replaceable() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"name":"Base"})).unwrap();
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"features":["Base"],"dir1":[1,1,0],"count1":2,"spacing1":30,
        "dir2":[0.6,0.8,0],"count2":2,"spacing2":50}),
        )
        .unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call":"ui.editFeature","params":{"feature":id}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:clear:Direction 2"}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let (_, p) = apply_commands(&h.app, d).unwrap().remove(0);
    assert!(p["params"].get("dir2").is_none(), "clearing the saved second vector makes a single row: {d:?} -> {p}");
    assert_eq!(p["params"]["dir1"], json!([1.0, 1.0, 0.0]));
    h.step(&json!({"click":{"handle":"dialog:clear:Direction"}})).unwrap();
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, Sel::Axis { name: "X".into(), feature: None });
    let (_, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(p["params"]["dir1"], json!([1.0, 0.0, 0.0]));
}

#[test]
fn feature_mirror_picks_clear_preview_and_replay_the_source_cut() {
    let mut h = crate::scenario::Harness::new();
    for (cmd, p) in [
        ("solid.box", json!({"length":100,"width":50,"height":5,"corner":[0,0,0]})),
        ("solid.hole", json!({"position":[30,25,5],"diameter":4,"name":"Hole"})),
        ("construct.plane.offset", json!({"base":"YZ","offset":50,"name":"Mid"})),
    ] {
        h.app.run(cmd, p).unwrap();
    }
    let source = Sel::Feature { id: h.app.session.doc.find_feature("Hole").unwrap().id };
    let mid = Sel::Plane { name: "Mid".into(), feature: Some(h.app.session.doc.find_feature("Mid").unwrap().id) };
    h.app.session.selection = vec![source.clone()];
    h.step(&json!({"start":"solid.mirror"})).unwrap();
    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 0;
    d.pick(&h.app.session, source.clone());
    assert!(d.inputs[0].items.is_empty());
    d.pick(&h.app.session, source);
    d.active = 1;
    d.pick(&h.app.session, mid.clone());
    wait_feature_preview(&mut h);
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":"dialog:clear:Mirror Plane"}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty());
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    let d = h.app.dialog.as_mut().unwrap();
    d.pick(&h.app.session, mid.clone());
    wait_feature_preview(&mut h);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    h.step(&json!({"until":{"dialog":null,"features":4}})).unwrap();
    let state = h.app.session.world_state().unwrap();
    assert_eq!(state.bodies.len(), 1, "a mirrored hole cuts the plate instead of copying it");
    assert_eq!(state.bodies[0].body.classify_point(Vec3::new(70.0, 25.0, 2.5)).unwrap(), solidcraft_engine::kernel::PointClass::Outside);
    let mirror = h.app.session.doc.features.last().unwrap().id;
    let reopened = crate::dialogs::for_feature(&h.app, mirror, None).unwrap();
    assert_eq!(reopened.inputs[0].accept, crate::selection::FEATURES);
    assert_eq!(reopened.inputs[1].items, vec![mid]);
}

#[test]
fn a_face_extrude_keeps_the_picked_body_when_faces_coincide() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":40,"width":30,"height":20,"body_name":"Other"}},
        {"command":"solid.box","params":{"length":40,"width":30,"height":20,"body_name":"Wall"}}
    ]));
    let before = app.session.model.state();
    let pick = Sel::Face { body: "Wall".into(), index: 2, point: Vec3::new(40.0, 15.0, 10.0) };
    let d = start(&mut app, vec![pick], "solid.extrude");
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(params["face_body"], json!("Wall"));
    app.session.execute(&command, &params).unwrap();
    let after = app.session.model.state();
    assert_eq!(after.bodies.len(), 2);
    assert!(after.body("Other").unwrap().body.same(&before.body("Other").unwrap().body));
    assert_eq!(after.body("Wall").unwrap().body.classify_point(Vec3::new(49.0, 15.0, 10.0)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
}

/// #14456: the Sweep tool takes a planar face of a body as its profile, as Extrude and Revolve
/// do. The dialog sends the face and the body it is on, and the sweep runs from that face.
#[test]
fn a_sweep_takes_a_body_face_as_its_profile() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"corner":[-5,-5,0],"length":10,"width":10,"height":10,"body_name":"Block"}},
        {"command":"sketch.create","params":{"plane":"XZ","name":"P"}},
        {"command":"sketch.line","params":{"points":[[0,-10],[0,-50]]}},
        {"command":"sketch.finish","params":{}}
    ]));
    let face = crate::dialogs::face_sel(&app.session, Vec3::new(0.0, 0.0, 10.0)).unwrap();
    let curve = app.session.world_state().unwrap().sketches.last().unwrap().sketch.curves.first().unwrap().id.clone();
    let d = start(&mut app, vec![face, Sel::SketchCurve { id: curve, sketch: None }], "solid.sweep");
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(command, "solid.sweep");
    assert_eq!(params["face_body"], json!("Block"));
    assert_eq!(params["face"], json!([0.0, 0.0, 10.0]));
    app.session.execute(&command, &params).unwrap();
    let state = app.session.world_state().unwrap();
    // The design has a body, so the sweep joins: the column stands on the face it was swept
    // from, and the block it stands on grows into it.
    assert_eq!(state.bodies.len(), 1);
    let block = state.body("Block").unwrap();
    assert_eq!(block.body.classify_point(Vec3::new(0.0, 0.0, 30.0)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
    assert_eq!(block.body.classify_point(Vec3::new(0.0, 0.0, 5.0)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
}

#[test]
fn path_plane_click_retains_source_and_previews_then_edits_in_place() {
    let mut h = crate::scenario::Harness::new();
    let source = h.app.run("sketch.create", json!({"plane":"XY","name":"Bridge"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let wire = h.app.run("sketch.line3d", json!({"points":[[10,20,10],[30,35,40]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Other"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let duplicate = h.app.run("sketch.line3d", json!({"points":[[-30,0,0],[-20,0,0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    assert_eq!(wire, duplicate, "exercise duplicate curve ids in different sketches");
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.set_origin_shown(false);
    h.settle();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("construct.plane.along_path");
    h.frames(2);
    h.step(&json!({"click":{"world":[20,27.5,25]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["path"]["sketch"], json!(source));
    let history = h.app.session.undo.len();
    let count = h.app.session.doc.features.len();
    let preview = h.app.session.preview_visible_world(&commands).unwrap();
    let built = crate::preview::compute(&h.app.session, &commands, crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark())).unwrap();
    assert!(!built.scene.xray.is_empty(), "construction preview must contain visible geometry");
    let plane = preview.after.construct.last().unwrap();
    let solidcraft_engine::doc::construct::ConstructGeom::Plane(pl) = plane.geom else { panic!("plane") };
    assert!(pl.origin.dist(Vec3::new(20.0, 27.5, 25.0)) < 1e-6);
    assert_eq!(h.app.session.doc.features.len(), count);
    assert_eq!(h.app.session.undo.len(), history);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let feature = h.app.session.doc.features.last().unwrap().clone();
    assert_eq!(h.app.session.undo.len(), history + 1);
    h.app.edit_feature(feature.id);
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(matches!(d.kind,Kind::PathPlane{sketch:Some(s),..} if s==source));
    if let Kind::PathPlane { t, .. } = &mut d.kind {
        *t = "0.25".into();
    }
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(h.app.session.doc.features.len(), count + 1);
    let p = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|p| p.0 == feature.id).unwrap().2;
    assert!(p.origin.dist(Vec3::new(15.0, 23.75, 17.5)) < 1e-6, "{p:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
}

#[test]
fn cylinder_emboss_empty_target_face_applies_automatic_wrap_and_deboss() {
    for deboss in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"})).unwrap();
        let initial = h
            .app
            .session
            .model
            .state()
            .body("Sleeve")
            .unwrap()
            .body
            .mesh(&solidcraft_engine::kernel::MeshTolerance::chord(1e-4))
            .unwrap()
            .measure()
            .volume;
        let sketch =
            h.app.run("sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"})).unwrap()["sketch"]
                .as_u64()
                .unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
        h.app.start("solid.emboss");
        h.frames(2);
        if deboss {
            h.settle();
            h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
            h.step(&json!({"click":{"handle":"dialog:Type:Deboss"}})).unwrap();
        }
        let dialog = h.app.dialog.as_ref().unwrap();
        assert!(dialog.inputs[1].items.is_empty());
        let commands = apply_commands(&h.app, dialog).unwrap();
        assert!(commands[0].1.get("face").is_none());
        let preview = h.app.session.preview_world(&commands).unwrap();
        let expected = if deboss { -19.0 } else { 21.0 };
        let preview_delta =
            preview.after.body("Sleeve").unwrap().body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(1e-4)).unwrap().measure().volume
                - initial;
        assert!(
            (preview_delta - expected).abs() < 0.05,
            "deboss={deboss}, preview delta={preview_delta}, expected={expected}, commands={commands:?}"
        );
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        let feature = h.app.session.doc.features.last().unwrap().clone();
        let solidcraft_engine::doc::FeatureKind::Emboss { face: Some(face), deboss: actual, .. } = &feature.kind else {
            panic!("automatic Apply must save its cylinder anchor: {:?}", feature.kind)
        };
        assert_eq!(*actual, deboss);
        assert_eq!(face.body, "Sleeve");
        assert!(
            (h.app
                .session
                .model
                .state()
                .body("Sleeve")
                .unwrap()
                .body
                .mesh(&solidcraft_engine::kernel::MeshTolerance::chord(1e-4))
                .unwrap()
                .measure()
                .volume
                - initial
                - expected)
                .abs()
                < 0.05
        );
        h.app.edit_feature(feature.id);
        h.frames(2);
        assert!(matches!(h.app.dialog.as_ref().unwrap().inputs[1].items.first(), Some(Sel::Face { body, .. }) if body == "Sleeve"));
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(h.app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
    }
}

#[test]
fn cylinder_emboss_target_face_and_edit_keep_the_anchored_operation() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":{"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]},"name":"Badge"})).unwrap()["sketch"]
        .as_u64()
        .unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection = vec![Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.emboss");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1);
    let planar = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(planar[0].1.get("face").is_none());
    h.call("ui.dialogInput", json!({"index":1}));
    h.call("ui.view", json!({"view":"back"}));
    h.frames(2);
    h.step(&json!({"click":{"world":[0,10,7.5]}})).unwrap();
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!(matches!(dialog.inputs[1].items.first(), Some(Sel::Face { body, .. }) if body == "Sleeve"));
    let commands = apply_commands(&h.app, dialog).unwrap();
    assert_eq!(commands[0].1["targets"], json!(["Sleeve"]));
    assert!(commands[0].1.get("face").is_some());
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let feature = h.app.session.doc.features.last().unwrap().id;
    let before = serde_json::to_value(&h.app.session.doc.feature(feature).unwrap().kind).unwrap();
    h.app.edit_feature(feature);
    h.frames(2);
    let edited = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(edited[0].0, "timeline.redefine");
    assert_eq!(edited[0].1["params"]["targets"], json!(["Sleeve"]));
    assert!(edited[0].1["params"].get("face").is_some());
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(serde_json::to_value(&h.app.session.doc.feature(feature).unwrap().kind).unwrap(), before);
}

#[test]
fn cylinder_emboss_edit_retains_second_source_and_author_paths_and_all_profiles() {
    let mut h = crate::scenario::Harness::new();
    let source = h.app.run("component.create", json!({"name":"Source","grounded":false})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Source:1","axis":[0,0,1],"angle":"90 deg","translate":[50,0,0]})).unwrap();
    let source_second = h.app.run("occurrence.copy", json!({"component":source,"translate":[80,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    let author = h.app.run("component.create", json!({"name":"Author"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Author:1","axis":[1,0,0],"angle":"90 deg","translate":[-100,40,30]})).unwrap();
    let author_second = h.app.run("occurrence.copy", json!({"component":author,"translate":[0,100,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":author,"occurrence":author_second})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"origin":[120,0,0],"x_dir":[0,-1,0],"y_dir":[0,0,1]},"name":"Badge"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let target = h.app.session.occurrence_bodies(&[source_second], false).unwrap().into_iter().next().unwrap();
    let feature = h.app.run("solid.emboss", json!({"sketch":"Badge","profiles":"all","face":[120,0,7.5],"depth":"1mm","targets":[target]})).unwrap()
        ["feature"]
        .as_u64()
        .unwrap();
    let before = h.app.session.doc.feature(feature).unwrap().clone();
    let solidcraft_engine::doc::FeatureKind::Emboss { face: Some(face), .. } = &before.kind else { panic!("selected face") };
    assert_eq!(face.path, vec![source_second]);
    assert_eq!(face.author_path, vec![author_second]);
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.edit_feature(feature);
    h.frames(2);
    let dialog = h.app.dialog.as_ref().unwrap();
    let Sel::Face { body, point, .. } = &dialog.inputs[1].items[0] else { panic!("refilled face") };
    assert_eq!(body, &target);
    assert!(point.dist(Vec3::new(120.0, 0.0, 7.5)) < 1e-8);
    let commands = apply_commands(&h.app, dialog).unwrap();
    assert_eq!(commands[0].1["params"]["profiles"], json!("all"));
    let Sel::Profile { sketch, index } = dialog.inputs[0].items[0] else { panic!("refilled profile") };
    let plane = crate::dialogs::emboss_profile_plane(&h.app, sketch).unwrap().unwrap();
    assert!(plane.origin.dist(Vec3::new(120.0, 0.0, 0.0)) < 1e-8, "{plane:?}");
    let mut guide = crate::gpu::GpuScene::default();
    crate::viewport::profile_fill(&mut guide, &h.app, sketch, index, egui::Color32::BLUE, egui::Color32::BLUE);
    let (vertices, remainder) = guide.trans.as_chunks::<{ crate::gpu::TRI_SIZE }>();
    assert!(remainder.is_empty() && !vertices.is_empty());
    let lift = h.app.cam.back() * (h.app.cam.half_height() * 0.002);
    for vertex in vertices {
        let coordinate = |offset| f32::from_le_bytes(vertex[offset..offset + 4].try_into().unwrap()) as f64;
        let point = Vec3::new(coordinate(0), coordinate(4), coordinate(8)) - lift;
        assert!((point.x - 120.0).abs() < 1e-4 && point.y.abs() < 2.01 && (4.99..=10.01).contains(&point.z), "{point:?}");
    }
    let preview = h.app.session.preview_world(&commands).unwrap();
    let volume = preview.after.body(&target).unwrap().mesh().measure().volume;
    assert!(volume > preview.before.body(&target).unwrap().mesh().measure().volume + 10.0);
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    let built = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
    assert!(built.replaced.contains(&target) && !built.scene.tris.is_empty(), "{:?}", built.replaced);
    let source_first = h.app.session.doc.occurrence_of(source).unwrap().id;
    h.app.run("browser.visibility", json!({"paths":[[source_first]],"visible":false})).unwrap();
    let hidden = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
    assert_eq!(hidden.replaced, vec![target.clone()]);
    let visible = h.app.session.preview_visible_world(&commands).unwrap();
    assert!(visible.before.body("Sleeve").is_none() && visible.after.body("Sleeve").is_none());
    assert!(visible.after.body(&target).is_some() && !hidden.scene.tris.is_empty());
    let mut shared = h.app.session.scratch();
    shared.execute("component.activate", &json!({"component":source,"occurrence":source_first})).unwrap();
    let new_body = shared
        .preview_visible_world(&[("solid.box".into(), json!({"body_name":"NewPreview","length":2,"width":2,"height":2,"operation":"new"}))])
        .unwrap();
    let added = new_body.after.bodies.iter().filter(|body| new_body.before.body(&body.name).is_none()).collect::<Vec<_>>();
    assert_eq!(added.len(), 1, "{:?}", added.iter().map(|body| &body.name).collect::<Vec<_>>());
    assert!(added[0].name.contains("Source:2"), "{}", added[0].name);
    let doc = h.app.session.doc.to_json();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    let selection = h.app.session.selection.clone();
    let Kind::Emboss { depth, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Emboss editor") };
    *depth = "2 mm".into();
    let changed = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let changed_preview = h.app.session.preview_world(&changed).unwrap();
    assert!(changed_preview.after.body(&target).unwrap().mesh().measure().volume > volume + 10.0);
    let mut invalid = changed.clone();
    invalid[0].1["params"]["depth"] = json!("unknown_depth");
    assert!(h.app.session.preview_world(&invalid).is_err());
    assert_eq!(h.app.session.doc.to_json(), doc);
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert_eq!(h.app.session.selection, selection);
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.feature(feature).unwrap().kind, before.kind);
    h.app.edit_feature(feature);
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let after = h.app.session.doc.feature(feature).unwrap();
    assert_eq!(after.kind, before.kind);
    assert_eq!(after.face_names, before.face_names);
    assert_eq!(h.app.session.active_component, 0);
}

#[test]
fn cylinder_emboss_profile_guide_uses_target_or_unique_foreign_sketch_frame() {
    for target_owned in [true, false] {
        let mut h = crate::scenario::Harness::new();
        let source = if target_owned {
            h.app.run("component.create", json!({"name":"Source","grounded":false})).unwrap()["component"].as_u64().unwrap()
        } else {
            0
        };
        h.app.run("solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"})).unwrap();
        let (profile_owner, expected, target, face) = if target_owned {
            h.app.run("occurrence.move", json!({"occurrence":"Source:1","axis":[0,0,1],"angle":"90 deg","translate":[50,0,0]})).unwrap();
            let second = h.app.run("occurrence.copy", json!({"component":source,"translate":[80,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
            let target = h.app.session.occurrence_bodies(&[second], false).unwrap().remove(0);
            (source, Vec3::new(120.0, 0.0, 0.0), target, json!([120, 0, 7.5]))
        } else {
            let profile = h.app.run("component.create", json!({"name":"Profile","grounded":false})).unwrap()["component"].as_u64().unwrap();
            h.app.run("occurrence.move", json!({"occurrence":"Profile:1","axis":[0,0,1],"angle":"90 deg","translate":[50,20,0]})).unwrap();
            (profile, Vec3::new(0.0, 10.0, 0.0), "Sleeve".to_string(), json!([0, 10, 7.5]))
        };
        let plane = if target_owned {
            json!({"origin":[40,0,0],"x_dir":[0,-1,0],"y_dir":[0,0,1]})
        } else {
            json!({"origin":[0,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]})
        };
        let sketch = h.app.run("sketch.create", json!({"plane":plane,"name":"Badge"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        let feature =
            h.app.run("solid.emboss", json!({"sketch":sketch,"profiles":"all","face":face,"depth":"1mm","targets":[target]})).unwrap()["feature"]
                .as_u64()
                .unwrap();
        h.app.edit_feature(feature);
        h.frames(2);
        assert!(crate::dialogs::emboss_profile_plane(&h.app, sketch).unwrap().unwrap().origin.dist(expected) < 1e-8);
        if !target_owned {
            h.app.run("occurrence.copy", json!({"component":profile_owner,"translate":[100,0,0]})).unwrap();
            assert!(crate::dialogs::emboss_profile_plane(&h.app, sketch).unwrap_err().contains("ambiguous"));
            let mut guide = crate::gpu::GpuScene::default();
            crate::viewport::profile_fill(&mut guide, &h.app, sketch, 0, egui::Color32::BLUE, egui::Color32::BLUE);
            assert!(guide.trans.is_empty() && guide.lines.is_empty());
        }
    }
}

fn boxed() -> SolveApp {
    app_with(json!([{"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}}]))
}

/// The face of Body1 whose centre is at `c`.
fn face(app: &SolveApp, c: Vec3) -> Sel {
    let st = app.session.model.state();
    let b = st.body("Body1").unwrap();
    let f = b.body.faces(0.01).unwrap().into_iter().find(|f| f.centroid.dist(c) < 1e-6).unwrap();
    Sel::Face { body: "Body1".into(), index: f.index, point: c }
}

fn edge(app: &SolveApp, p: Vec3) -> Sel {
    let st = app.session.model.state();
    let m = st.body("Body1").unwrap().mesh();
    let i = m.edges.iter().position(|e| e.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) < 1e-9)).unwrap();
    Sel::Edge { body: "Body1".into(), index: i, point: p }
}

fn start(app: &mut SolveApp, sels: Vec<Sel>, id: &str) -> Dialog {
    app.session.selection = sels;
    app.start(id);
    app.dialog.clone().unwrap()
}

#[test]
fn profiles_then_extrude_takes_them_all() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 5}},
        {"command": "sketch.circle.center", "params": {"center": [20, 0], "radius": 5}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let sk = app.session.doc.features.first().unwrap().id;
    let d = start(&mut app, vec![Sel::Profile { sketch: sk, index: 0 }, Sel::Profile { sketch: sk, index: 1 }], "solid.extrude");
    assert_eq!(d.inputs[0].items.len(), 2);
    assert!(d.focus, "the value box takes the keyboard");
    assert!(apply_commands(&app, &d).is_ok());
}

/// #684: with nothing selected, Extrude and Revolve take the last sketch's single profile only
/// while no feature uses it yet. A cube's sketch lies on its bottom face: taking that profile
/// again made the dialog default to Cut, so OK cut into the part nobody had picked.
#[test]
fn used_profile_of_the_last_sketch_is_not_pre_picked() {
    let mut h = crate::scenario::Harness::new();
    let base = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance":20})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    let features = h.app.session.doc.features.len();
    h.call("ui.start", json!({"command":"solid.extrude"}));
    h.frames(2);
    let ui = h.call("ui.selection", json!({}))["result"].clone();
    assert_eq!(ui["selection"], json!([]));
    // Join also shows its empty Target Bodies (#17657).
    assert_eq!(
        ui["dialog"],
        json!([{"label":"Profiles","items":[]},{"label":"Target Bodies","items":[]}]),
        "the extruded sketch's profile is taken again"
    );
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Extrude { operation: 1, auto_op: true, .. }), "Join, not Cut: {:?}", d.kind);
    assert_eq!(d.active, 0, "picks go to Profiles");
    // OK with nothing picked builds nothing: the cube stays whole.
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_some(), "OK waits for a pick");
    assert_eq!(h.app.session.doc.features.len(), features);
    h.step(&json!({"expect":{"bodies":1,"volume":8000}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    // Revolve takes the same default.
    h.app.start("solid.revolve");
    h.frames(2);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "Revolve takes the used profile");
    h.step(&json!({"key":"Escape"})).unwrap();
    // A sketch being edited still offers its profile, used or not.
    h.app.edit_sketch(base);
    h.frames(2);
    h.app.start("solid.extrude");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Profile { sketch: base, index: 0 }]);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.finish_sketch();
    // A new sketch on the top face, not used yet, is taken right after Finish Sketch.
    let top = h.app.run("sketch.create", json!({"plane":{"origin":[0,0,20],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,5],"p1":[15,15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.extrude");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch: top, index: 0 }]);
    assert!(matches!(d.kind, Kind::Extrude { operation: 1, .. }), "a boss on the top face joins: {:?}", d.kind);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    h.step(&json!({"expect":{"bodies":1,"volume":9000}})).unwrap();
}

/// #684: what stops the pre-pick is a feature building from the sketch's profile (not just an
/// extrude), anywhere in the timeline; a feature that only follows its curves does not.
#[test]
fn profile_use_not_curve_use_stops_the_pre_pick() {
    // A surface patch fills the sketch's region.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Region"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.patch", "params": {"sketch": "Region"}},
    ]));
    assert_eq!(app.session.doc.features.len(), 2);
    assert!(start(&mut app, vec![], "solid.extrude").inputs[0].items.is_empty(), "the patched region is taken again");
    // Rolled back to just after the sketch: the extrude after the marker still builds from it.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Base"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 20]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"distance": 20}},
        {"command": "timeline.roll_to", "params": {"position": 1}},
    ]));
    let base = app.session.doc.features.first().unwrap().id;
    assert_eq!(app.session.world_state().unwrap().sketch(base).map(|s| s.profiles.len()), Some(1));
    assert!(start(&mut app, vec![], "solid.extrude").inputs[0].items.is_empty(), "the rolled-back extrude's profile is taken");
    // A pipe follows the circle; the disc inside it is used by nothing.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Path"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 20, "id": "c"}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.pipe", "params": {"path_sketch": "Path", "path": ["c"], "diameter": 4}},
    ]));
    let path = app.session.doc.features.first().unwrap().id;
    assert_eq!(app.session.doc.features.len(), 2);
    assert_eq!(start(&mut app, vec![], "solid.extrude").inputs[0].items, vec![Sel::Profile { sketch: path, index: 0 }]);
}

#[test]
fn edges_then_fillet_takes_them_with_chains() {
    let mut app = boxed();
    let (a, b) = (edge(&app, Vec3::new(0.0, 0.0, 10.0)), edge(&app, Vec3::new(20.0, 0.0, 20.0)));
    let d = start(&mut app, vec![a, b], "solid.fillet");
    assert_eq!(d.inputs[0].items.len(), 2, "box edges are not tangent to others");
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["edges"].as_array().unwrap().len(), 2);

    // #3370: on a bar with rounded ends and a slot whose wall lies on the seam between the flat
    // top and the rounded end, picking the slot's sharp top edge must not chain the two smooth
    // seams that continue it in a straight line.
    let mut h = crate::scenario::Harness::new();
    for (cmd, p) in [
        ("sketch.create", json!({"plane": "YZ", "name": "Stadium"})),
        ("sketch.line", json!({"points": [[0, -9.5], [25, -9.5]]})),
        ("sketch.arc.center_point", json!({"center": [25, 0], "start": [25, -9.5], "end": [25, 9.5]})),
        ("sketch.line", json!({"points": [[25, 9.5], [0, 9.5]]})),
        ("sketch.arc.center_point", json!({"center": [0, 0], "start": [0, 9.5], "end": [0, -9.5]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "Stadium", "distance": 14})),
        ("solid.box", json!({"corner": [3.5, -12, -10], "length": 6, "width": 12, "height": 20, "operation": "cut"})),
    ] {
        h.app.run(cmd, p).unwrap();
    }
    let slot_top = crate::viewport::grouped_selection(&h.app.session, &edge(&h.app, Vec3::new(6.5, 0.0, 9.5)));
    h.app.session.selection = slot_top.clone();
    h.app.start("solid.fillet");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, slot_top, "smooth stadium seams are not chained onto a sharp slot edge");

    // On a rounded slot extrusion, picking one straight top edge chains the 4 tangent top edges;
    // unticking Tangent Chain leaves only the picked edge, and ticking it again re-chains all 4.
    let mut h = crate::scenario::Harness::new();
    for (cmd, p) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.slot.center_to_center", json!({"p0":[-20,0],"p1":[20,0],"width":20})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance":10})),
    ] {
        h.app.run(cmd, p).unwrap();
    }
    let top_line = crate::viewport::grouped_selection(&h.app.session, &edge(&h.app, Vec3::new(0.0, 10.0, 10.0)));
    h.app.session.selection = top_line.clone();
    h.app.start("solid.fillet");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 4);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, top_line);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 4);
    // Picking while Tangent Chain is off adds only that edge; unpicking with Tangent Chain on removes its chain.
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, top_line);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, top_line[0].clone());
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
}

#[test]
fn face_then_extrude_press_pulls_it() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let d = start(&mut app, vec![top], "solid.extrude");
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1.get("face").is_some());
}

/// Press Pull on a hole's wall offsets it, rather than refusing it as Extrude does (#2873).
#[test]
fn curved_face_then_press_pull_offsets_it() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.cylinder", "params": {"radius": 5, "height": 20, "base": [20, 15, 0], "operation": "cut"}}
    ]));
    let st = app.session.model.state();
    let wall = st.body("Body1").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_none()).unwrap().index;
    drop(st);
    let d = start(&mut app, vec![Sel::Face { body: "Body1".into(), index: wall, point: Vec3::new(25.0, 15.0, 10.0) }], "solid.press_pull");
    assert!(matches!(d.kind, Kind::OffsetFaces { .. }));
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "solid.offset_face");
}

/// Press Pull with nothing selected: a click on a hole's wall reopens it as Offset Face, a click
/// on the top keeps the extrude (#2873).
#[test]
fn press_pull_then_curved_face_offsets_it() {
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.cylinder", "params": {"radius": 5, "height": 20, "base": [20, 15, 0], "operation": "cut"}}
    ]);
    let mut app = app_with(script.clone());
    let st = app.session.model.state();
    let wall = st.body("Body1").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_none()).unwrap().index;
    drop(st);
    app.start("solid.press_pull");
    assert!(matches!(app.dialog.as_ref().unwrap().kind, Kind::Extrude { .. }));
    let p = Vec3::new(25.0, 15.0, 10.0);
    let hit = crate::viewport::Hit::Face { body: "Body1".into(), index: wall, point: p };
    crate::viewport::dialog_pick(&mut app, &hit, Sel::Face { body: "Body1".into(), index: wall, point: p });
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::OffsetFaces { .. }));
    // The hole's wall: one face, closed along its seam.
    assert_eq!(d.inputs[0].items.len(), 1);

    let mut app = app_with(script);
    app.start("solid.press_pull");
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let hit = crate::viewport::Hit::Face {
        body: "Body1".into(),
        index: if let Sel::Face { index, .. } = &top { *index } else { 0 },
        point: Vec3::new(5.0, 5.0, 20.0),
    };
    crate::viewport::dialog_pick(&mut app, &hit, top);
    assert!(matches!(app.dialog.as_ref().unwrap().kind, Kind::Extrude { .. }));
}

/// A flat face and a fillet's round face both selected before Press Pull starts, in either order, open
/// one offset of both; the round face alone reopens its fillet.
#[test]
fn a_round_face_selected_beside_a_flat_one_is_offset_with_it() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.fillet", "params": {"edges": [[20, 0, 20]], "radius": 3}}
    ]));
    let st = app.session.model.state();
    let index = st.body("Body1").unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_none()).unwrap().index;
    drop(st);
    let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
    let round = Sel::Face { body: "Body1".into(), index, point: Vec3::new(20.0, 3.0 - half, 17.0 + half) };
    let top = face(&app, Vec3::new(20.0, 16.5, 20.0));
    for picks in [vec![top.clone(), round.clone()], vec![round.clone(), top]] {
        let d = start(&mut app, picks, "solid.press_pull");
        assert!(matches!(d.kind, Kind::OffsetFaces { .. }), "{:?}", d.kind);
        assert!(d.editing.is_none(), "the fillet is not reopened");
        assert_eq!(d.inputs[0].items.len(), 2);
        let cmds = apply_commands(&app, &d).unwrap();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].0, "solid.offset_face");
        assert_eq!(cmds[0].1["faces"].as_array().unwrap().len(), 2);
        crate::dialogs::cancel(&mut app);
    }
    let d = start(&mut app, vec![round], "solid.press_pull");
    assert!(d.editing.is_some() && matches!(d.kind, Kind::Fillet { .. }), "{:?}", d.kind);
}

/// #20226: Press Pull on the flat along a round pin moves the flat, the round carried on beside it,
/// rather than standing straight walls on its outline.
#[test]
fn press_pull_on_a_flat_along_a_pin_carries_the_round_on() {
    let pin = |flat: f64| {
        app_with(json!([
            {"command": "solid.cylinder", "params": {"radius": 5, "height": 30, "base": [0, 0, 0], "axis": "X"}},
            {"command": "solid.box", "params": {"corner": [-5, -10, -20], "length": 40, "width": 20, "height": 20.0 - flat, "operation": "cut"}}
        ]))
    };
    let volume = |app: &mut SolveApp| app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let mut app = pin(2.1);
    let flat = face(&app, Vec3::new(15.0, 0.0, -2.1));
    let d = start(&mut app, vec![flat], "solid.press_pull");
    assert!(d.press_pull);
    let mut cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "solid.offset_face");
    cmds[0].1["distance"] = json!(1.5);
    app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let (got, want) = (volume(&mut app), volume(&mut pin(3.6)));
    assert!((got - want).abs() < 1e-6, "{got} vs {want}");
}

/// Press Pull on faces with other faces beside them (#20226), outwards and inwards: a face between
/// rounded edges keeps the rounds whole, and several faces picked at once all move, their shared
/// edge with them.
#[test]
fn press_pull_moves_rounded_and_several_faces_both_ways() {
    let block = |length: f64, height: f64, round: bool| {
        let mut app = app_with(json!([{"command": "solid.box", "params": {"length": length, "width": 30, "height": height}}]));
        if round {
            app.run("solid.fillet", json!({"edges": [[length / 2.0, 0, height], [length / 2.0, 30, height]], "radius": 3})).unwrap();
        }
        app
    };
    let volume = |app: &mut SolveApp| app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    for by in [2.0, -2.0] {
        for round in [true, false] {
            let mut app = block(40.0, 20.0, round);
            let mut picks = vec![face(&app, Vec3::new(20.0, 15.0, 20.0))];
            if !round {
                picks.push(face(&app, Vec3::new(40.0, 15.0, 10.0)));
            }
            let mut d = start(&mut app, picks, "solid.press_pull");
            *d.primary().unwrap().2 = format!("{by} mm");
            let (command, params) = apply_commands(&app, &d).unwrap()[0].clone();
            assert_eq!(command, "solid.offset_face");
            app.run(&command, params).unwrap();
            // The same solid drawn at its new size, rounds and all.
            let mut want = block(if round { 40.0 } else { 40.0 + by }, 20.0 + by, round);
            let (got, want) = (volume(&mut app), volume(&mut want));
            assert!((got - want).abs() < 1e-6, "by {by}, round {round}: {got} vs {want}");
        }
    }
}

/// Press Pull on a side of a flanged sheet moves it in the plane of the sheet, and the flat pattern
/// follows (#33860). A 100 x 60 x 2 plate with a flange 15 high along y = 0 (R 2, K 0.44): the plate
/// is 56 past the bend, the flange 11, the bend pi / 2 * 2.88 in the flat and a quarter ring of 3 pi
/// in section.
#[test]
fn press_pull_on_a_side_of_a_flanged_sheet_keeps_its_flat_pattern() {
    let flat = 56.0 + std::f64::consts::FRAC_PI_2 * 2.88 + 11.0;
    let section = 2.0 * (56.0 + 11.0) + 3.0 * std::f64::consts::PI;
    for by in [-1.0, 2.0] {
        // The plate's far side, the flange's top edge, and the end they share with the bend.
        for (at, wide, long) in [([50.0, 60.0, 1.0], by, 0.0), ([50.0, 1.0, 15.0], by, 0.0), ([100.0, 30.0, 1.0], 0.0, by)] {
            let mut app = app_with(json!([
                {"command": "sheet.manage_rules", "params": {"name": "Q", "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5, "active": true}},
                {"command": "sketch.create", "params": {"plane": "XY", "name": "Base"}},
                {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [100, 60]}},
                {"command": "sketch.finish", "params": {}},
                {"command": "sheet.flange", "params": {"sketch": "Base", "body_name": "Plate"}},
                {"command": "sheet.flange", "params": {"edges": [[50, 0, 2]], "height": 15}},
            ]));
            let at = Vec3::from(at);
            let index = app.session.model.state().body("Plate").unwrap().body.face_at_point(at).unwrap().unwrap();
            let mut d = start(&mut app, vec![Sel::Face { body: "Plate".into(), index, point: at }], "solid.press_pull");
            *d.primary().unwrap().2 = format!("{by} mm");
            let (command, params) = apply_commands(&app, &d).unwrap()[0].clone();
            assert_eq!(command, "solid.offset_face");
            app.run(&command, params).unwrap();
            let volume = app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
            let want = (100.0 + long) * (section + 2.0 * wide);
            assert!((volume - want).abs() < 1e-6 * want, "{at:?} by {by}: {volume} vs {want}");
            let size = app.run("sheet.flat_pattern", json!({})).unwrap()["flat_size_mm"].clone();
            let (a, b) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
            assert!((a.min(b) - flat - wide).abs() < 1e-5 && (a.max(b) - 100.0 - long).abs() < 1e-5, "{at:?} by {by}: {a} x {b}");
        }
    }
}

/// Which picks Press Pull moves (#20226): flat faces of one solid. Faces of two bodies (Offset Face
/// takes one body's), an open body's and a profile are extruded as before.
#[test]
fn press_pull_moves_only_flat_faces_of_one_solid() {
    let moves = |app: &mut SolveApp, picks: Vec<Sel>| {
        let d = start(app, picks, "solid.press_pull");
        assert!(d.press_pull && (matches!(d.kind, Kind::OffsetFaces { .. }) || matches!(d.kind, Kind::Extrude { .. })));
        let offset = matches!(d.kind, Kind::OffsetFaces { .. });
        assert_eq!(apply_commands(app, &d).unwrap()[0].0, if offset { "solid.offset_face" } else { "solid.extrude" });
        crate::dialogs::cancel(app);
        offset
    };
    let on = |app: &SolveApp, body: &str, c: Vec3| {
        let st = app.session.model.state();
        let index = st.body(body).unwrap().body.faces(0.01).unwrap().into_iter().find(|f| f.centroid.dist(c) < 1e-6).unwrap().index;
        Sel::Face { body: body.into(), index, point: c }
    };
    let (top, side) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0));
    let cube = json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}});
    let mut app = app_with(json!([
        cube,
        {"command": "solid.box", "params": {"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}},
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 30], "radius": 5}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let (a, b) = (on(&app, "Body1", top), on(&app, "Body2", Vec3::new(35.0, 5.0, 10.0)));
    assert!(moves(&mut app, vec![a.clone()]));
    let two = vec![a.clone(), on(&app, "Body1", side)];
    assert!(moves(&mut app, two));
    assert!(!moves(&mut app, vec![a, b]), "two bodies");
    let sketch = app.session.doc.features.last().unwrap().id;
    assert!(!moves(&mut app, vec![Sel::Profile { sketch, index: 0 }]), "a profile");

    let mut app = app_with(json!([cube, {"command": "face.delete", "params": {"faces": [[5, 5, 0]], "heal": false}}]));
    let open = on(&app, "Body1", top);
    assert!(!moves(&mut app, vec![open]), "an open body");
}

/// A flat face clicked in a Press Pull window opened with nothing picked (#20226): the window turns
/// to moving the face, by Offset Face's start distance or the one typed before the click. The feature
/// made undoes as one step and opens from the History as Offset Face.
#[test]
fn press_pull_moves_a_flat_face_clicked_in_its_window() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "home"}})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
    h.settle();
    h.step(&json!({"start": "solid.press_pull"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"world": [10, 10, 10]}})).unwrap();
    h.frames(3);
    assert_eq!(press_pull_form(&h), (true, "2 mm".into(), 1), "untouched, it starts as Offset Face does");
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"start": "solid.press_pull"})).unwrap();
    h.frames(2);
    type_distance(&mut h, "4 mm");
    h.step(&json!({"click": {"world": [10, 10, 10]}})).unwrap();
    h.frames(3);
    assert_eq!(press_pull_form(&h), (true, "4 mm".into(), 1), "the typed distance stays");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let volume = |h: &mut crate::scenario::Harness| h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume(&mut h) - 5600.0).abs() < 1e-6);

    let made = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": made}})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.press_pull && matches!(&d.kind, Kind::OffsetFaces { distance } if distance == "4 mm")));
    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
    h.settle();
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((volume(&mut h) - 4000.0).abs() < 1e-6, "one step undoes it");
    assert_eq!(h.app.session.doc.features.len(), 1);
}

/// A face picked on a body that was hidden since can't be seen, so Press Pull leaves it out: the
/// visible body's face alone moves, and the hidden body stays as it is.
#[test]
fn press_pull_moves_the_visible_face_beside_one_on_a_hidden_body() {
    for visible_first in [true, false] {
        let (mut h, first, second) = press_pull_on_a_top();
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(2);
        let Sel::Face { body: hidden, .. } = second.clone() else { panic!("{second:?}") };
        let Sel::Face { body: seen, .. } = first.clone() else { panic!("{first:?}") };
        h.app.run("browser.visibility", json!({"items": [hidden], "visible": false})).unwrap();
        h.app.session.selection = if visible_first { vec![first, second] } else { vec![second, first] };
        h.step(&json!({"start": "solid.press_pull"})).unwrap();
        h.frames(3);
        assert_eq!(press_pull_form(&h), (true, "2 mm".into(), 1), "visible first: {visible_first}");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let volume = |name: &str| solidcraft_engine::doc::kernel::measure(&h.app.session.model.state().body(name).unwrap().body).unwrap().volume;
        assert!((volume(&seen) - 4800.0).abs() < 1e-6 && (volume(&hidden) - 4000.0).abs() < 1e-6, "{} {}", volume(&seen), volume(&hidden));
    }
}

/// Whether the Press Pull window moves its faces, its distance and how many picks it has.
fn press_pull_form(h: &crate::scenario::Harness) -> (bool, String, usize) {
    let d = h.app.dialog.as_ref().expect("the window is open");
    assert!(d.press_pull);
    let (moves, distance) = match &d.kind {
        Kind::OffsetFaces { distance } => (true, distance.clone()),
        Kind::Extrude { distance, .. } => (false, distance.clone()),
        other => panic!("{other:?}"),
    };
    (moves, distance, d.inputs[0].items.len())
}

/// Two 20 × 20 × 10 boxes with the first one's top selected and Press Pull started on it. The tops
/// of both: with the second's picked too the window extrudes, without it the window moves (#20226).
fn press_pull_on_a_top() -> (crate::scenario::Harness, Sel, Sel) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 0, 0], "operation": "new"})).unwrap();
    let top = face(&h.app, Vec3::new(10.0, 10.0, 10.0));
    let other = crate::dialogs::face_sel(&h.app.session, Vec3::new(50.0, 10.0, 10.0)).unwrap();
    h.app.session.selection = vec![top.clone()];
    h.step(&json!({"start": "solid.press_pull"})).unwrap();
    h.frames(3);
    (h, top, other)
}

/// Picks `sel` in the open window, or takes it out when it is picked, and checks that the window
/// then moves its faces or not.
fn toggle_pick(h: &mut crate::scenario::Harness, sel: &Sel, moves: bool) {
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, sel.clone());
    h.frames(3);
    assert_eq!(press_pull_form(h).0, moves);
}

/// Types `text` over the window's distance.
fn type_distance(h: &mut crate::scenario::Harness, text: &str) {
    h.step(&json!({"click": {"handle": "dialog:Distance"}})).unwrap();
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": text})).unwrap();
    h.frames(2);
}

/// Cancel after the picks switched the window puts back the selection Press Pull started from, not
/// the picks made in the window (#20226).
#[test]
fn cancel_after_the_picks_switch_press_pull_restores_the_first_selection() {
    for instead in [false, true] {
        let (mut h, top, other) = press_pull_on_a_top();
        toggle_pick(&mut h, &other, false);
        if instead {
            toggle_pick(&mut h, &top, true);
        }
        let picked = if instead { vec![other] } else { vec![top.clone(), other] };
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.selection, vec![top], "instead {instead}");
    }
}

/// A Press Pull window dragged aside stays there when its picks switch it (#20226).
#[test]
fn a_dragged_window_stays_put_when_the_picks_switch_press_pull() {
    let (mut h, _, other) = press_pull_on_a_top();
    let title = crate::scenario::handle_at("dialog:title").unwrap();
    h.call("ui.drag", json!({"x0": title.x, "y0": title.y, "x1": title.x - 300.0, "y1": title.y, "steps": 8}));
    h.frames(4);
    let left = |h: &crate::scenario::Harness| h.app.viewport.dialog_rect.unwrap().min.x;
    let dragged = left(&h);
    for moves in [false, true] {
        toggle_pick(&mut h, &other, moves);
        assert!((left(&h) - dragged).abs() < 50.0, "moves {moves}: dragged to {dragged}, now at {}", left(&h));
    }
}

/// A distance typed for a move that reads as Extrude's start distance is still a typed one: it
/// stays when another body's face turns the window to Extrude, and back (#20226).
#[test]
fn a_typed_distance_like_extrude_s_start_survives_the_switch() {
    let (mut h, _, other) = press_pull_on_a_top();
    let start = crate::dialogs::extrude_start_distance(&h.app);
    type_distance(&mut h, &start);
    toggle_pick(&mut h, &other, false);
    toggle_pick(&mut h, &other, true);
    assert_eq!(press_pull_form(&h), (true, start, 1));
}

/// A reversed extrude's distance typed as a formula (`=3 mm`) moves the face 3 mm the other way
/// (#20226).
#[test]
fn a_reversed_formula_distance_is_negated_for_move() {
    let (mut h, _, other) = press_pull_on_a_top();
    toggle_pick(&mut h, &other, false);
    h.step(&json!({"widget": "Reverse Direction"})).unwrap();
    h.frames(2);
    type_distance(&mut h, "=3 mm");
    toggle_pick(&mut h, &other, true);
    let distance = press_pull_form(&h).1;
    assert_eq!(h.app.session.doc.eval(&distance, ValueKind::Length).ok(), Some(-3.0), "{distance}");
}

/// Whether an accessibility node labeled `text` is drawn inside the published rect
/// `rect_handle` ("dialog:header" is the dialog's heading band), so a same-named widget
/// elsewhere on screen cannot satisfy the check.
fn label_in(h: &crate::scenario::Harness, rect_handle: &str, text: &str) -> bool {
    let Some(rect) = crate::scenario::rect_of(rect_handle) else { return false };
    let Some(tree) = h.output.accesskit_update.as_ref() else { return false };
    tree.nodes.iter().any(|(_, n)| {
        (n.label() == Some(text) || n.value() == Some(text))
            && n.bounds().is_some_and(|b| rect.contains(egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)))
    })
}

/// The dialog the Q shortcut opens says Press Pull, not Extrude (#11705), with a planar face
/// picked first or nothing at all; a plain Extrude still says Extrude.
#[test]
fn press_pull_dialog_is_titled_press_pull() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let d = start(&mut app, vec![top], "solid.press_pull");
    assert!(matches!(d.kind, Kind::OffsetFaces { .. }));
    assert!(d.press_pull);
    assert_eq!(crate::dialogs::report_title(&d), "PRESS PULL");

    let mut app = boxed();
    app.start("solid.press_pull");
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::Extrude { .. }));
    assert!(d.press_pull);
    assert_eq!(crate::dialogs::report_title(&d), "PRESS PULL");

    let mut app = boxed();
    app.start("solid.extrude");
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::Extrude { .. }));
    assert!(!d.press_pull);
    assert_eq!(crate::dialogs::report_title(&d), "EXTRUDE");

    // The heading drawn in the panel says it too, found by role and place in its band.
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.step(&json!({"start": "solid.press_pull"})).unwrap();
    h.frames(2);
    assert!(label_in(&h, "dialog:header", "Press Pull"), "the drawn header is Press Pull");
    assert!(!label_in(&h, "dialog:header", "Extrude"), "the drawn header is not Extrude");

    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.step(&json!({"start": "solid.extrude"})).unwrap();
    h.frames(2);
    assert!(label_in(&h, "dialog:header", "Extrude"), "a plain Extrude header is Extrude");
}

/// The Q shortcut starts Press Pull, so Press Pull is the command the app shows as running: the
/// ribbon does not show Extrude pressed, and Repeat repeats a Press Pull (#14359).
#[test]
fn press_pull_leaves_press_pull_as_the_running_command() {
    solidcraft_engine_app::install();
    let mut app = boxed();
    crate::keymap::press(&mut app, "Q", false);
    assert!(app.dialog.as_ref().is_some_and(|d| d.press_pull), "Q opens the Press Pull panel");
    assert_eq!(app.last_command.as_ref().map(|c| c.0.as_str()), Some("solid.press_pull"), "Q leaves Press Pull as the running command");
    assert!(crate::toolbar::shows_pressed(&app, "solid.press_pull"), "the Press Pull button is pressed");
    assert!(!crate::toolbar::shows_pressed(&app, "solid.extrude"), "the Extrude button is not pressed");

    // A plain Extrude still leaves the Extrude running.
    let mut app = boxed();
    crate::keymap::press(&mut app, "E", false);
    assert_eq!(app.last_command.as_ref().map(|c| c.0.as_str()), Some("solid.extrude"), "E leaves Extrude running");
}

/// Press Pull on a fillet's round face reopens the fillet to change its radius, as the
/// command does, rather than an Offset Face that refuses it (#1932): picked first, or picked
/// with Press Pull already open.
#[test]
fn fillet_face_then_press_pull_edits_its_fillet() {
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.fillet", "params": {"edges": [[20, 0, 20], [40, 15, 20], [20, 30, 20], [0, 15, 20]], "radius": 3}}
    ]);
    // On the front round: its axis runs along X at y 3, z 17.
    let p = Vec3::new(20.0, 3.0 - 3.0 * std::f64::consts::FRAC_1_SQRT_2, 17.0 + 3.0 * std::f64::consts::FRAC_1_SQRT_2);
    let round = |app: &SolveApp| {
        let names = solidcraft_engine::doc::naming::face_names_at(&app.session.model.state(), &[p]);
        assert!(names[0].contains("blend"), "{names:?}");
        let st = app.session.model.state();
        let b = st.body("Body1").unwrap();
        let index = solidcraft_engine::doc::naming::face_names(b).iter().position(|n| *n == names[0]).unwrap();
        Sel::Face { body: "Body1".into(), index, point: p }
    };
    let mut app = app_with(script.clone());
    let fillet = app.session.doc.features.last().unwrap().id;
    let sel = round(&app);
    let d = start(&mut app, vec![sel], "solid.press_pull");
    assert!(matches!(&d.kind, Kind::Fillet { radius, chamfer: false, .. } if radius.starts_with('3')), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(fillet));

    let mut app = app_with(script);
    app.start("solid.press_pull");
    let sel = round(&app);
    let index = if let Sel::Face { index, .. } = &sel { *index } else { 0 };
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Face { body: "Body1".into(), index, point: p }, sel);
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::Fillet { .. }), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(fillet));
}

/// Press Pull on a chamfer's flat face reopens the chamfer to change its distance, as on a
/// fillet's face, rather than extruding it (#4986): picked first, or picked with Press Pull
/// already open.
#[test]
fn chamfer_face_then_press_pull_edits_its_chamfer() {
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.chamfer", "params": {"edges": [[40, 0, 10]], "distance": 3}}
    ]);
    // The middle of the chamfer's face, from (37, 0) to (40, 3).
    let p = Vec3::new(38.5, 1.5, 10.0);
    let bevel = |app: &SolveApp| {
        let names = solidcraft_engine::doc::naming::face_names_at(&app.session.model.state(), &[p]);
        assert!(names[0].contains("blend"), "{names:?}");
        let st = app.session.model.state();
        let b = st.body("Body1").unwrap();
        let index = solidcraft_engine::doc::naming::face_names(b).iter().position(|n| *n == names[0]).unwrap();
        Sel::Face { body: "Body1".into(), index, point: p }
    };
    let mut app = app_with(script.clone());
    let chamfer = app.session.doc.features.last().unwrap().id;
    let sel = bevel(&app);
    let d = start(&mut app, vec![sel], "solid.press_pull");
    assert!(matches!(&d.kind, Kind::Fillet { radius, chamfer: true, .. } if radius.starts_with('3')), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(chamfer));

    let mut app = app_with(script);
    app.start("solid.press_pull");
    let sel = bevel(&app);
    let index = if let Sel::Face { index, .. } = &sel { *index } else { 0 };
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Face { body: "Body1".into(), index, point: p }, sel);
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::Fillet { chamfer: true, .. }), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(chamfer));
}

/// Press Pull on a vertex chamfer's face reopens the vertex chamfer to change its distance rather
/// than extruding it: picked first, or picked with Press Pull already open.
#[test]
fn vertex_chamfer_face_then_press_pull_edits_its_vertex_chamfer() {
    let script = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.vertex_chamfer", "params": {"vertices": [[40, 0, 20]], "distance": 6}}
    ]);
    // The middle of the triangle.
    let p = Vec3::new(38.0, 2.0, 18.0);
    let bevel = |app: &SolveApp| {
        let names = solidcraft_engine::doc::naming::face_names_at(&app.session.model.state(), &[p]);
        assert!(names[0].contains("blend"), "{names:?}");
        let st = app.session.model.state();
        let b = st.body("Body1").unwrap();
        let index = solidcraft_engine::doc::naming::face_names(b).iter().position(|n| *n == names[0]).unwrap();
        Sel::Face { body: "Body1".into(), index, point: p }
    };
    let mut app = app_with(script.clone());
    let chamfer = app.session.doc.features.last().unwrap().id;
    let sel = bevel(&app);
    let d = start(&mut app, vec![sel], "solid.press_pull");
    assert!(matches!(&d.kind, Kind::VertexChamfer { distance, .. } if distance.starts_with('6')), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(chamfer));

    let mut app = app_with(script);
    app.start("solid.press_pull");
    let sel = bevel(&app);
    let index = if let Sel::Face { index, .. } = &sel { *index } else { 0 };
    crate::viewport::dialog_pick(&mut app, &crate::viewport::Hit::Face { body: "Body1".into(), index, point: p }, sel);
    let d = app.dialog.clone().unwrap();
    assert!(matches!(d.kind, Kind::VertexChamfer { .. }), "{:?}", d.kind);
    assert_eq!(d.editing.map(|e| e.0), Some(chamfer));
}

/// Press Pull reopens a fillet or chamfer of several edges with its arrow on the edge of the face
/// clicked, not on the feature's first edge (the Sample Plate's far corner): picked first, or
/// picked with Press Pull open. Opened from the history, the arrow stays on the first edge.
#[test]
fn press_pull_on_a_blend_face_puts_the_arrow_on_the_clicked_edge() {
    let r = 6.0 * std::f64::consts::FRAC_1_SQRT_2;
    let chamfered = json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.chamfer", "params": {"edges": [[20, 0, 20], [40, 15, 20], [20, 30, 20], [0, 15, 20]], "distance": 2}}
    ]);
    // The script, the body, a point on the clicked blend face, its edge, the feature's first edge.
    let cases = [
        (solidcraft_engine::sample::script(), "Plate", Vec3::new(74.0 + r, 44.0 + r, 4.0), Vec3::new(80.0, 50.0, 4.0), Vec3::new(0.0, 0.0, 4.0)),
        (chamfered, "Body1", Vec3::new(20.0, 29.0, 19.0), Vec3::new(20.0, 30.0, 20.0), Vec3::new(20.0, 0.0, 20.0)),
    ];
    for (script, body, p, clicked, first) in cases {
        let setup = |h: &mut crate::scenario::Harness| -> Sel {
            h.app.session.run_script(&script).unwrap();
            h.frames(2);
            h.step(&json!({"call": "ui.view", "params": {"view": "fit"}})).unwrap();
            let names = solidcraft_engine::doc::naming::face_names_at(&h.app.session.model.state(), &[p]);
            assert!(names[0].contains("blend"), "{names:?}");
            let st = h.app.session.model.state();
            let index = solidcraft_engine::doc::naming::face_names(st.body(body).unwrap()).iter().position(|n| *n == names[0]).unwrap();
            Sel::Face { body: body.into(), index, point: p }
        };
        // The arrow is nearer `want` than `other` on screen.
        let arrow_near = |h: &mut crate::scenario::Harness, want: Vec3, other: Vec3, how: &str| {
            h.frames(5);
            assert!(
                matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Fillet { .. })),
                "{body} {how}: {:?}",
                h.app.dialog.as_ref().map(|d| &d.kind)
            );
            let tip = crate::scenario::handle_at("arrow").unwrap_or_else(|| panic!("{body} {how}: no arrow"));
            let mut dist = |w: Vec3| {
                let [x, y] = h.at(&json!({"world": [w.x, w.y, w.z]})).unwrap();
                tip.distance(egui::pos2(x as f32, y as f32))
            };
            let (a, b) = (dist(want), dist(other));
            assert!(a < b, "{body} {how}: the arrow is {a} px from the edge it should be on, {b} px from the other");
        };
        let mut h = crate::scenario::Harness::new();
        let face = setup(&mut h);
        h.app.session.selection = vec![face.clone()];
        h.step(&json!({"start": "solid.press_pull"})).unwrap();
        arrow_near(&mut h, clicked, first, "picked first");
        // No click to go by: the feature's first edge, as before.
        let id = h.app.dialog.as_ref().and_then(|d| d.editing).map(|e| e.0).unwrap();
        crate::dialogs::cancel(&mut h.app);
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": id}})).unwrap();
        arrow_near(&mut h, first, clicked, "from the history");
        // The face right-clicked in the view, then Edit Feature: the edge of that face, as Press
        // Pull puts it, since the first edge can be out of view (#32697).
        crate::dialogs::cancel(&mut h.app);
        h.frames(2);
        h.app.session.selection = vec![face];
        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport);
        let edit = items.iter().find(|i| i.id == "ui.editFeature").unwrap_or_else(|| panic!("{body}: no Edit Feature on the face's menu"));
        assert!(edit.enabled, "{body}: Edit Feature is off on the face's menu");
        crate::context_menu::run_item(&mut h.app, edit, egui::pos2(0.0, 0.0));
        arrow_near(&mut h, clicked, first, "right-clicked, Edit Feature");

        let mut h = crate::scenario::Harness::new();
        let face = setup(&mut h);
        h.step(&json!({"start": "solid.press_pull"})).unwrap();
        let index = if let Sel::Face { index, .. } = &face { *index } else { 0 };
        let hit = crate::viewport::Hit::Face { body: body.into(), index, point: p };
        crate::viewport::dialog_pick(&mut h.app, &hit, face);
        arrow_near(&mut h, clicked, first, "picked with Press Pull open");
    }
}

#[test]
fn faces_then_shell_and_face_then_hole() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let front = face(&app, Vec3::new(20.0, 0.0, 10.0));
    let d = start(&mut app, vec![top.clone(), front], "solid.shell");
    assert_eq!(d.inputs[0].items.len(), 2);
    let d = start(&mut app, vec![top], "solid.hole");
    assert_eq!(d.inputs[0].items.len(), 1);
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1.get("position").is_some());
}

#[test]
fn line_and_profile_then_revolve_routes_each() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XZ"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [10, 0], "p1": [20, 10]}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [0, 30]], "ids": ["axis"]}},
    ]));
    let sk = app.session.active_sketch.unwrap();
    let d = start(&mut app, vec![Sel::SketchCurve { id: "axis".into(), sketch: None }, Sel::Profile { sketch: sk, index: 0 }], "solid.revolve");
    assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch: sk, index: 0 }]);
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "axis".into(), sketch: None }]);
}

#[test]
fn face_then_move_takes_the_body_and_odd_items_are_ignored() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let d = start(&mut app, vec![top, Sel::Axis { name: "X".into(), feature: None }], "solid.move");
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Body1".into() }]);
    assert!(matches!(d.kind, Kind::Move { .. }));
}

#[test]
fn hole_at_sketch_points() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "sketch.create", "params": {"plane": {"face": [20, 15, 20]}}},
        {"command": "sketch.point", "params": {"point": [10, 10], "id": "h1"}},
        {"command": "sketch.point", "params": {"point": [30, 20], "id": "h2"}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let sk = app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).unwrap().id;
    app.start("solid.hole");
    let mut d = app.dialog.clone().unwrap();
    if let Kind::Hole { opts, .. } = &mut d.kind {
        opts.multiple = true;
    }
    d.inputs = vec![crate::selection::SelInput::new("Points", crate::selection::POINTS, true)];
    d.inputs[0].items = vec![Sel::SketchPoint { id: format!("{sk}:h1") }, Sel::SketchPoint { id: format!("{sk}:h2") }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].1["points"], json!(["h1", "h2"]));
    let r = app.session.execute(&cmds[0].0, &cmds[0].1);
    assert!(r.is_ok(), "{r:?}");
}

#[test]
fn a_hole_is_patterned_as_a_feature() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 10}},
        {"command": "solid.hole", "params": {"position": [10, 10, 10], "diameter": 5}}
    ]));
    let hole = app.session.doc.features.last().unwrap().id;
    // Picked in the timeline before the command: the objects become features.
    let mut d = start(&mut app, vec![Sel::Feature { id: hole }], "solid.pattern.rectangular");
    assert_eq!(d.inputs[0].accept, crate::selection::FEATURES);
    assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: hole }]);
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    if let Kind::PatternRect { count, spacing, .. } = &mut d.kind {
        *count = "4".into();
        *spacing = "12 mm".into();
    }
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["features"], json!(["Hole1"]));
    let before = app.session.model.state().bodies[0].mesh().measure().volume;
    for (id, p) in cmds {
        app.session.execute(&id, &p).unwrap();
    }
    let after = app.session.model.state().bodies[0].mesh().measure().volume;
    assert!(after < before - 500.0, "three more holes: {before} -> {after}");
    // On the canvas, a hole's wall stands for the hole; the top face for the box.
    let st = app.session.model.state();
    let m = st.bodies[0].mesh();
    let face_at = |p: Vec3| {
        let t = m.triangles.iter().position(|t| super::dialogs::point_tri_dist(p, m.tri(t).unwrap()) < 0.05).unwrap();
        let [a, b, c] = m.tri(&m.triangles[t]).unwrap();
        crate::viewport::Hit::Face { body: "Body1".into(), index: m.tri_face[t] as usize, point: (a + b + c) * (1.0 / 3.0) }
    };
    let mut d = start(&mut app, vec![], "solid.pattern.circular");
    d.inputs[0].accept = crate::selection::FEATURES;
    let box_id = app.session.doc.features[0].id;
    assert_eq!(d.candidate(&app.session, &face_at(Vec3::new(12.5, 10.0, 5.0))), Some(Sel::Feature { id: hole }));
    assert_eq!(d.candidate(&app.session, &face_at(Vec3::new(30.0, 30.0, 10.0))), Some(Sel::Feature { id: box_id }));
    app.dialog = None;
    // Edit Feature shows the hole as a feature again.
    let pat = app.session.doc.features.last().unwrap().id;
    let e = crate::dialogs::for_feature(&app, pat, None).unwrap();
    assert_eq!(e.inputs[0].accept, crate::selection::FEATURES);
    assert_eq!(e.inputs[0].items, vec![Sel::Feature { id: hole }]);
}

fn path_pattern_editor(params: serde_json::Value) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":4,"width":4,"height":4,"name":"Seed","body_name":"Pin"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Path"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,0],[60,0]],"ids":["first","second"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("parameters.add", json!({"name":"copies","expression":"3","unit":""})).unwrap();
    h.app.run("parameters.add", json!({"name":"pitch","expression":"10 mm"})).unwrap();
    let mut p = json!({"path_sketch":"Path","path":["first","second"],"count":"copies","name":"Copies"});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("solid.pattern.path", p).unwrap();
    h.frames(4);
    h
}

/// An evenly spaced pattern's window shows no step: the pattern works its step out from the path,
/// so there is nothing there to type. OK keeps it evenly spaced.
#[test]
fn path_pattern_window_shows_no_step_for_even_spacing() {
    let mut h = path_pattern_editor(json!({"bodies":["Pin"],"even_spacing":true}));
    let id = h.app.session.doc.find_feature("Copies").unwrap().id;
    h.app.edit_feature(id);
    h.frames(4);
    assert!(h.app.dialog.as_mut().unwrap().primary().is_none(), "no step field");
    assert!(h.step(&json!({"widget":"Straight"})).is_err(), "nothing to measure");
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let saved = h.app.session.doc.find_feature("Copies").unwrap();
    assert!(
        matches!(
            &saved.kind,
            solidcraft_engine::doc::FeatureKind::Pattern { pattern: solidcraft_engine::doc::PatternKind::Path { even_spacing: true, .. }, .. }
        ),
        "{:?}",
        saved.kind
    );
}

/// #32876: the window has a Distance Type choice. Extent sends the length as `distance`, the
/// way from the first copy to the last; Spacing sends it as `spacing` again. A pitch is not an
/// extent (owner, 2026-12-17: a mode switch never relabels a value), so Extent starts at the
/// dialog's own 20 mm, not the saved `pitch`, and Spacing gets `pitch` back.
#[test]
fn path_pattern_window_switches_between_spacing_and_extent() {
    let mut h = path_pattern_editor(json!({"bodies":["Pin"],"spacing":"pitch"}));
    let id = h.app.session.doc.find_feature("Copies").unwrap().id;
    h.app.edit_feature(id);
    h.frames(4);
    let sent = |h: &crate::scenario::Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"].clone();
    assert_eq!(sent(&h)["spacing"], "pitch");
    assert!(sent(&h).get("distance").is_none());
    h.step(&json!({"widget":"Extent"})).unwrap();
    h.frames(3);
    assert_eq!(sent(&h)["distance"], "20 mm", "{}", sent(&h));
    assert!(sent(&h).get("spacing").is_none(), "{}", sent(&h));
    h.step(&json!({"widget":"Spacing"})).unwrap();
    h.frames(3);
    assert_eq!(sent(&h)["spacing"], "pitch");
    assert!(sent(&h).get("distance").is_none());
    // Extent again finds its own 20 mm; then OK saves an extent pattern.
    h.step(&json!({"widget":"Extent"})).unwrap();
    h.frames(3);
    assert_eq!(sent(&h)["distance"], "20 mm", "{}", sent(&h));
    // Typed there: three copies over 10 mm, the last 10 mm from the first.
    if let Some(crate::dialogs::Kind::PathPattern { spacing, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *spacing = "pitch".into();
    }
    h.frames(2);
    assert_eq!(sent(&h)["distance"], "pitch", "{}", sent(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let saved = h.app.session.doc.find_feature("Copies").unwrap();
    assert!(
        matches!(
            &saved.kind,
            solidcraft_engine::doc::FeatureKind::Pattern { pattern: solidcraft_engine::doc::PatternKind::Path { extent: true, .. }, .. }
        ),
        "{:?}",
        saved.kind
    );
}

/// #42920: Even in the Distance Type choice spreads the copies over the path, without a length to
/// type. Spacing and Extent each get their own length back, and Straight, which Even has no use
/// for, is not in its way.
#[test]
fn path_pattern_window_spreads_the_copies_evenly() {
    let mut h = path_pattern_editor(json!({"bodies":["Pin"],"spacing":"pitch","spacing_measured":"straight"}));
    let id = h.app.session.doc.find_feature("Copies").unwrap().id;
    h.app.edit_feature(id);
    h.frames(4);
    let sent = |h: &crate::scenario::Harness| crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["params"].clone();
    let choose = |h: &mut crate::scenario::Harness, label: &str| {
        h.step(&json!({"widget": label})).unwrap();
        h.frames(3);
        let p = sent(h);
        (p["spacing"].clone(), p["distance"].clone(), p["even_spacing"].clone(), p["spacing_measured"].clone())
    };
    let none = serde_json::Value::Null;
    assert_eq!(choose(&mut h, "Even"), (none.clone(), none.clone(), json!(true), json!("along_path")));
    assert!(h.app.dialog.as_mut().unwrap().primary().is_none(), "no step field");
    assert_eq!(choose(&mut h, "Extent"), (none.clone(), json!("20 mm"), none.clone(), json!("straight")));
    assert_eq!(choose(&mut h, "Even"), (none.clone(), none.clone(), json!(true), json!("along_path")));
    assert_eq!(choose(&mut h, "Spacing"), (json!("pitch"), none.clone(), none.clone(), json!("straight")));
    choose(&mut h, "Even");
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    // Three 4 mm pins, spread from the middle of the first, 2 mm along the 60 mm path, to its end.
    let ends = |h: &crate::scenario::Harness| {
        let world = crate::open_meshing::session_world(&h.app.session);
        let mut ends: Vec<f64> = world.bodies.iter().map(|b| b.mesh().bounds().max.x).collect();
        ends.sort_by(f64::total_cmp);
        ends
    };
    let found = ends(&h);
    assert!(found.len() == 3 && found.iter().zip([4.0, 33.0, 62.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{found:?}");
    // Edited again, Spacing starts at the dialog's own length: an even pattern saves none.
    h.app.edit_feature(id);
    h.frames(4);
    assert_eq!(choose(&mut h, "Spacing"), (json!("20 mm"), none.clone(), none, json!("along_path")));
}

#[test]
fn path_pattern_editor_restores_sources_path_expressions_and_options() {
    for as_features in [false, true] {
        for (distance_key, flip, orient) in [("spacing", false, false), ("spacing", true, true), ("distance", true, false), ("distance", false, true)]
        {
            let mut p = json!({"flip":flip,"orientation":if orient { "path" } else { "identical" }});
            p[distance_key] = json!("pitch");
            p[if as_features { "features" } else { "bodies" }] = if as_features { json!(["Seed"]) } else { json!(["Pin"]) };
            let mut h = path_pattern_editor(p);
            let original = h.app.session.doc.find_feature("Copies").unwrap().clone();
            let seed = h.app.session.doc.find_feature("Seed").unwrap().id;
            let path = h.app.session.doc.find_feature("Path").unwrap().id;
            let bounds: Vec<_> = crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.mesh().bounds()).collect();
            h.step(&json!({"call":"ui.editFeature","params":{"feature":"Copies"}})).unwrap();
            h.frames(8);
            assert!(!h.app.ui.palette_open, "Edit Feature must open the existing pattern dialog");
            let d = h.app.dialog.as_mut().expect("path pattern editor");
            assert!(matches!(&d.kind, Kind::PathPattern { count, spacing, .. } if count == "copies" && spacing == "pitch"));
            assert_eq!(d.inputs[0].accept, if as_features { crate::selection::FEATURES } else { crate::selection::BODIES });
            assert_eq!(d.inputs[0].items, if as_features { vec![Sel::Feature { id: seed }] } else { vec![Sel::Body { name: "Pin".into() }] });
            assert_eq!(
                d.inputs[1].items,
                vec![Sel::SketchCurve { id: "first".into(), sketch: Some(path) }, Sel::SketchCurve { id: "second".into(), sketch: Some(path) },]
            );
            assert_eq!(d.primary().unwrap().0, if distance_key == "distance" { "Distance" } else { "Spacing" });
            h.step(&json!({"widget":"OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
            let edited = h.app.session.doc.find_feature("Copies").unwrap();
            assert_eq!(edited.id, original.id);
            assert_eq!(edited.kind, original.kind);
            assert_eq!(edited.param_names, original.param_names);
            assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.iter().map(|b| b.mesh().bounds()).collect::<Vec<_>>(), bounds);
        }
    }
}

#[test]
fn path_pattern_editor_applies_in_place_cancels_and_undoes() {
    for distance_key in ["spacing", "distance"] {
        let mut p = json!({"bodies":["Pin"]});
        p[distance_key] = json!("pitch");
        let mut h = path_pattern_editor(p);
        let original = h.app.session.doc.find_feature("Copies").unwrap().clone();
        let feature_count = h.app.session.doc.features.len();
        let undo = h.app.session.undo.len();
        for cancel in [true, false] {
            h.step(&json!({"call":"ui.editFeature","params":{"feature":"Copies"}})).unwrap();
            h.frames(8);
            let d = h.app.dialog.as_mut().expect("path pattern editor");
            let Kind::PathPattern { count, spacing, .. } = &mut d.kind else { panic!("path pattern") };
            *count = "5".into();
            *spacing = "12 mm".into();
            h.frames(4);
            h.step(&json!({"widget":if cancel { "Cancel" } else { "OK" }})).unwrap();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
            assert_eq!(h.app.session.doc.features.len(), feature_count);
            let edited = h.app.session.doc.find_feature("Copies").unwrap();
            assert_eq!(edited.id, original.id);
            assert_eq!(edited.param_names, original.param_names);
            if cancel {
                assert_eq!(edited.kind, original.kind);
                assert_eq!(h.app.session.undo.len(), undo);
                assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 3);
            } else {
                assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 5);
                let max_x = crate::open_meshing::session_world(&h.app.session)
                    .bodies
                    .iter()
                    .map(|b| b.mesh().bounds().max.x)
                    .fold(f64::NEG_INFINITY, f64::max);
                let expected = if distance_key == "distance" { 16.0 } else { 52.0 };
                assert!((max_x - expected).abs() < 1e-7, "five 4 mm bodies, {distance_key} 12 mm: {max_x}");
                h.app.run("edit.undo", json!({})).unwrap();
                assert_eq!(h.app.session.doc.find_feature("Copies").unwrap().kind, original.kind);
                assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 3);
            }
        }
    }
}

#[test]
fn a_hole_is_mirrored_as_a_feature() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 10}},
        {"command": "solid.hole", "params": {"position": [10, 10, 10], "diameter": 5}}
    ]));
    let hole = app.session.doc.features.last().unwrap().id;
    let mut d = start(&mut app, vec![Sel::Feature { id: hole }], "solid.mirror");
    assert_eq!(d.inputs[0].accept, crate::selection::FEATURES);
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["features"], json!(["Hole1"]));
}

/// #25338: selecting a feature and a construction plane together (in either order) before Mirror
/// puts the plane in Mirror Plane and only the feature in Features; patterns likewise send a
/// construction axis to Direction/Axis and never dump construction features into Features.
#[test]
fn mirror_and_patterns_split_preselected_construction_features_from_features() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 10}},
        {"command": "solid.hole", "params": {"position": [10, 10, 10], "diameter": 5}},
        {"command": "construct.plane.midplane", "params": {"a": {"face": [0, 20, 5]}, "b": {"face": [60, 20, 5]}, "name": "MidPlane"}},
        {"command": "construct.axis.two_points", "params": {"a": {"point": [30, 20, 0]}, "b": {"point": [30, 20, 10]}, "name": "CenterAxis"}}
    ]));
    let hole = app.session.doc.find_feature("Hole1").unwrap().id;
    let plane = app.session.doc.find_feature("MidPlane").unwrap().id;
    let axis = app.session.doc.find_feature("CenterAxis").unwrap().id;

    // Exact #25338 flow in both selection orders: feature + midplane -> Mirror succeeds.
    for sel in [vec![Sel::Feature { id: plane }, Sel::Feature { id: hole }], vec![Sel::Feature { id: hole }, Sel::Feature { id: plane }]] {
        let d = start(&mut app, sel.clone(), "solid.mirror");
        assert_eq!(d.inputs[0].accept, crate::selection::FEATURES);
        assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: hole }], "plane must not enter Features: {sel:?}");
        assert_eq!(d.inputs[1].items, vec![Sel::Plane { name: "MidPlane".into(), feature: Some(plane) }], "plane fills Mirror Plane: {sel:?}");
        let cmds = apply_commands(&app, &d).unwrap();
        assert_eq!(cmds[0].0, "solid.mirror");
        assert_eq!(cmds[0].1["plane"], json!(plane.to_string()));
        assert_eq!(cmds[0].1["features"], json!(["Hole1"]));
        app.session.execute(&cmds[0].0, &cmds[0].1).unwrap();
        app.session.execute("edit.undo", &json!({})).unwrap();
    }

    // Body + History-selected construction plane keeps Bodies mode and fills Mirror Plane.
    let d = start(&mut app, vec![Sel::Body { name: "Body1".into() }, Sel::Feature { id: plane }], "solid.mirror");
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Body1".into() }]);
    assert_eq!(d.inputs[1].items, vec![Sel::Plane { name: "MidPlane".into(), feature: Some(plane) }]);

    // Rectangular & circular patterns split a History-selected construction axis to Direction/Axis,
    // and never put an unused construction plane into Features.
    for cmd in ["solid.pattern.rectangular", "solid.pattern.circular"] {
        let d = start(&mut app, vec![Sel::Feature { id: hole }, Sel::Feature { id: axis }], cmd);
        assert_eq!(d.inputs[0].accept, crate::selection::FEATURES);
        assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: hole }], "{cmd}: axis must not enter Features");
        assert_eq!(d.inputs[1].items, vec![Sel::Axis { name: "CenterAxis".into(), feature: Some(axis) }], "{cmd}: axis fills Direction/Axis");
    }
    let rect_with_plane = start(&mut app, vec![Sel::Feature { id: hole }, Sel::Feature { id: plane }], "solid.pattern.rectangular");
    assert_eq!(rect_with_plane.inputs[0].items, vec![Sel::Feature { id: hole }]);
    assert!(rect_with_plane.inputs[1].items.is_empty());

    // Clicking a construction plane in History while Mirror is open never adds it to Features, and
    // fills Mirror Plane when that input is active.
    let mut mirror = start(&mut app, vec![Sel::Feature { id: hole }], "solid.mirror");
    mirror.active = 0;
    app.dialog = Some(mirror);
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, plane, egui::Modifiers::NONE));
    assert_eq!(app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Feature { id: hole }]);
    app.dialog.as_mut().unwrap().active = 1;
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, plane, egui::Modifiers::NONE));
    assert_eq!(app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::Plane { name: "MidPlane".into(), feature: Some(plane) }]);

    // Clicking a construction plane in History while Extrude's Profiles input is empty starts a
    // sketch on that plane, matching a viewport click instead of putting a plane into Profiles.
    let extrude = start(&mut app, vec![], "solid.extrude");
    app.dialog = Some(extrude);
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, plane, egui::Modifiers::NONE));
    assert!(app.session.active_sketch.is_some(), "empty Extrude + History plane click starts a sketch");
}

/// #28549: opening a pattern or Mirror at its default Bodies Object Type and picking features in
/// History or Browser Features switches Object Type to Features and takes them, instead of
/// silently ignoring the pick. Sketches are still refused, construction features are not put in
/// Features, and picking a feature while another input (Axis/Direction/Plane) is active leaves
/// Object Type alone.
#[test]
fn pattern_and_mirror_switch_from_bodies_to_features_on_feature_pick() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 60, "width": 40, "height": 10}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Sk1"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [5, 5], "p1": [15, 15]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "Sk1", "distance": 15, "operation": "join", "name": "Extrude1"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Sk2"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [25, 5], "p1": [35, 15]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.extrude", "params": {"sketch": "Sk2", "distance": 15, "operation": "join", "name": "Extrude2"}},
        {"command": "construct.axis.two_points", "params": {"a": {"point": [30, 20, 0]}, "b": {"point": [30, 20, 10]}, "name": "CenterAxis"}}
    ]));
    let sketch = app.session.doc.find_feature("Sk1").unwrap().id;
    let extrude1 = app.session.doc.find_feature("Extrude1").unwrap().id;
    let extrude2 = app.session.doc.find_feature("Extrude2").unwrap().id;
    let axis = app.session.doc.find_feature("CenterAxis").unwrap().id;

    for cmd in ["solid.pattern.circular", "solid.pattern.rectangular", "solid.pattern.path", "solid.mirror"] {
        let d = start(&mut app, vec![], cmd);
        assert_eq!(d.inputs[0].accept, crate::selection::BODIES, "{cmd} starts in Bodies");
        app.dialog = Some(d);

        // A sketch is still refused and keeps Bodies mode.
        assert!(crate::timeline::pick_feature_into_dialog(&mut app, sketch, egui::Modifiers::NONE));
        let d = app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::BODIES, "{cmd}: sketch must not switch to Features");
        assert!(d.inputs[0].items.is_empty());
        assert!(d.error.is_some());

        // A construction axis when Objects (active == 0) is active must not switch to Features.
        assert!(!crate::timeline::pick_feature_into_dialog(&mut app, axis, egui::Modifiers::NONE));
        assert_eq!(app.dialog.as_ref().unwrap().inputs[0].accept, crate::selection::BODIES, "{cmd}: construction axis must not switch to Features");

        // Picking two Extrude features switches to Features and collects both.
        assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude1, egui::Modifiers::NONE));
        assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude2, egui::Modifiers::NONE));
        let d = app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::FEATURES, "{cmd} switched to Features");
        assert_eq!(d.inputs[0].label, "Features", "{cmd} updated Objects label");
        assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: extrude1 }, Sel::Feature { id: extrude2 }], "{cmd} took both features");
        assert!(d.error.is_none(), "{cmd} cleared prior sketch hint");

        // Ctrl-click toggles a picked feature back off.
        assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude1, egui::Modifiers::CTRL));
        assert_eq!(app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Feature { id: extrude2 }]);
    }

    // Circular Pattern executes with the picked features and a picked construction axis.
    let mut d = start(&mut app, vec![], "solid.pattern.circular");
    app.dialog = Some(d);
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude1, egui::Modifiers::NONE));
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude2, egui::Modifiers::NONE));
    app.dialog.as_mut().unwrap().active = 1;
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, axis, egui::Modifiers::NONE));
    d = app.dialog.take().unwrap();
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].0, "solid.pattern.circular");
    assert_eq!(cmds[0].1["features"], json!(["Extrude1", "Extrude2"]));
    assert_eq!(cmds[0].1["axis"], json!(axis.to_string()));

    // Picking a feature while Axis (active == 1) is active must not switch Bodies to Features.
    let mut d = start(&mut app, vec![Sel::Body { name: "Body1".into() }], "solid.pattern.circular");
    d.active = 1;
    app.dialog = Some(d);
    assert!(!crate::timeline::pick_feature_into_dialog(&mut app, extrude1, egui::Modifiers::NONE));
    let d = app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Body1".into() }]);
    assert_eq!(d.active, 1);

    // When Bodies already holds a body and active == 0, picking a feature switches to Features
    // and keeps the body in other_objects[0] so switching back to Bodies restores it.
    app.dialog.as_mut().unwrap().active = 0;
    assert!(crate::timeline::pick_feature_into_dialog(&mut app, extrude1, egui::Modifiers::NONE));
    let d = app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].accept, crate::selection::FEATURES);
    assert_eq!(d.inputs[0].items, vec![Sel::Feature { id: extrude1 }]);
    assert_eq!(d.other_objects[0], vec![Sel::Body { name: "Body1".into() }]);
}

/// The canvas names the G2 size Radius, as the field and the G1 round do (owner, 2026-12-17), and
/// edits the same value when the feature is reopened.
#[test]
fn curvature_canvas_value_is_the_radius_when_created_and_reopened() {
    for style in ["curvature", "g2"] {
        let mut app = boxed();
        let e = edge(&app, Vec3::new(20.0, 0.0, 20.0));
        let mut d = start(&mut app, vec![e], "solid.fillet");
        d.extra.insert("type".into(), json!(style));
        let (label, kind, value) = d.primary().unwrap();
        assert_eq!((label, kind), ("Radius", ValueKind::Length));
        *value = "3 mm".into();
        let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(params["radius"], json!("3 mm"), "the canvas edits the actual command value");
        app.session.execute(&command, &params).unwrap();
        let feature = app.session.doc.features.last().unwrap().id;
        let mut reopened = crate::dialogs::for_feature(&app, feature, None).unwrap();
        let (label, kind, value) = reopened.primary().unwrap();
        assert_eq!((label, kind), ("Radius", ValueKind::Length));
        assert_eq!(value.as_str(), "3 mm");
    }
    for (command, label) in [("solid.fillet", "Radius"), ("solid.chamfer", "Distance")] {
        let mut app = boxed();
        let e = edge(&app, Vec3::new(20.0, 0.0, 20.0));
        let mut d = start(&mut app, vec![e], command);
        assert_eq!(d.primary().unwrap().0, label);
    }
}

/// The radius arrow points into the body: dragging toward the material grows the round. A
/// chamfer's arrow runs along the face its distance is measured on (see `blend_arrow_tests`).
#[test]
fn fillet_arrow_points_into_the_body() {
    let mut app = boxed();
    let e = edge(&app, Vec3::new(20.0, 0.0, 20.0));
    let d = start(&mut app, vec![e], "solid.fillet");
    let (_, dir) = crate::canvas::anchor(&app, &d).unwrap();
    let dir = dir.unwrap();
    assert!(dir.y > 0.5 && dir.z < -0.5, "{dir:?}");
}

#[test]
fn chamfer_types_send_their_values() {
    let mut app = boxed();
    let e = edge(&app, Vec3::new(20.0, 0.0, 20.0));
    let mut d = start(&mut app, vec![e], "solid.chamfer");
    let mut with = |t: usize| {
        if let Kind::Fillet { ctype, distance2, angle, flip, .. } = &mut d.kind {
            *ctype = t;
            *distance2 = "3 mm".into();
            *angle = "30 deg".into();
            *flip = true;
        }
        apply_commands(&app, &d).unwrap().remove(0).1
    };
    let p = with(0);
    assert!(p.get("distance2").is_none() && p.get("angle").is_none() && p.get("flip").is_none());
    let p = with(1);
    assert_eq!((p["distance2"].clone(), p["flip"].clone()), (json!("3 mm"), json!(true)));
    let p = with(2);
    assert_eq!(p["angle"], json!("30 deg"));
    assert!(p.get("distance2").is_none());
    // Applied and edited again, the chamfer keeps its type, angle and flip.
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&id, &p).unwrap();
    let ch = app.session.doc.features.last().unwrap().id;
    let e = crate::dialogs::for_feature(&app, ch, None).unwrap();
    assert!(matches!(&e.kind, Kind::Fillet { chamfer: true, ctype: 2, angle, flip: true, .. } if angle == "30 deg"), "{:?}", e.kind);
}

/// Radius Fit: the fillet reduces a radius too large for its edges, the preview shows the radius
/// it used, and editing the feature keeps the choice (#293).
#[test]
fn fillet_radius_fit_reduces_and_shows_the_applied_radius() {
    let mut app = app_with(serde_json::json!([
        {"command": "solid.box", "params": {"length": 14, "width": 6, "height": 10, "corner": [14, 0, 0]}}
    ]));
    let edges: Vec<Sel> = [Vec3::new(14.0, 0.0, 5.0), Vec3::new(28.0, 0.0, 5.0), Vec3::new(14.0, 6.0, 5.0), Vec3::new(28.0, 6.0, 5.0)]
        .into_iter()
        .map(|p| edge(&app, p))
        .collect();
    let mut d = start(&mut app, edges, "solid.fillet");
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "3.5 mm".into();
    }
    // Exact (the default) sends no fit and the preview refuses the radius.
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(p.get("fit").is_none(), "{p}");
    assert!(app.session.preview(&[(id.clone(), p)]).is_err());
    // Reduce to Fit: the preview builds it, at the radius that fits.
    d.extra.insert("fit".into(), json!("reduce"));
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["fit"], json!("reduce"));
    let job =
        crate::preview::compute(&app.session, &[(id.clone(), p.clone())], crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark()))
            .unwrap();
    assert_eq!(job.applied, Some((3.0, 3.0)));
    // Applied and edited again, the fillet keeps its fit.
    app.session.execute(&id, &p).unwrap();
    let fillet = app.session.doc.features.last().unwrap().id;
    let e = crate::dialogs::for_feature(&app, fillet, None).unwrap();
    assert_eq!(e.extra.get("fit"), Some(&json!("reduce")));
    // Its edit preview shows the radius it uses too.
    let cmds = apply_commands(&app, &e).unwrap();
    let job = crate::preview::compute(&app.session, &cmds, crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::dark())).unwrap();
    assert_eq!(job.applied, Some((3.0, 3.0)));
}

/// Apply a dialog's commands to the session; the new feature's id.
fn apply(app: &mut SolveApp, d: &Dialog) -> u64 {
    for (id, p) in apply_commands(app, d).unwrap() {
        app.session.execute(&id, &p).unwrap();
    }
    app.session.doc.features.last().unwrap().id
}

#[test]
fn shell_direction_and_tangent_chain_round_trip() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let mut d = start(&mut app, vec![top], "solid.shell");
    // Tangent Chain is on; Direction Outside.
    assert_eq!(d.extra.get("tangent_chain"), Some(&json!(true)));
    d.extra.insert("direction".into(), json!("outside"));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!((p["direction"].clone(), p["tangent_chain"].clone()), (json!("outside"), json!(true)));
    let id = apply(&mut app, &d);
    let e = crate::dialogs::for_feature(&app, id, None).unwrap();
    assert_eq!(e.extra.get("direction"), Some(&json!("outside")));
    assert_eq!(e.extra.get("tangent_chain"), Some(&json!(true)));
}

#[test]
fn shell_tangent_chain_highlights_and_counts_faces_without_saving_extra_picks() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[20,0,20]],"radius":4})).unwrap();
    let top = face(&h.app, Vec3::new(20.0, 17.0, 20.0));
    start(&mut h.app, vec![top.clone()], "solid.shell");
    h.frames(3);
    let shown = |app: &SolveApp| -> std::collections::BTreeSet<usize> {
        app.highlighted()
            .into_iter()
            .filter_map(|sel| match sel {
                Sel::Face { index, .. } => Some(index),
                _ => None,
            })
            .collect()
    };
    assert_eq!(shown(&h.app).len(), 3, "the top, round and front are one tangent chain");
    assert!(h.widget("3 selected").is_some());
    assert!(h.widget("Faces picked: 1. Tangent Chain adds 2.").is_some());
    let hint = || crate::scenario::handle_at("dialog:hint:shell_chain_faces");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![top.clone()]);
    assert_eq!(apply_commands(&h.app, d).unwrap()[0].1["faces"].as_array().unwrap().len(), 1);

    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h.app).len(), 1);
    assert!(h.widget("1 selected").is_some());
    assert!(hint().is_none());
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![top]);

    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(3);
    assert_eq!(shown(&h.app).len(), 3);
    assert!(hint().is_some());
    h.step(&json!({"click":{"handle":"dialog:clear:Faces/Body"}})).unwrap();
    h.frames(3);
    assert!(hint().is_none());
    assert!(h.app.dialog.as_ref().unwrap().highlighted(&h.app.session).is_empty(), "clear must also clear the expanded highlight");
}

#[test]
fn variable_fillet_round_trip() {
    let mut app = boxed();
    let e0 = edge(&app, Vec3::new(40.0, 15.0, 20.0));
    let mut d = start(&mut app, vec![e0], "solid.fillet");
    d.inputs[0].items.truncate(1);
    d.extra.insert("type".into(), json!("variable"));
    d.extra.insert("radius2".into(), json!("4 mm"));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!((p["type"].clone(), p["radius2"].clone()), (json!("variable"), json!("4 mm")));
    assert!(p["start"].is_array(), "{p}");
    let id = apply(&mut app, &d);
    let e = crate::dialogs::for_feature(&app, id, None).unwrap();
    assert_eq!(e.extra.get("type"), Some(&json!("variable")));
    assert_eq!(e.extra.get("radius2"), Some(&json!("4 mm")));
}

#[test]
fn variable_fillet_mid_radii_round_trip() {
    let mut app = boxed();
    let e0 = edge(&app, Vec3::new(40.0, 15.0, 20.0));
    let mut d = start(&mut app, vec![e0], "solid.fillet");
    d.inputs[0].items.truncate(1);
    d.extra.insert("type".into(), json!("variable"));
    d.extra.insert("radius2".into(), json!("2 mm"));
    d.extra.insert("mid".into(), json!([[0.5, "4 mm"]]));
    d.extra.insert("smooth".into(), json!(true));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!((p["mid"].clone(), p["smooth"].clone()), (json!([[0.5, "4 mm"]]), json!(true)), "{p}");
    let id = apply(&mut app, &d);
    let e = crate::dialogs::for_feature(&app, id, None).unwrap();
    assert_eq!(e.extra.get("mid"), Some(&json!([[0.5, "4 mm"]])));
    assert_eq!(e.extra.get("smooth"), Some(&json!(true)));
    // All middle radii removed: a plain two-radius fillet again.
    let mut d = e;
    d.extra.insert("mid".into(), json!([]));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    // (an edit: the feature's new parameters)
    assert_eq!(p["params"]["mid"], json!([]), "{p}");
}

/// #34073: with only a face picked, a variable or spline fillet starts at one end of an edge the
/// face rounds, Swap Ends moves it to the other end, and the fillet builds.
#[test]
fn variable_and_spline_fillets_on_a_picked_face_take_a_start_end() {
    let mut app = boxed();
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let mut d = start(&mut app, vec![top], "solid.fillet");
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "1 mm".into();
    }
    let start_of = |p: &serde_json::Value| -> Vec3 {
        let c = |i: usize| p["start"][i].as_f64().unwrap_or_else(|| panic!("no `start` sent: {p}"));
        Vec3::new(c(0), c(1), c(2))
    };
    for style in ["variable", "spline"] {
        d.extra.insert("type".into(), json!(style));
        if style == "variable" {
            d.extra.insert("radius2".into(), json!("3 mm"));
        } else {
            d.extra.insert("knots".into(), json!([0.0, 0.0, 1.0, 1.0]));
            d.extra.insert("radii".into(), json!(["2 mm"]));
        }
        d.extra.insert("swap_ends".into(), json!(false));
        let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert!(p["faces"].is_array(), "{style}: {p}");
        let a = start_of(&p);
        assert!(app.session.preview(&[(id, p)]).is_ok(), "{style}: the face's fillet builds");
        d.extra.insert("swap_ends".into(), json!(true));
        let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
        let b = start_of(&p);
        assert!(app.session.preview(&[(id, p)]).is_ok(), "{style}: swapped, it builds too");
        // Both ends are corners of the top face, at either end of one of its edges.
        for end in [a, b] {
            assert!((end.z - 20.0).abs() < 1e-9 && [0.0, 40.0].contains(&end.x) && [0.0, 30.0].contains(&end.y), "{style}: {end:?}");
        }
        assert!(a.dist(b) > 1.0, "{style}: Swap Ends moves the start to the edge's other end");
    }
}

/// #34073: a face-only variable fillet saved with its ends swapped opens with Swap Ends on, so
/// OK on an unchanged edit keeps its start rather than moving it to the edge's other end.
#[test]
fn a_face_only_variable_fillet_keeps_its_swapped_start_when_edited() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let top = face(&h.app, Vec3::new(20.0, 15.0, 20.0));
    let mut d = start(&mut h.app, vec![top], "solid.fillet");
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "1 mm".into();
    }
    d.extra.insert("type".into(), json!("variable"));
    d.extra.insert("radius2".into(), json!("3 mm"));
    d.extra.insert("swap_ends".into(), json!(true));
    let sent = apply_commands(&h.app, &d).unwrap().remove(0).1["start"].clone();
    assert!(sent.is_array(), "{sent}");
    h.app.dialog = None;
    let id = apply(&mut h.app, &d);
    // Opened as Edit opens it: rolled back to before the fillet, so the face has its own edges
    // again (after it, the top face is the one the fillet shrank, and its edges end elsewhere).
    h.app.edit_feature(id);
    h.frames(3);
    let e = h.app.dialog.clone().expect("the Fillet window opens for editing");
    assert_eq!(e.extra.get("swap_ends"), Some(&json!(true)), "the saved start is the swapped end");
    let p = apply_commands(&h.app, &e).unwrap().remove(0).1;
    assert_eq!(p["params"]["start"], sent, "{p}");
}

/// The saved start of fillet `id`, in the frame it is kept in (the body's own).
fn saved_fillet_start(h: &crate::scenario::Harness, id: u64) -> Vec3 {
    use solidcraft_engine::doc::{FeatureKind, FilletStyle};
    match &h.app.session.doc.feature(id).unwrap().kind {
        FeatureKind::Fillet { style: FilletStyle::Variable { start, .. } | FilletStyle::Spline { start, .. }, .. } => start.0,
        other => panic!("not a variable or spline fillet: {other:?}"),
    }
}

/// Opens fillet `id` with Edit, presses OK without a change, and applies what the window sends:
/// whether Swap Ends showed on, the start sent, and the volume after.
fn edit_fillet_unchanged(h: &mut crate::scenario::Harness, id: u64) -> (bool, serde_json::Value, f64) {
    h.app.dialog = None;
    h.app.edit_feature(id);
    h.frames(3);
    let e = h.app.dialog.clone().expect("the Fillet window opens for editing");
    let swapped = e.extra.get("swap_ends") == Some(&json!(true));
    let commands = apply_commands(&h.app, &e).unwrap();
    let sent = commands.iter().find_map(|(_, p)| p.pointer("/params/start").or_else(|| p.get("start")).cloned()).unwrap_or_default();
    crate::dialogs::roll_marker(&mut h.app, None).unwrap();
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    h.app.dialog = None;
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "a feature failed after the edit");
    (swapped, sent, fillet_volume(h))
}

fn fillet_volume(h: &mut crate::scenario::Harness) -> f64 {
    h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

/// #34073 review: a face-only variable or spline fillet saved (by command) with its start at a
/// corner that is neither end of the face's first edge, or near a corner, keeps that start on an
/// unchanged Edit and OK: the window sends it back as saved and the volume stays.
#[test]
fn a_face_only_fillet_keeps_a_start_at_another_corner_when_edited() {
    // Start, and the volume the reviewer measured for it (the near corner builds as 40, 0, 20).
    for (style, start, expected) in [
        ("variable", [40.0, 30.0, 20.0], Some(23869.00752)),
        ("variable", [40.0, 0.0, 20.0], Some(23872.15688)),
        ("variable", [30.0, 5.0, 20.0], Some(23872.15688)),
        ("spline", [40.0, 30.0, 20.0], None),
    ] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut fillet = json!({"faces": [[20, 15, 20]], "radius": 1, "type": style, "start": start});
        if style == "variable" {
            fillet["radius2"] = json!(3);
        } else {
            fillet["knots"] = json!([0.0, 0.0, 1.0, 1.0]);
            fillet["radii"] = json!([3]);
        }
        let id = h.app.run("solid.fillet", fillet).unwrap()["feature"].as_u64().unwrap();
        let saved = saved_fillet_start(&h, id);
        let before = fillet_volume(&mut h);
        if let Some(v) = expected {
            assert!((before - v).abs() < 1e-3, "{style} {start:?}: built {before}, expected {v}");
        }
        let (swapped, sent, after) = edit_fillet_unchanged(&mut h, id);
        assert!(!swapped, "{style} {start:?}: Swap Ends shows off");
        assert_eq!(sent, json!([saved.x, saved.y, saved.z]), "{style} {start:?}: OK sends the saved start");
        assert!(saved_fillet_start(&h, id).dist(saved) < 1e-9, "{style} {start:?}: the saved start moved");
        assert!((after - before).abs() < 1e-6 * before, "{style} {start:?}: volume {before} became {after}");
    }
}

/// #34073 review: in a component moved 200 mm along x, a face-only variable fillet made with Swap
/// Ends on opens with it on again, and OK sends the same start: the saved start, in the part's own
/// frame, is placed where the part is shown before it is compared with the face's edge.
#[test]
fn a_face_only_fillet_in_a_moved_part_keeps_its_swapped_start_when_edited() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [200, 0, 0]})).unwrap();
    let top = crate::dialogs::face_sel(&h.app.session, Vec3::new(220.0, 15.0, 20.0)).expect("the moved top face");
    let mut d = start(&mut h.app, vec![top], "solid.fillet");
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "1 mm".into();
    }
    d.extra.insert("type".into(), json!("variable"));
    d.extra.insert("radius2".into(), json!("3 mm"));
    d.extra.insert("swap_ends".into(), json!(true));
    let commands = apply_commands(&h.app, &d).unwrap();
    let sent = commands[0].1["start"].clone();
    assert!(sent[0].as_f64().is_some_and(|x| x >= 199.0), "a new fillet sends its start where the part is shown: {sent}");
    h.app.dialog = None;
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    let id = h.app.session.doc.features.last().unwrap().id;
    let saved = saved_fillet_start(&h, id);
    assert!(saved.x <= 41.0, "the start is kept in the part's own frame: {saved:?}");
    let before = fillet_volume(&mut h);
    let (swapped, again, after) = edit_fillet_unchanged(&mut h, id);
    assert!(swapped, "Swap Ends shows on for the saved swapped start");
    assert_eq!(again, sent, "OK sends the start the fillet was made with");
    assert!(saved_fillet_start(&h, id).dist(saved) < 1e-9, "the saved start moved: {saved:?}");
    assert!((after - before).abs() < 1e-6 * before, "volume {before} became {after}");
}

/// #34073 review: an edited variable fillet whose start was the edge's last point, until an
/// earlier edit made the edge longer, keeps that start with Swap Ends off; on, it goes to the end
/// farther from it, so Swap Ends still turns the round about.
#[test]
fn swap_ends_turns_an_edited_fillet_about_after_its_edge_grew() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let block = h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap()["feature"].as_u64().unwrap();
    // The front top edge, 1 mm to 5 mm, swapped: the start saved at 40, 0, 20.
    let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 0.0, 20.0)).expect("the front top edge");
    let mut d = start(&mut h.app, vec![edge], "solid.fillet");
    if let Kind::Fillet { radius, .. } = &mut d.kind {
        *radius = "1 mm".into();
    }
    d.extra.insert("type".into(), json!("variable"));
    d.extra.insert("radius2".into(), json!("5 mm"));
    d.extra.insert("swap_ends".into(), json!(true));
    h.app.dialog = None;
    let id = apply(&mut h.app, &d);
    assert!(saved_fillet_start(&h, id).dist(Vec3::new(40.0, 0.0, 20.0)) < 1e-9, "{:?}", saved_fillet_start(&h, id));
    h.app.run("timeline.edit", json!({"feature": block, "set": {"length": "60", "width": "50"}})).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    let e = h.app.dialog.clone().expect("the Fillet window opens for editing");
    let sent = |swap: bool| {
        let mut e = e.clone();
        e.extra.insert("swap_ends".into(), json!(swap));
        let commands = apply_commands(&h.app, &e).unwrap();
        commands.iter().find_map(|(_, p)| p.pointer("/params/start").or_else(|| p.get("start")).cloned()).unwrap_or_default()
    };
    assert_eq!(sent(false), json!([40.0, 0.0, 20.0]), "off: the saved start");
    assert_eq!(sent(true), json!([0.0, 0.0, 20.0]), "on: the edge's end farther from the saved start");
}

/// #34073 review: the picked-edge case in a moved part. A variable fillet on an edge of a part
/// moved 200 mm along x, its start at the edge's end shown at 240, 0, 20 (40, 0, 20 in the part),
/// keeps that start on an unchanged Edit and OK.
#[test]
fn an_edge_fillet_in_a_moved_part_keeps_its_start_when_edited() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [200, 0, 0]})).unwrap();
    let fillet = json!({"edges": [[220, 0, 20]], "radius": 1, "type": "variable", "radius2": 3, "start": [240, 0, 20], "tangent_chain": false});
    let id = h.app.run("solid.fillet", fillet).unwrap()["feature"].as_u64().unwrap();
    let saved = saved_fillet_start(&h, id);
    let before = fillet_volume(&mut h);
    let (_, sent, after) = edit_fillet_unchanged(&mut h, id);
    assert_eq!(sent, json!([240.0, 0.0, 20.0]), "OK sends the start where the part is shown");
    assert!(saved_fillet_start(&h, id).dist(saved) < 1e-9, "the saved start moved: {saved:?}");
    assert!((after - before).abs() < 1e-6 * before, "volume {before} became {after}");
}

/// Use an actual mesh point, as a viewport pick does; analytic cylinder points need not lie
/// on the display mesh's facets.
pub(crate) fn thread_face(app: &SolveApp, body: &str) -> Sel {
    let state = app.session.world_state().unwrap();
    let body_state = state.body(body).unwrap();
    let index = solidcraft_engine::doc::naming::face_spots(body_state)
        .into_iter()
        .enumerate()
        .find_map(|(index, spot)| {
            spot.filter(|spot| matches!(spot.surface, Some(solidcraft_engine::kernel::FaceSurface::Cylinder { .. }))).map(|_| index)
        })
        .unwrap();
    let mesh = body_state.mesh();
    let point = mesh
        .triangles
        .iter()
        .zip(&mesh.tri_face)
        .find_map(|(triangle, face)| {
            if *face as usize != index {
                return None;
            }
            mesh.tri(triangle).map(|[a, b, c]| (a + b + c) / 3.0)
        })
        .unwrap();
    Sel::Face { body: body.into(), index, point }
}

#[test]
fn thread_size_suggestion_matches_the_feature_for_shafts_and_holes() {
    for (diameter, internal, expected) in [(8.0, false, "M8"), (20.0, false, "M20"), (5.0, true, "M5")] {
        let mut app = app_with(json!([]));
        if internal {
            app.run("solid.box", json!({"corner":[-10,-10,0],"length":20,"width":20,"height":10})).unwrap();
        }
        app.run("solid.cylinder", json!({"radius":diameter / 2.0,"height":10,"body_name":"Cylinder"})).unwrap();
        if internal {
            app.run("solid.combine", json!({"target":"Body1","tools":["Cylinder"],"operation":"cut"})).unwrap();
        }
        let pick = thread_face(&app, if internal { "Body1" } else { "Cylinder" });
        let saved = app.session.doc.to_json();
        let d = start(&mut app, vec![pick], "solid.thread");
        assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == expected), "{:?}", d.kind);
        assert_eq!(app.session.doc.to_json(), saved, "suggesting a size is read-only");
        let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
        assert!(params.get("designation").is_none(), "an automatic size stays automatic");
        let result = app.session.execute(&command, &params).unwrap();
        assert_eq!(result["thread"]["designation"], expected);
        assert_eq!(result["thread"]["internal"], internal);
    }
}

#[test]
fn thread_size_suggestion_follows_picks_without_overwriting_manual_sizes() {
    let mut app = app_with(json!([
        {"command":"solid.cylinder","params":{"radius":4,"height":10}},
        {"command":"solid.cylinder","params":{"base":[30,0,0],"radius":10,"height":10}},
        {"command":"solid.cylinder","params":{"base":[200,0,0],"radius":50,"height":10}}
    ]));
    let small = thread_face(&app, "Body1");
    let large = thread_face(&app, "Body2");
    let past_coarse = thread_face(&app, "Body3");
    let planar = crate::dialogs::face_sel(&app.session, Vec3::new(0.0, 0.0, 10.0)).unwrap();
    let mut d = start(&mut app, vec![], "solid.thread");
    for (pick, expected) in [
        (small.clone(), "M8"),
        (large.clone(), "M20"),
        (large.clone(), "M20"),
        (small.clone(), "M8"),
        // Past the coarse table the face takes ISO 261's 100 mm size at its coarsest pitch, 6 mm,
        // automatically, and the next face replaces it.
        (past_coarse, "M100x6"),
        (small.clone(), "M8"),
        (planar, ""),
    ] {
        d.pick(&app.session, pick);
        assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == expected), "{:?}", d.kind);
    }
    d.take_box(&app.session, vec![], false);
    assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation.is_empty()));
    d.take_box(&app.session, vec![small], false);
    assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == "M8"));
    if let Kind::Thread { designation, .. } = &mut d.kind {
        *designation = "M8x1".into();
    }
    d.pick(&app.session, large);
    assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == "M8x1"));
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["designation"], "M8x1");
}

/// Preselection and explicit additions keep automatic sizing separate for different shaft diameters.
#[test]
fn threads_on_different_selected_diameters_keep_each_faces_automatic_size() {
    for preselect_both in [false, true] {
        let mut app = app_with(json!([
            {"command":"solid.cylinder","params":{"radius":4,"height":10}},
            {"command":"solid.cylinder","params":{"base":[30,0,0],"radius":10,"height":10}}
        ]));
        let small = thread_face(&app, "Body1");
        let large = thread_face(&app, "Body2");
        let before = app.session.doc.to_json();
        let selection = if preselect_both { vec![small.clone(), large.clone()] } else { vec![small.clone()] };
        let mut d = start(&mut app, selection, "solid.thread");
        if !preselect_both {
            assert!(!d.inputs[0].multi);
            assert_eq!(d.inputs[0].items, vec![small.clone()]);
            d.take_box(&app.session, vec![large.clone()], true);
        }
        assert!(d.inputs[0].multi);
        assert_eq!(d.inputs[0].items, vec![small, large]);
        assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == "M8"));
        assert_eq!(app.session.doc.to_json(), before, "suggesting a size is read-only");
        let commands = apply_commands(&app, &d).unwrap();
        assert_eq!(commands.len(), 1);
        let (command, params) = &commands[0];
        assert_eq!(command, "solid.thread");
        assert_eq!(params["faces"].as_array().unwrap().len(), 2);
        assert!(params.get("designation").is_none(), "each face must keep automatic sizing");
        let reply = app.session.execute(command, params).unwrap();
        let id = reply["feature"].as_u64().unwrap();
        let state = app.session.model.state();
        assert_eq!(state.threads.len(), 2);
        for (thread, (body, expected)) in state.threads.iter().zip([("Body1", "M8"), ("Body2", "M20")]) {
            assert_eq!(thread.body, body);
            assert_eq!(thread.designation, expected);
            assert!(!thread.internal);
            assert_eq!(thread.feature, id, "different automatic sizes still belong to one feature");
        }
    }
}

#[test]
fn thread_size_suggestion_reopens_without_changing_saved_thread_parameters() {
    for designation in [None, Some("M8"), Some("M8x1")] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"radius":4,"height":10})).unwrap();
        let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("a face") };
        let mut params = json!({"face":point});
        if let Some(size) = designation {
            params["designation"] = json!(size);
        }
        let id = h.app.run("solid.thread", params).unwrap()["feature"].as_u64().unwrap();
        let mut before = h.app.session.doc.feature(id).unwrap().kind.clone();
        // Editing a legacy point-only selection records its body, preserving every thread option.
        if let solidcraft_engine::doc::FeatureKind::Thread { target_bodies, single_face_selection, .. } = &mut before {
            *target_bodies = vec!["Body1".into()];
            *single_face_selection = true;
        }
        h.app.edit_feature(id);
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(!d.inputs[0].multi, "a saved single face keeps replacement clicks");
        assert!(matches!(&d.kind, Kind::Thread { designation: size, .. } if size == designation.unwrap_or("M8")), "{d:?}");
        let (command, params) = apply_commands(&h.app, d).unwrap().remove(0);
        h.app.session.execute(&command, &params).unwrap();
        assert_eq!(h.app.session.doc.feature(id).unwrap().kind, before);
    }
}

#[test]
fn thread_size_suggestion_can_be_cleared_and_edited_in_the_dialog() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10})).unwrap();
    let pick = thread_face(&h.app, "Body1");
    h.app.session.selection = vec![pick.clone()];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:clear:Cylindrical face"}})).unwrap();
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation.is_empty()));
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:thread_size"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    // Even deliberately typing the same size turns it into an explicit override.
    h.step(&json!({"text":"M8"})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(apply_commands(&h.app, d).unwrap()[0].1["designation"], "M8");
    h.step(&json!({"click":{"handle":"dialog:clear:Cylindrical face"}})).unwrap();
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick);
    h.frames(2);
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["designation"], "M8");
}

#[test]
fn modeled_thread_survives_timeline_double_click_and_ok() {
    for (analytic_pick, change_length) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run("solid.cylinder", json!({"radius":4,"height":4})).unwrap();
        let smooth_volume = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().measure().volume;
        let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("face") };
        let point = if analytic_pick { Vec3::new(4.0, 0.0, 2.0) } else { point };
        let id = h.app.run("solid.thread", json!({"face":point,"designation":"M8x1","modeled":true})).unwrap()["feature"].as_u64().unwrap();
        let threaded_volume = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().measure().volume;
        assert!(smooth_volume - threaded_volume > 1.0);
        h.frames(4);
        h.step(&json!({"click":{"handle":"timeline:Thread1"},"double":true})).unwrap();
        h.frames(4);
        assert_eq!(h.app.dialog.as_ref().unwrap().extra["modeled"], true);
        assert_eq!(h.app.dialog.as_ref().unwrap().editing, Some((id, None)));
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the cylinder stays selected");
        if change_length {
            for handle in ["dialog:Extent", "dialog:Extent:Length", "dialog:Length"] {
                h.step(&json!({"click":{"handle":handle}})).unwrap();
            }
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text":"2 mm"})).unwrap();
            // Both ends of the shaft are free: a length starts from the end picked.
            let top = crate::dialogs::edge_sel(&h.app.session, Vec3::new(4.0, 0.0, 4.0)).unwrap();
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs.iter_mut().find(|i| i.label == "Start side (optional)").unwrap().items = vec![top];
        }
        if h.app.dialog.as_ref().unwrap().previews() {
            wait_feature_preview(&mut h);
            assert_eq!(h.app.preview.replaced, ["Body1"]);
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while h.app.applying.is_some() && std::time::Instant::now() < deadline {
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.frames(4);
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
        assert!(h.app.applying.is_none() && !h.app.preview.active && h.app.preview.replaced.is_empty());
        assert_eq!(h.app.session.doc.marker, None);
        assert!(matches!(h.app.session.doc.feature(id).unwrap().kind, solidcraft_engine::doc::FeatureKind::Thread { modeled: true, .. }));
        let result = h.app.session.model.result(id).unwrap();
        assert!(!result.skipped && result.error.is_none(), "{result:?}");
        let edited_volume = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().measure().volume;
        assert!(smooth_volume - edited_volume > 1.0, "the modeled cut disappeared: {smooth_volume} -> {edited_volume}");
        if change_length {
            assert!(edited_volume - threaded_volume > 1.0, "shortening the thread restores some material");
        } else {
            assert!((edited_volume - threaded_volume).abs() < 1e-6);
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.marker, None);
        let restored = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().measure().volume;
        assert!((restored - threaded_volume).abs() < 1e-6, "one undo restores the original modeled thread");
    }
}

/// A modeled thread's editor previews; unticking Modeled makes it a plain edit, so its OK
/// computes off the window thread from the design as it is: a body hidden meanwhile doesn't
/// refuse it as a changed design.
#[test]
fn a_thread_edit_switched_to_cosmetic_applies_after_a_body_is_hidden() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.app.run("solid.cylinder", json!({"radius":4,"height":4})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":4,"width":4,"height":4})).unwrap();
    let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("face") };
    let id = h.app.run("solid.thread", json!({"face":point,"designation":"M8x1","modeled":true})).unwrap()["feature"].as_u64().unwrap();
    h.frames(4);
    h.step(&json!({"click":{"handle":"timeline:Thread1"},"double":true})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.as_ref().unwrap().previews(), "a modeled thread previews");
    h.app.dialog.as_mut().unwrap().extra["modeled"] = json!(false);
    assert!(!h.app.dialog.as_ref().unwrap().previews());
    h.app.run("browser.visibility", json!({"items":["Body2"],"visible":false})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    for _ in 0..500 {
        if h.app.applying.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frames(4);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.marker, None);
    assert!(matches!(h.app.session.doc.feature(id).unwrap().kind, solidcraft_engine::doc::FeatureKind::Thread { modeled: false, .. }));
}

#[test]
fn planar_face_reopen_keeps_the_tight_pick_tolerance() {
    for (command, mut params, point) in [
        ("solid.box", json!({"length":100,"width":100,"height":100}), Vec3::new(50.0, 50.0, 100.0)),
        ("solid.cylinder", json!({"radius":50,"height":100}), Vec3::new(0.0, 0.0, 100.0)),
    ] {
        let mut h = crate::scenario::Harness::new();
        let base = h.app.run(command, params.clone()).unwrap()["feature"].clone();
        let feature = h.app.run("solid.offset_face", json!({"faces":[point],"distance":2})).unwrap()["feature"].as_u64().unwrap();
        h.app.edit_feature(feature);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "an unchanged planar pick reopens");
        crate::dialogs::cancel(&mut h.app);

        // Move the upstream face away from its saved pick, but by less than the body's
        // display tolerance. The cylinder case also checks planar caps on curved bodies.
        params["height"] = json!(99.99);
        h.app.run("timeline.redefine", json!({"feature":base,"command":command,"params":params})).unwrap();
        h.app.edit_feature(feature);
        assert!(h.app.session.world_state().unwrap().body("Body1").unwrap().display_tol() > 0.01);
        assert!(crate::dialogs::face_sel(&h.app.session, point - Vec3::Z * 0.01).is_some());
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "{command}: a stale planar pick must stay empty");
    }
}

#[test]
fn curved_face_refill_keeps_its_pick_but_rejects_points_outside_the_mesh_tolerance() {
    let mut app = app_with(json!([]));
    app.run("solid.cylinder", json!({"radius":4,"height":4})).unwrap();
    let point = Vec3::new(4.0, 0.0, 2.0);
    let pick = crate::dialogs::face_sel(&app.session, point).unwrap();
    assert!(matches!(pick, Sel::Face { point: kept, .. } if kept == point));
    assert!(crate::dialogs::face_sel(&app.session, Vec3::new(4.1, 0.0, 2.0)).is_none());
    assert!(crate::dialogs::face_sel(&app.session, Vec3::new(f64::NAN, 0.0, 2.0)).is_none());
}

#[test]
fn thread_choices_apply_a_fine_pitch_and_partial_modelled_thread() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10})).unwrap();
    h.app.session.selection = vec![thread_face(&h.app, "Body1")];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    let saved = h.app.session.doc.to_json();
    // A pitch of 1 mm is the ISO metric fine series' M8x1, which sizes the shaft; unticking
    // Automatic size keeps that size, as choosing the pitch did.
    crate::dialogs_thread::tests::choose_listed(&mut h, "thread.series", "thread.series.iso_metric_fine");
    for handle in ["dialog:Automatic size", "dialog:Extent", "dialog:Extent:Length", "dialog:Length"] {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
    }
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"4 mm"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Modeled"}})).unwrap();
    let (command, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(params["designation"], "M8x1");
    assert_eq!(params["length"], "4 mm");
    assert_eq!(params["modeled"], true);
    assert_eq!(h.app.session.doc.to_json(), saved, "changing options only previews");
    let before = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().measure().volume;
    let result = h.app.session.execute(&command, &params).unwrap();
    let state = h.app.session.world_state().unwrap();
    let after = state.body("Body1").unwrap().mesh().measure().volume;
    assert!(before - after > 1.0, "the selected fine pitch must cut the shaft");
    let id = result["feature"].as_u64().unwrap();
    let kind = &h.app.session.doc.feature(id).unwrap().kind;
    assert!(matches!(kind, solidcraft_engine::doc::FeatureKind::Thread { designation: Some(d), length: Some(l), modeled: true, .. }
        if d == "M8x1" && l == "4 mm"));
}

#[test]
fn thread_choices_reset_to_the_face_and_can_freeze_the_same_size() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":10})).unwrap();
    h.app.session.selection = vec![thread_face(&h.app, "Body1")];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    // A pitch of 0.75 mm on M6 is the ISO metric fine series' M6x0.75 (ISO 261).
    crate::dialogs_thread::tests::choose_listed(&mut h, "Size", "M6");
    crate::dialogs_thread::tests::choose_listed(&mut h, "thread.series", "thread.series.iso_metric_fine");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(apply_commands(&h.app, d).unwrap()[0].1["designation"], "M6x0.75");
    h.step(&json!({"click":{"handle":"dialog:Automatic size"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    // The face's size in the series of that pitch: ISO 261's M8x1.
    assert!(matches!(&d.kind, Kind::Thread { designation, .. } if designation == "M8x1"));
    assert!(apply_commands(&h.app, d).unwrap()[0].1.get("designation").is_none());
    h.step(&json!({"click":{"handle":"dialog:Automatic size"}})).unwrap();
    assert_eq!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["designation"], "M8x1");
}

#[test]
fn thread_choices_preserve_custom_saved_pairs_and_offer_large_fine_pitches() {
    for (diameter, designation) in [(7.3, "M7.3x0.6"), (56.0, "M56")] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.cylinder", json!({"radius":diameter / 2.0,"height":10})).unwrap();
        let Sel::Face { point, .. } = thread_face(&h.app, "Body1") else { panic!("a face") };
        let id = h.app.run("solid.thread", json!({"face":point,"designation":designation})).unwrap()["feature"].as_u64().unwrap();
        h.app.edit_feature(id);
        h.frames(2);
        // The Size row names the saved size, its diameter and pitch: a catalogue size, or a custom
        // one as it was typed.
        assert!(h.widget(designation).is_some(), "{designation}");
        let (_, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert_eq!(params["params"]["designation"], designation);
        if diameter == 56.0 {
            // A pitch of 2 mm is the ISO metric fine series' M56x2 (ISO 261).
            crate::dialogs_thread::tests::choose_listed(&mut h, "thread.series", "thread.series.iso_metric_fine");
            crate::dialogs_thread::tests::choose_listed(&mut h, "Size", "M56x2");
            let (command, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
            assert_eq!(params["params"]["designation"], "M56x2");
            h.app.session.execute(&command, &params).unwrap();
            let mut reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
            // This test submits the edit command directly; finish the editor's rollback
            // before checking the complete saved design.
            reopened.marker = None;
            let session = solidcraft_engine_app::session_new(reopened);
            assert_eq!(session.world_state().unwrap().threads[0].designation, "M56x2");
        }
    }
}

#[test]
fn thread_choices_can_start_without_a_face_and_recover_from_invalid_text() {
    let mut h = crate::scenario::Harness::new();
    h.step(&json!({"start":"solid.thread"})).unwrap();
    crate::dialogs_thread::tests::choose_listed(&mut h, "Size", "M8");
    h.step(&json!({"click":{"handle":"dialog:thread_size"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Munknown"})).unwrap();
    h.frames(2);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "Munknown"));
    // The long popup opens at the text typed: scroll the visible list to the size before clicking
    // it, as a person would, rather than a clipped handle.
    crate::dialogs_thread::tests::choose_listed(&mut h, "Size", "M8");
    // The coarse pitch is written as ISO 261 writes it: without the pitch.
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Thread { designation, .. } if designation == "M8"));
    if let Kind::Thread { designation, .. } = &h.app.dialog.as_ref().unwrap().kind {
        assert_eq!(solidcraft_engine::doc::read_thread(designation).ok().map(|t| (t.major_diameter, t.pitch)), Some((8.0, 1.25)));
    }
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "a face is still required");
}

#[test]
fn modelled_thread_preview_updates_reports_errors_and_cancels_without_changes() {
    fn designation(h: &mut crate::scenario::Harness, text: &str) {
        h.step(&json!({"click":{"handle":"dialog:thread_size"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":text})).unwrap();
    }
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius":4,"height":2})).unwrap();
    let saved = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.app.session.selection = vec![thread_face(&h.app, "Body1")];
    h.step(&json!({"start":"solid.thread"})).unwrap();
    designation(&mut h, "M8x1");
    h.step(&json!({"click":{"handle":"dialog:Modeled"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("modeled"), Some(&json!(true)), "{:?}", h.app.dialog);
    assert!(crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_ok(), "{:?}", h.app.dialog);
    wait_feature_preview(&mut h);
    assert_eq!(h.app.preview.replaced, ["Body1"]);
    let first_key = h.app.preview.key;
    designation(&mut h, "M8x1.3");
    wait_feature_preview(&mut h);
    assert_ne!(h.app.preview.key, first_key, "changing pitch updates the preview before OK");
    designation(&mut h, "M6x1.3");
    for _ in 0..500 {
        h.frames(2);
        if !h.app.preview.busy && h.app.preview.error.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.preview.error.as_deref().is_some_and(|e| e.contains("does not fit")), "{:?}", h.app.preview.error);
    designation(&mut h, "M8x1.3");
    // The M6 error stays until the new preview starts; wait for it to go, or
    // `wait_feature_preview` would stop at the stale error on a host that schedules the
    // preview a few frames later.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while h.app.preview.error.is_some() && std::time::Instant::now() < deadline {
        h.frames(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    wait_feature_preview(&mut h);
    assert!(h.app.preview.error.is_none());
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"click":{"handle":"dialog:Modeled"}})).unwrap();
    h.frames(2);
    assert!(!h.app.preview.active && h.app.preview.replaced.is_empty(), "cosmetic threads leave the original body visible");
    h.step(&json!({"click":{"handle":"dialog:Modeled"}})).unwrap();
    wait_feature_preview(&mut h);
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none() && !h.app.preview.active && h.app.preview.replaced.is_empty());
    assert_eq!(h.app.session.doc.to_json(), saved);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn newer_options_reach_their_commands() {
    let mut app = boxed();
    // Thread: Modeled.
    let side = face(&app, Vec3::new(20.0, 0.0, 10.0));
    let mut d = start(&mut app, vec![side.clone()], "solid.thread");
    d.extra.insert("modeled".into(), json!(true));
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["modeled"], json!(true));
    // Combine into a new component.
    app.dialog = None;
    let mut d = start(&mut app, vec![], "solid.combine");
    d.extra.insert("new_component".into(), json!(true));
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![Sel::Body { name: "Body2".into() }];
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["new_component"], json!(true));
    // Hole: To Object sends the place to drill to instead of a depth.
    app.dialog = None;
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let mut d = start(&mut app, vec![top], "solid.hole");
    let mut to = crate::selection::SelInput::new("To Object", crate::selection::FACES | crate::selection::VERTICES, false);
    to.items = vec![face(&app, Vec3::new(20.0, 15.0, 0.0))];
    d.inputs.push(to);
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert!(p["to"].is_array() && p.get("depth").is_none(), "{p}");
}

#[test]
fn boundary_fill_finds_the_cells_and_fills_the_ticked_ones() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20}},
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20, "corner": [10, 10, 0], "operation": "new"}}
    ]));
    let mut d = start(&mut app, vec![], "solid.boundary_fill");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.dialog = Some(d);
    // The dialog finds the cells on its next frame.
    let ctx = crate::fonts::test_context();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
    let mut d = app.dialog.take().unwrap();
    let Kind::BoundaryFill { cells, .. } = &mut d.kind else { panic!() };
    // Only A, only B, and both.
    assert_eq!(cells.len(), 3, "{cells:?}");
    assert!(cells.iter().any(|c| c.1 == "Inside Body1, Body2"));
    // Fill just the overlap.
    for c in cells.iter_mut() {
        c.2 = c.1 == "Inside Body1, Body2";
    }
    let id = apply(&mut app, &d);
    assert!(app.session.model.result(id).is_some_and(|r| r.error.is_none()));
    // A new body filling the 10 x 10 x 20 overlap.
    let vols: Vec<f64> = app.session.model.state().bodies.iter().map(|b| b.mesh().measure().volume).collect();
    assert!(vols.len() == 3 && vols.iter().any(|v| (v - 2000.0).abs() < 1.0), "{vols:?}");
}

/// #45357: a tool has grown over the point that picked the filled cell. The edit window ticks the
/// cell that is filled, not the one the point is in by now.
#[test]
fn boundary_fill_edit_ticks_the_cell_that_was_picked() {
    let mut app = app_with(json!([
        {"command": "parameters.add", "params": {"name": "W", "expression": "40 mm"}},
        {"command": "solid.box", "params": {"length": "W", "width": 30, "height": 10, "body_name": "Block"}},
        {"command": "solid.box", "params": {"length": 50, "width": 10, "height": 20, "corner": [10, 5, 5], "operation": "new", "body_name": "Post"}},
        {"command": "solid.boundary_fill", "params": {"tools": ["Block", "Post"], "cells": [[50, 10, 7]], "operation": "new", "body_name": "Fill", "name": "F"}}
    ]));
    app.run("parameters.change", json!({"name": "W", "expression": "52 mm"})).unwrap();
    let id = app.session.doc.find_feature("F").unwrap().id;
    app.edit_feature(id);
    let Some(Kind::BoundaryFill { cells, .. }) = app.dialog.as_ref().map(|d| &d.kind) else { panic!("open") };
    let ticked: Vec<&str> = cells.iter().filter(|c| c.2).map(|c| c.1.as_str()).collect();
    assert_eq!(ticked, ["Inside Post"], "{cells:?}");
}

/// The tools move apart under the open dialog (a script, an agent, a parameter): the cells are
/// found again, so OK never fills a cell of the tools as they were.
#[test]
fn boundary_fill_finds_the_cells_again_when_the_tools_change() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20}},
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20, "corner": [10, 10, 0], "operation": "new"}}
    ]));
    let mut d = start(&mut app, vec![], "solid.boundary_fill");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.dialog = Some(d);
    let ctx = crate::fonts::test_context();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
    let count = |app: &SolveApp| match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::BoundaryFill { cells, .. }) => cells.len(),
        _ => panic!("open"),
    };
    assert_eq!(count(&app), 3);
    app.run("solid.move", json!({"bodies": ["Body2"], "translate": [100, 0, 0]})).unwrap();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
    assert_eq!(count(&app), 2, "apart, the tools make two cells: no overlap is left to fill");
}

#[test]
fn align_snaps_to_centres_and_edge_middles() {
    let mut app = boxed();
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![face(&app, Vec3::new(20.0, 15.0, 0.0))];
    d.inputs[2].items = vec![edge(&app, Vec3::new(20.0, 0.0, 20.0))];
    d.extra.insert("from_snap".into(), json!("center"));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["from"]["snap"], json!("face_center"));
    assert_eq!(p["to"]["snap"], json!("edge_mid"));
}

/// A snap point of no body (a sketch line's middle) aligns to where it is, not to the origin.
#[test]
fn align_takes_a_bodyless_snap_point_where_it_is() {
    let mut app = boxed();
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(30.0, 5.0, 0.0) }];
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(0.0, 0.0, 0.0) }];
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_ne!(p["from"], json!("origin"), "{p}");
    assert_eq!(p["to"], json!("origin"), "{p}");
}

/// Align by frames (#6257): a sketch circle or point picked as To is a frame whatever the snap, a
/// face with the Joint Origin snap is the joint origin the Joint dialog makes of it, and Angle is
/// sent when given; As Picked builds what it built before.
#[test]
fn align_takes_sketch_frames_and_joint_origins() {
    let mut app = boxed();
    app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    app.run("sketch.circle.center", json!({"center": [60, 5], "radius": 3, "id": "ring"})).unwrap();
    app.run("sketch.point", json!({"point": [70, 5], "id": "p"})).unwrap();
    app.run("sketch.finish", json!({})).unwrap();
    let sketch = app.session.doc.find_feature("S").unwrap().id;
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    let bottom = face(&app, Vec3::new(20.0, 15.0, 0.0));
    d.inputs[1].items = vec![bottom.clone()];
    d.extra.insert("from_snap".into(), json!("picked"));
    d.active = 2;
    let ring = d.candidate(
        &app.session,
        &crate::viewport::Hit::SketchCurve { sketch, id: "ring".into(), straight: false, point: Vec3::new(63.0, 5.0, 0.0), ink_frame: None },
    );
    assert!(ring.is_some(), "the To input takes a sketch circle");
    d.pick(&app.session, ring.unwrap());
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["to_frame"], json!({"sketch": sketch, "curve": "ring"}));
    assert!(p["from_face"].is_array() && p.get("from_frame").is_none() && p.get("angle").is_none(), "{p}");
    // The Joint Origin snap, and a turn.
    d.extra.insert("from_snap".into(), json!("origin"));
    if let Kind::Align { angle, .. } = &mut d.kind {
        *angle = "45".into();
    }
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["from_frame"], crate::dialogs_assembly::snap_of(&app.session, &bottom).unwrap().param);
    assert!(p.get("from_face").is_none() && p["angle"] == json!("45"), "{p}");
    // A sketch point is a frame too, and the command runs.
    d.inputs[2].items.clear();
    let at = cad_values::Vec2::new(70.0, 5.0);
    let point = d.candidate(&app.session, &crate::viewport::Hit::SketchPoint { sketch, id: "p".into(), at }).unwrap();
    d.pick(&app.session, point);
    assert_eq!(apply_commands(&app, &d).unwrap().remove(0).1["to_frame"], json!({"sketch": sketch, "point": "p"}));
    let id = apply(&mut app, &d);
    assert!(app.session.model.result(id).is_some_and(|r| r.error.is_none()));
}

/// #13502: X, Y and Z limit a move between points. With a face pick the dialog says so in its own
/// words, and with points the axes are sent.
#[test]
fn align_with_cleared_axes_and_a_face_pick_says_what_axes_are_for() {
    let mut app = boxed();
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![face(&app, Vec3::new(20.0, 15.0, 0.0))];
    d.inputs[2].items = vec![face(&app, Vec3::new(20.0, 15.0, 20.0))];
    if let Kind::Align { axes, .. } = &mut d.kind {
        *axes = [false, true, false];
    }
    let error = apply_commands(&app, &d).unwrap_err();
    assert!(error.contains("X, Y and Z limit a move between points"), "{error}");
    assert!(!error.contains("from_face"), "{error}");
    // A face's centre faces a way too, as the command takes it: said the same.
    d.extra.insert("from_snap".into(), json!("center"));
    d.extra.insert("to_snap".into(), json!("center"));
    let error = apply_commands(&app, &d).unwrap_err();
    assert!(error.contains("X, Y and Z limit a move between points"), "{error}");
    // Both ends points: the axes go to the command.
    let saved = d.inputs.clone();
    d.inputs[1].items = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::new(0.0, 0.0, 0.0) }];
    d.inputs[2].items = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::new(40.0, 30.0, 20.0) }];
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["axes"], json!([false, true, false]));
    d.inputs = saved;
    // All three ticked: faces as picked align as before.
    d.extra.insert("from_snap".into(), json!("picked"));
    d.extra.insert("to_snap".into(), json!("picked"));
    if let Kind::Align { axes, .. } = &mut d.kind {
        *axes = [true; 3];
    }
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert!(p.get("axes").is_none() && p["from_face"].is_array(), "{p}");
}

/// The Align dialog takes a plane (viewport or browser click) and the origin plane stays a plane
/// in the command, so the bodies follow it when it moves.
#[test]
fn align_accepts_a_plane_click() {
    let mut app = boxed();
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![face(&app, Vec3::new(20.0, 15.0, 0.0))];
    d.extra.insert("from_snap".into(), json!("picked"));
    let plane = crate::viewport::Hit::Plane { name: "XZ".into(), point: Vec3::ZERO, feature: None };
    d.active = 2;
    let sel = d.candidate(&app.session, &plane);
    assert_eq!(sel, Some(Sel::Plane { name: "XZ".into(), feature: None }), "the To input takes a plane");
    d.pick(&app.session, sel.unwrap());
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["to_plane"], json!("XZ"));
    assert!(p.get("to").is_none() && p["from_face"].is_array());
    // The origin point is a From/To too.
    let origin = crate::viewport::Hit::Vertex { body: String::new(), point: Vec3::ZERO };
    let sel = d.candidate(&app.session, &origin);
    assert!(sel.is_some(), "the To input takes the origin point");
    d.inputs[2].items.clear();
    d.pick(&app.session, sel.unwrap());
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["to"], json!("origin"));
}

/// Align face onto face with To Snap "Onto Plane": the To face goes in as the plane it lies in,
/// so the moved face comes onto it along its normal only, without sliding across to the picked
/// point (As Picked brings the picked points together).
#[test]
fn align_onto_a_faces_plane_moves_along_its_normal_only() {
    let mut app = boxed();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [100, 50, 0], "body_name": "Pad"})).unwrap();
    let pad_bottom = {
        let st = app.session.model.state();
        let b = st.body("Pad").unwrap();
        let f = b.body.faces(0.01).unwrap().into_iter().find(|f| f.centroid.dist(Vec3::new(105.0, 55.0, 0.0)) < 1e-6).unwrap();
        Sel::Face { body: "Pad".into(), index: f.index, point: Vec3::new(105.0, 55.0, 0.0) }
    };
    let mut d = start(&mut app, vec![], "solid.align");
    d.inputs[0].items = vec![Sel::Body { name: "Pad".into() }];
    d.inputs[1].items = vec![pad_bottom];
    d.inputs[2].items = vec![face(&app, Vec3::new(20.0, 15.0, 20.0))];
    d.extra.insert("from_snap".into(), json!("picked"));
    d.extra.insert("to_snap".into(), json!("plane"));
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!(p["to_plane"], json!({"origin": [20.0, 15.0, 20.0], "normal": [0.0, 0.0, 1.0]}), "{p}");
    assert!(p.get("to_face").is_none() && p["from_face"].is_array(), "{p}");
    let id = apply(&mut app, &d);
    assert!(app.session.model.result(id).is_some_and(|r| r.error.is_none()));
    // Lifted onto the top face's plane, where it was in x and y.
    let b = app.session.model.state().body("Pad").unwrap().mesh().bounds();
    assert!(b.min.dist(Vec3::new(100.0, 50.0, 20.0)) < 1e-6 && b.max.dist(Vec3::new(110.0, 60.0, 25.0)) < 1e-6, "{b:?}");
    // Only a planar face or a plane is a plane to move onto: an edge is refused, not moved to.
    d.inputs[2].items = vec![edge(&app, Vec3::new(20.0, 0.0, 20.0))];
    let refused = apply_commands(&app, &d).expect_err("an edge is not a plane");
    assert!(refused.contains("Onto Plane takes a planar face or a plane"), "{refused}");
}

#[test]
fn align_components_input_picks_occurrence_from_viewport_body_and_skips_root_body() {
    let mut app = app_with(json!([]));
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "RootBody"})).unwrap();
    let comp = app.run("component.create", json!({"name": "Extrusion", "grounded": false})).unwrap()["component"].as_u64().unwrap();
    app.run("solid.box", json!({"length": 10, "width": 10, "height": 40, "corner": [20, 0, 0], "body_name": "Beam"})).unwrap();
    app.run("component.activate", json!({"component": "root"})).unwrap();
    let second = app.run("occurrence.copy", json!({"component": comp, "translate": [30, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();

    let mut d = start(&mut app, vec![], "solid.align");
    d.kind = Kind::Align { flip: false, components: true, axes: [true; 3], angle: String::new() };
    d.inputs[0].label = "Components";
    d.active = 0;

    // Root-component bodies are not components.
    let root_hit = crate::viewport::Hit::Face { body: "RootBody".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) };
    assert_eq!(d.candidate(&app.session, &root_hit), None);

    // Clicking the second instance's body picks its exact occurrence path.
    let inst_hit = crate::viewport::Hit::Face { body: "Beam (Extrusion:2)".into(), index: 0, point: Vec3::new(55.0, 5.0, 20.0) };
    let cand = d.candidate(&app.session, &inst_hit);
    assert_eq!(cand, Some(Sel::Occurrence { path: vec![second] }));
    d.pick(&app.session, cand.unwrap());
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![second] }]);
}

#[test]
fn surface_dialogs_make_their_commands() {
    // A planar patch of a sketch's rectangle, then thickened; Edit Feature brings both back.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [30, 20]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let sk = app.session.doc.features.last().unwrap().id;
    let mut d = start(&mut app, vec![], "surface.patch");
    d.inputs[0].items = vec![Sel::Profile { sketch: sk, index: 0 }];
    let patch = {
        for (id, p) in apply_commands(&app, &d).unwrap() {
            app.session.execute(&id, &p).unwrap();
        }
        app.session.doc.features.last().unwrap().id
    };
    let surf = app.session.model.state().bodies.last().unwrap().name.clone();
    assert!(matches!(crate::dialogs::for_feature(&app, patch, None).unwrap().kind, Kind::Surface(_)));
    app.dialog = None;
    let mut d = start(&mut app, vec![], "surface.thicken");
    d.inputs[0].items = vec![Sel::Body { name: surf }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.thicken");
    app.session.execute(&id, &p).unwrap();
    let v = app.session.model.state().bodies.iter().map(|b| b.mesh().measure().volume).fold(0.0, f64::max);
    assert!((v - 30.0 * 20.0 * 2.0).abs() < 1.0, "{v}");
}

#[test]
fn fair_surface_dialog_defaults_picks_and_edit_values() {
    use solidcraft_engine::doc::{BodyName, FeatureKind, IDENTITY};
    let mut app = app_with(json!([]));
    let mut d = start(&mut app, vec![Sel::Body { name: "Sheet".into() }], "surface.fair");
    assert_eq!(d.inputs.len(), 1);
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES | crate::selection::FACES);
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.fair");
    assert_eq!(p, json!({"body":"Sheet", "faces":[], "strength":1.0, "iterations":1, "keep_edges":true}));
    d.inputs[0].items = vec![Sel::Face { body: "Sheet".into(), index: 0, point: Vec3::new(1.0, 2.0, 3.0) }];
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["faces"], json!([[1.0, 2.0, 3.0]]));
    d.inputs[0].items.push(Sel::Body { name: "Other".into() });
    assert!(apply_commands(&app, &d).is_err());
    d.inputs[0].items.clear();
    assert!(apply_commands(&app, &d).is_err());

    let feature = FeatureKind::SurfaceFair {
        body: BodyName::from("Sheet"),
        faces: vec![],
        strength: 0.4,
        iterations: 7,
        keep_edges: false,
        tolerance: "0.2 mm".into(),
    };
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &IDENTITY, &[]).unwrap();
    let cmds = if let Kind::Surface(k) = kind {
        crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap()
    } else {
        panic!("expected a surface dialog")
    };
    assert_eq!(cmds[0].1, json!({"body":"Sheet", "faces":[], "strength":0.4, "iterations":7, "keep_edges":false, "tolerance":"0.2 mm"}));
}

/// Edit Feature on an Unstitch that opens edges (#34051) whose body is not there to pick them on:
/// the dialog keeps them and sends them back as they were, beside the body. Another body picked,
/// or faces picked instead, leaves them behind: they were picked on that body, and Unstitch takes
/// faces or edges.
#[test]
fn unstitch_edges_survive_edit_feature() {
    use solidcraft_engine::doc::{BodyName, FeatureKind, IDENTITY, Position};
    let app = app_with(json!([]));
    let feature = FeatureKind::Unstitch { body: BodyName::from("Sheet"), faces: vec![], edges: vec![Position(Vec3::new(0.0, 0.0, 10.0))] };
    let (kind, mut inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &IDENTITY, &[]).unwrap();
    let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
    let cmds = crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap();
    assert_eq!(cmds[0].0, "surface.unstitch");
    assert_eq!(cmds[0].1, json!({"body": "Sheet", "faces": [], "edges": [[0.0, 0.0, 10.0]]}));
    inputs[0].items = vec![Sel::Face { body: "Sheet".into(), index: 0, point: Vec3::new(1.0, 2.0, 3.0) }];
    assert_eq!(crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap()[0].1, json!({"body": "Sheet", "faces": [[1.0, 2.0, 3.0]]}));
    inputs[0].items = vec![Sel::Body { name: "Other".into() }];
    assert_eq!(crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap()[0].1, json!({"body": "Other", "faces": []}));
}

/// A saved edge that an earlier edit took off its body is not shown as the edge nearest to where it
/// was: the body stands in the box, and OK sends every saved point back for the engine to judge.
#[test]
fn unstitch_never_shows_another_edge_for_a_saved_one_that_is_gone() {
    use solidcraft_engine::doc::{BodyName, FeatureKind, IDENTITY, Position};
    let app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "S"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 20]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.extrude", "params": {"sketch": "S", "distance": 20, "body_name": "Tube"}}
    ]));
    let reopened = |edges: &[Vec3]| {
        let feature = FeatureKind::Unstitch { body: BodyName::from("Tube"), faces: vec![], edges: edges.iter().map(|p| Position(*p)).collect() };
        let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &IDENTITY, &[]).unwrap();
        let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
        let sent = crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap().remove(0).1;
        (inputs[0].items.clone(), sent)
    };
    // The tube's upright edge at (0, 0), and a point in its middle, 10 mm from its walls.
    let (there, gone) = (Vec3::new(0.0, 0.0, 10.0), Vec3::new(10.0, 10.0, 10.0));
    let (shown, _) = reopened(&[there]);
    assert!(matches!(shown.as_slice(), [Sel::Edge { point, .. }] if point.dist(there) < 1e-9), "{shown:?}");
    let (shown, sent) = reopened(&[there, gone]);
    assert_eq!(shown, vec![Sel::Body { name: "Tube".into() }]);
    assert_eq!(sent, json!({"body": "Tube", "faces": [], "edges": [[0.0, 0.0, 10.0], [10.0, 10.0, 10.0]]}));
}

/// The same in a part moved by (20, 30, 40) (#34051): the tube's edge at (0, 0) in the part is
/// picked where it is shown, (20, 30, 50); Edit Feature sends it back there, and OK leaves the
/// feature as it was. With the part dragged 5 further along x and the drag not captured yet, it
/// is shown, and sent back, at (25, 30, 50), and OK still leaves the feature as it was.
#[test]
fn unstitch_edges_survive_edit_feature_in_a_moved_part() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40],"axis":[0,0,1],"angle":"0 deg"}},
        {"command":"sketch.create","params":{"plane":"XY","name":"S"}},
        {"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[20,20]}},
        {"command":"sketch.finish","params":{}},
        {"command":"surface.extrude","params":{"sketch":"S","distance":20,"body_name":"W"}},
        {"command":"surface.unstitch","params":{"body":"W","edges":[[20,30,50]]}}
    ]));
    let feature = app.session.doc.features.last().unwrap().clone();
    assert!(matches!(&feature.kind, solidcraft_engine::doc::FeatureKind::Unstitch { edges, .. } if edges.len() == 1));
    let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Edge { body, .. }] if body == "W"), "the edge is back in the box: {:?}", d.inputs[0].items);
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((command.as_str(), &params["command"]), ("timeline.redefine", &json!("surface.unstitch")), "{params}");
    let p = &params["params"];
    let shown: Vec<f64> = p["edges"][0].as_array().unwrap_or_else(|| panic!("{params}")).iter().filter_map(serde_json::Value::as_f64).collect();
    assert!(shown.len() == 3 && shown.iter().zip([20.0, 30.0, 50.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{params}");
    assert!(p.get("edges_body").is_none(), "{params}");
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind);

    let part = app.session.doc.find_component("Part").unwrap();
    let occurrence = app.session.doc.occurrence_of(part).unwrap();
    let (id, mut dragged) = (occurrence.id, occurrence.transform);
    dragged[3][0] += 5.0;
    app.session.pending_moves.insert(id, dragged);
    let d = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    let shown: Vec<f64> =
        params["params"]["edges"][0].as_array().unwrap_or_else(|| panic!("{params}")).iter().filter_map(serde_json::Value::as_f64).collect();
    assert!(shown.len() == 3 && shown.iter().zip([25.0, 30.0, 50.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{params}");
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
}

/// Unstitch takes edges too: a square tube opened along one of its upright edges stays one body.
/// The body picked beside the edge changes nothing. A face with an edge, or an edge of another
/// body, is refused. An edit shows the edge again, takes a second one, and faces in their place.
#[test]
fn unstitch_dialog_opens_picked_edges_and_refuses_faces_with_them() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "S"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 20]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.extrude", "params": {"sketch": "S", "distance": 20, "body_name": "Tube"}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Box"}}
    ]));
    let edge = |x: f64, y: f64, body: &str| Sel::Edge { body: body.into(), index: 0, point: Vec3::new(x, y, 10.0) };
    let mut d = start(&mut app, vec![], "surface.unstitch");
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES | crate::selection::FACES | crate::selection::EDGES);
    let sent = json!({"body": "Tube", "faces": [], "edges": [[0.0, 0.0, 10.0]]});
    for picks in [vec![edge(0.0, 0.0, "Tube")], vec![Sel::Body { name: "Tube".into() }, edge(0.0, 0.0, "Tube")]] {
        d.inputs[0].items = picks;
        assert_eq!(apply_commands(&app, &d).unwrap(), vec![("surface.unstitch".to_string(), sent.clone())]);
    }
    let face = Sel::Face { body: "Tube".into(), index: 0, point: Vec3::new(10.0, 0.0, 10.0) };
    d.inputs[0].items = vec![edge(0.0, 0.0, "Tube"), face.clone()];
    assert_eq!(apply_commands(&app, &d).unwrap_err(), tr!(app, "ui.unstitch_faces_or_edges"));
    for other in [edge(50.0, 0.0, "Box"), Sel::Body { name: "Box".into() }] {
        d.inputs[0].items = vec![edge(0.0, 0.0, "Tube"), other];
        assert_eq!(apply_commands(&app, &d).unwrap_err(), "pick edges of one body");
    }
    let bodies = app.session.model.state().bodies.len();
    app.session.execute("surface.unstitch", &sent).unwrap();
    assert_eq!(app.session.model.state().bodies.len(), bodies, "the tube stays one body");

    let feature = app.session.doc.features.last().unwrap().clone();
    let mut back = crate::dialogs::for_feature(&app, feature.id, None).unwrap();
    assert!(matches!(back.inputs[0].items.as_slice(), [Sel::Edge { .. }]), "{:?}", back.inputs[0].items);
    let (command, params) = apply_commands(&app, &back).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(feature.id).unwrap().kind, feature.kind, "OK without a change");
    back.inputs[0].items.push(edge(20.0, 20.0, "Tube"));
    let (_, params) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!(params["params"]["edges"], json!([[0.0, 0.0, 10.0], [20.0, 20.0, 10.0]]), "{params}");
    back.inputs[0].items = vec![face];
    let (_, params) = apply_commands(&app, &back).unwrap().remove(0);
    assert!(params["params"].get("edges").is_none(), "faces instead: {params}");
    assert_eq!(params["params"]["faces"], json!([[10.0, 0.0, 10.0]]), "{params}");
}

#[test]
fn match_surface_dialog_defaults_picks_and_edit_values() {
    use solidcraft_engine::doc::kernel::Continuity;
    use solidcraft_engine::doc::{BodyName, FeatureKind, IDENTITY, Position};
    let mut app = app_with(json!([{"command":"solid.box", "params":{"length":10,"width":10,"height":10,"body_name":"Target"}}]));
    let mut d = start(&mut app, vec![Sel::Body { name: "Sheet".into() }], "surface.match");
    assert_eq!(d.inputs.len(), 3);
    assert_eq!(d.inputs[0].accept, crate::selection::BODIES | crate::selection::FACES);
    assert_eq!(d.inputs[1].accept, crate::selection::BODIES | crate::selection::FACES);
    assert_eq!(d.inputs[2].accept, crate::selection::EDGES);
    assert!(apply_commands(&app, &d).is_err());
    d.inputs[1].items = vec![Sel::Body { name: "Target".into() }];
    assert!(apply_commands(&app, &d).is_err());
    let point = Vec3::new(5.0, 0.0, 0.0);
    d.inputs[2].items = vec![crate::dialogs::edge_sel(&app.session, point).unwrap()];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.match");
    assert_eq!(p, json!({"body":"Sheet", "faces":[], "target":"Target", "edges":[[5.0,0.0,0.0]], "order":"g2"}));
    d.inputs[0].items = vec![Sel::Face { body: "Sheet".into(), index: 0, point: Vec3::new(1.0, 2.0, 3.0) }];
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["faces"], json!([[1.0, 2.0, 3.0]]));
    d.inputs[1].items = vec![Sel::Face { body: "Target".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) }];
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1["target"], json!("Target"));
    d.inputs[1].items = vec![Sel::Body { name: "Other".into() }];
    assert!(apply_commands(&app, &d).is_err());

    let face = Sel::Face { body: "Sheet".into(), index: 0, point: Vec3::new(1.0, 2.0, 3.0) };
    let preselected = start(&mut app, vec![face.clone()], "surface.match");
    assert_eq!(preselected.inputs[0].items, vec![face]);
    assert!(preselected.inputs[1].items.is_empty());

    let feature = FeatureKind::SurfaceMatch {
        body: BodyName::from("Sheet"),
        faces: vec![],
        target: BodyName::from("Target"),
        edges: vec![Position(point)],
        order: Continuity::G3,
        turned_side: true,
        keep_other_faces: true,
        mirror: None,
    };
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &IDENTITY, &[]).unwrap();
    let cmds = if let Kind::Surface(k) = kind {
        crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap()
    } else {
        panic!("expected a surface dialog")
    };
    assert_eq!(cmds[0].1, json!({"body":"Sheet", "faces":[], "target":"Target", "edges":[[5.0,0.0,0.0]], "order":"g3"}));
}

/// Match Surface's Mirror Plane (#40202) needs no target: the edges can be the surface's own, or
/// another body's, which is then the target. The plane picked goes with it, and an edit brings the
/// choice and the plane back.
#[test]
fn match_surface_takes_a_mirror_plane_in_place_of_a_target() {
    use solidcraft_engine::doc::{FeatureKind, IDENTITY, MirrorSide, PlaneRef};
    let mut app = app_with(json!([{"command":"solid.box", "params":{"length":10,"width":10,"height":10,"body_name":"Target"}}]));
    let mut d = start(&mut app, vec![Sel::Body { name: "Target".into() }], "surface.match");
    d.inputs[2].items = vec![crate::dialogs::edge_sel(&app.session, Vec3::new(5.0, 0.0, 0.0)).unwrap()];
    assert!(apply_commands(&app, &d).is_err(), "a level needs the target");
    let Kind::Surface(crate::dialogs_surface::Surf::Match { mirror, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *mirror = Some(Default::default());
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p, json!({"body":"Target", "faces":[], "edges":[[5.0,0.0,0.0]], "order":"mirror"}));
    d.inputs[0].items = vec![Sel::Body { name: "Sheet".into() }];
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p, json!({"body":"Sheet", "faces":[], "target":"Target", "edges":[[5.0,0.0,0.0]], "order":"mirror"}));

    let feature = FeatureKind::SurfaceMatch {
        body: "Target".into(),
        faces: vec![],
        target: "Target".into(),
        edges: vec![solidcraft_engine::doc::Position(Vec3::new(5.0, 0.0, 0.0))],
        order: solidcraft_engine::doc::kernel::Continuity::G1,
        turned_side: true,
        keep_other_faces: true,
        mirror: Some(MirrorSide { plane: Some(PlaneRef::Origin { name: "XZ".into() }) }),
    };
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &IDENTITY, &[]).unwrap();
    assert_eq!(inputs[3].items, [Sel::Plane { name: "XZ".into(), feature: None }], "{}", inputs[3].label);
    let Kind::Surface(k) = &kind else { panic!("{kind:?}") };
    let cmds = crate::dialogs_surface::commands(&app, k, &inputs, &extra).unwrap();
    assert_eq!(cmds[0].1, json!({"body":"Target", "faces":[], "edges":[[5.0,0.0,0.0]], "order":"mirror", "plane":"XZ"}));
}

/// A Fair tolerance is a length: a bare value follows the design unit on OK, like Stitch's.
#[test]
fn fair_surface_tolerance_is_a_length_in_the_design_unit() {
    let mut app = app_with(json!([]));
    app.session.execute("document.units", &json!({"units":"in"})).unwrap();
    let mut d = start(&mut app, vec![Sel::Body { name: "Sheet".into() }], "surface.fair");
    if let Kind::Surface(crate::dialogs_surface::Surf::Fair { tolerance, .. }) = &mut d.kind {
        *tolerance = "0.1".into();
    } else {
        panic!("expected the Fair dialog");
    }
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    let sent = p["tolerance"].as_str().unwrap_or_default();
    let mm = app.session.doc.eval(sent, ValueKind::Length).unwrap();
    assert!((mm - 2.54).abs() < 1e-9, "{sent} -> {mm}");
    // Refilling an edit goes through the same length fields.
    let mut k = d.kind.clone();
    assert_eq!(crate::length_input::fields(&app.session.doc, &mut k).len(), 1);
}

/// Surface Fillet's radius and Surface Chamfer's distances are lengths: a bare value follows the
/// design unit on OK, as Fair's tolerance does; the chamfer's angle is not one.
#[test]
fn surface_fillet_and_chamfer_sizes_are_lengths_in_the_design_unit() {
    use crate::dialogs_surface::Surf;
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"body_name":"A"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"B"}},
    ]));
    app.session.execute("document.units", &json!({"units":"in"})).unwrap();
    let faces = vec![
        Sel::Face { body: "A".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) },
        Sel::Face { body: "B".into(), index: 0, point: Vec3::new(20.0, 5.0, 5.0) },
    ];
    let mm = |app: &SolveApp, p: &serde_json::Value, key: &str| app.session.doc.eval(p[key].as_str().unwrap_or_default(), ValueKind::Length).unwrap();

    let mut d = start(&mut app, faces.clone(), "surface.fillet");
    let Kind::Surface(Surf::Fillet { radius, .. }) = &mut d.kind else { panic!("expected the Surface Fillet dialog") };
    *radius = "3".into();
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!((mm(&app, &p, "radius") - 76.2).abs() < 1e-9, "{p}");

    let mut d = start(&mut app, faces, "surface.chamfer");
    let Kind::Surface(Surf::Chamfer { distance, ctype, distance2, .. }) = &mut d.kind else { panic!("expected the Surface Chamfer dialog") };
    (*distance, *ctype, *distance2) = ("1".into(), 1, "2".into());
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!((mm(&app, &p, "distance") - 25.4).abs() < 1e-9, "{p}");
    assert!((mm(&app, &p, "distance2") - 50.8).abs() < 1e-9, "{p}");
    let mut k = d.kind.clone();
    assert_eq!(crate::length_input::fields(&app.session.doc, &mut k).len(), 2);
}

/// Surface Fillet and Surface Chamfer open a dialog that picks a face on each side (#24974): the
/// ribbon sent them without `a` and `b`, so they always failed. Two selected faces fill the two
/// picks, each sent as its body and point, and an edit brings both back.
#[test]
fn surface_fillet_and_chamfer_dialogs_pick_a_face_on_each_side() {
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::doc::{BodyName, ChamferReference, FaceAt, FeatureKind, FilletTrim, IDENTITY, Position};
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"body_name":"A"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"B"}},
    ]));
    let top = Sel::Face { body: "A".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) };
    let side = Sel::Face { body: "B".into(), index: 0, point: Vec3::new(20.0, 5.0, 5.0) };

    for id in ["surface.fillet", "surface.chamfer"] {
        let mut d = start(&mut app, vec![], id);
        // Surface Fillet's third input is its optional hold line (#30367).
        assert_eq!(d.inputs.len(), if id == "surface.fillet" { 3 } else { 2 }, "{id}");
        assert!(d.inputs[..2].iter().all(|i| i.accept == crate::selection::FACES && !i.multi), "{id}");
        assert!(apply_commands(&app, &d).is_err(), "{id}: no faces yet");
        d.inputs[0].items = vec![top.clone()];
        assert!(apply_commands(&app, &d).is_err(), "{id}: one face only");

        let d = start(&mut app, vec![top.clone(), side.clone()], id);
        assert_eq!((&d.inputs[0].items, &d.inputs[1].items), (&vec![top.clone()], &vec![side.clone()]), "{id}");
        let (sent, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(sent, id);
        assert_eq!(p["a"], json!({"body":"A", "point":[5.0,5.0,10.0]}), "{id}");
        assert_eq!(p["b"], json!({"body":"B", "point":[20.0,5.0,5.0]}), "{id}");
        assert!(p.get("trim").is_none(), "{id}: both is the default");
    }

    let a = FaceAt { body: BodyName::from("A"), point: Position(Vec3::new(5.0, 5.0, 10.0)) };
    let b = FaceAt { body: BodyName::from("B"), point: Position(Vec3::new(20.0, 5.0, 5.0)) };
    let edit = |feature: &FeatureKind| {
        let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, feature, 0, &IDENTITY, &[]).unwrap();
        let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
        (k.clone(), crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap().remove(0))
    };
    let fillet = FeatureKind::SurfaceFillet {
        a: a.clone(),
        b: b.clone(),
        radius: "3 mm".into(),
        trim: FilletTrim::First,
        extend: true,
        hold: None,
        section: Default::default(),
        picks_on_bodies: true,
    };
    let (k, (id, p)) = edit(&fillet);
    assert!(matches!(k, Surf::Fillet { trim: 1, extend: true, .. }));
    assert_eq!(id, "surface.fillet");
    assert_eq!(
        p,
        json!({"a":{"body":"A", "point":[5.0,5.0,10.0]}, "b":{"body":"B", "point":[20.0,5.0,5.0]}, "radius":"3 mm", "trim":"first", "extend":true})
    );
    let mut chamfer = FeatureKind::SurfaceChamfer {
        a,
        b,
        distance: "2 mm".into(),
        distance2: None,
        angle: Some("30 deg".into()),
        reference: ChamferReference::Upward,
        flip: true,
        trim: FilletTrim::None,
        extend: false,
        picks_on_bodies: true,
        up: None,
    };
    let (k, (id, p)) = edit(&chamfer);
    assert!(matches!(k, Surf::Chamfer { ctype: 2, reference: 0, flip: true, trim: 2, .. }));
    assert_eq!(id, "surface.chamfer");
    assert_eq!(
        p,
        json!({"a":{"body":"A", "point":[5.0,5.0,10.0]}, "b":{"body":"B", "point":[20.0,5.0,5.0]},
               "distance":"2 mm", "angle":"30 deg", "flip":true, "trim":"none", "extend":false})
    );
    // The surface the first distance is along comes back, and is sent (#32436).
    for (saved, index, word) in [(ChamferReference::First, 1, "first"), (ChamferReference::Second, 2, "second")] {
        if let FeatureKind::SurfaceChamfer { reference, .. } = &mut chamfer {
            *reference = saved;
        }
        let (k, (_, p)) = edit(&chamfer);
        assert!(matches!(k, Surf::Chamfer { reference, .. } if reference == index), "{k:?}");
        assert_eq!(p["reference"], json!(word));
    }
    // With one distance both sides are alike: none is sent.
    if let FeatureKind::SurfaceChamfer { angle, .. } = &mut chamfer {
        *angle = None;
    }
    let (k, (_, p)) = edit(&chamfer);
    assert!(matches!(k, Surf::Chamfer { ctype: 0, reference: 2, .. }) && p.get("reference").is_none(), "{k:?}: {p}");
}

/// #30367: Surface Fillet's hold line is picked in its dialog as sketch curves, sent as
/// `hold: {sketch, curves}` beside the two faces, and comes back into the same input when the
/// feature is edited. With no curves picked nothing is sent for it.
#[test]
fn surface_fillet_dialog_picks_a_hold_line() {
    use solidcraft_engine::doc::{BodyName, FaceAt, FeatureKind, FilletTrim, IDENTITY, Position, SweepRail};
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"body_name":"A"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[20,0,0],"body_name":"B"}},
    ]));
    let sketch = app.run("sketch.create", json!({"plane":"XY","name":"Hold"})).unwrap()["sketch"].as_u64().unwrap();
    let curve = app.run("sketch.line", json!({"points":[[0, 3], [10, 3]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    app.run("sketch.finish", json!({})).unwrap();
    let top = Sel::Face { body: "A".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) };
    let side = Sel::Face { body: "B".into(), index: 0, point: Vec3::new(20.0, 5.0, 5.0) };

    let mut d = start(&mut app, vec![top.clone(), side.clone()], "surface.fillet");
    let hold = &d.inputs[2];
    assert!(hold.accept == crate::selection::CURVES && hold.multi);
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(p.get("hold").is_none(), "no hold line picked: {p}");
    d.inputs[2].items = vec![crate::selection::curve_pick(&curve, sketch, None)];
    let (sent, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(sent, "surface.fillet");
    assert_eq!(p["hold"], json!({"sketch": sketch, "curves": [curve]}), "{p}");

    // Radius and Type are hidden beside a hold line: a radius that is no length is not sent, nor is
    // a type. With no line both are shown, and what was typed is sent for the command to judge.
    let line = std::mem::take(&mut d.inputs[2].items);
    for (typed, beside_a_line) in [("", None), ("foo", None), ("30 deg", None), ("3 mm", Some("3 mm"))] {
        let Kind::Surface(crate::dialogs_surface::Surf::Fillet { radius, ftype, .. }) = &mut d.kind else { panic!("expected Surface Fillet") };
        *radius = typed.into();
        *ftype = 1;
        d.inputs[2].items = line.clone();
        let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(p.get("radius").and_then(|r| r.as_str()), beside_a_line, "{typed:?}: {p}");
        assert!(p.get("type").is_none(), "{typed:?}: {p}");
        d.inputs[2].items.clear();
        let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!(p["radius"], json!(typed), "{p}");
        assert_eq!(p["type"], json!("chord"), "{typed:?}: {p}");
    }

    let saved: SweepRail = serde_json::from_value(json!({"sketch": sketch, "curves": [curve]})).unwrap();
    let a = FaceAt { body: BodyName::from("A"), point: Position(Vec3::new(5.0, 5.0, 10.0)) };
    let b = FaceAt { body: BodyName::from("B"), point: Position(Vec3::new(20.0, 5.0, 5.0)) };
    let fillet = FeatureKind::SurfaceFillet {
        a,
        b,
        radius: "2 mm".into(),
        trim: FilletTrim::Both,
        extend: false,
        hold: Some(saved),
        section: Default::default(),
        picks_on_bodies: true,
    };
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &fillet, 0, &IDENTITY, &[]).unwrap();
    let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
    assert_eq!(inputs[2].items, vec![crate::selection::curve_pick(&curve, sketch, None)]);
    let (_, p) = crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap().remove(0);
    assert_eq!(p["hold"], json!({"sketch": sketch, "curves": [curve]}), "{p}");
}

/// Edit Feature restores a Fair or Match pick on the body it was saved on, even when another
/// body has geometry at the same point (here the seam the two boxes share).
#[test]
fn fair_and_match_picks_reopen_on_their_saved_bodies() {
    use solidcraft_engine::doc::kernel::Continuity;
    use solidcraft_engine::doc::{BodyName, FacePick, FeatureKind, IDENTITY, Position};
    let app = app_with(json!([
        {"command":"solid.box", "params":{"corner":[0,0,0],"length":10,"width":10,"height":10,"body_name":"Src"}},
        {"command":"solid.box", "params":{"corner":[10,0,0],"length":10,"width":10,"height":10,"body_name":"Target","operation":"new"}}
    ]));
    // The shared wall is x = 10 and the shared edge runs along it at y = 0.
    let wall = FacePick(Vec3::new(10.0, 5.0, 5.0));
    let edge = Position(Vec3::new(10.0, 0.0, 5.0));
    let fair = FeatureKind::SurfaceFair {
        body: BodyName::from("Target"),
        faces: vec![wall],
        strength: 1.0,
        iterations: 1,
        keep_edges: true,
        tolerance: String::new().into(),
    };
    let (_, inputs, _) = crate::dialogs_surface::for_feature(&app, &fair, 0, &IDENTITY, &[]).unwrap();
    assert!(matches!(inputs[0].items.as_slice(), [Sel::Face { body, .. }] if body == "Target"), "{:?}", inputs[0].items);
    let matched = FeatureKind::SurfaceMatch {
        body: BodyName::from("Target"),
        faces: vec![wall],
        target: BodyName::from("Target"),
        edges: vec![edge],
        order: Continuity::G2,
        turned_side: true,
        keep_other_faces: true,
        mirror: None,
    };
    let (_, inputs, _) = crate::dialogs_surface::for_feature(&app, &matched, 0, &IDENTITY, &[]).unwrap();
    assert!(matches!(inputs[0].items.as_slice(), [Sel::Face { body, .. }] if body == "Target"), "{:?}", inputs[0].items);
    assert!(matches!(inputs[2].items.as_slice(), [Sel::Edge { body, .. }] if body == "Target"), "{:?}", inputs[2].items);
}

#[test]
fn surface_extrude_dialog_takes_profiles_and_curves() {
    // A rectangle and a free line in one sketch: the dialog sends both (the profile's walls
    // and the line's wall) as one surface extrude, and Edit Feature brings the picks back.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [30, 20]}},
        {"command": "sketch.line", "params": {"points": [[40, 0], [50, 0]], "ids": ["free"]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let sk = app.session.doc.features.last().unwrap().id;
    let mut d = start(&mut app, vec![], "surface.extrude");
    d.inputs[0].items = vec![Sel::Profile { sketch: sk, index: 0 }, Sel::SketchCurve { id: "free".into(), sketch: None }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.extrude");
    assert_eq!(p["curves"], json!(["free"]), "{p}");
    assert_eq!(p["profiles"], json!([0]), "{p}");
    app.session.execute(&id, &p).unwrap();
    let st = app.session.model.state();
    let sheet = st.bodies.last().unwrap();
    assert!(sheet.body.is_surface() && sheet.body.face_count() == 5);
    let area = sheet.mesh().measure().area;
    assert!((area - (100.0 + 10.0) * 10.0).abs() < 1e-6, "{area}");
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(back.kind, Kind::Surface(_)));
    assert_eq!(back.inputs[0].items.len(), 2);
}

#[test]
fn unstitch_and_reverse_normal_dialogs_take_a_body_or_faces() {
    // A whole box picked: Unstitch sends the body alone; two of its faces: their points.
    let mut app = app_with(json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}}]));
    let mut d = start(&mut app, vec![], "surface.unstitch");
    d.inputs[0].items = vec![Sel::Body { name: "Box".into() }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["body"], &p["faces"]), ("surface.unstitch", &json!("Box"), &json!([])), "{p}");
    let top = Vec3::new(5.0, 5.0, 10.0);
    d.inputs[0].items = vec![Sel::Face { body: "Box".into(), index: 0, point: top }];
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["faces"], json!([[5.0, 5.0, 10.0]]), "{p}");
    app.session.execute("surface.unstitch", &p).unwrap();
    assert_eq!(app.session.model.state().bodies.len(), 2);
    let fid = app.session.doc.features.last().unwrap().id;
    assert!(matches!(crate::dialogs::for_feature(&app, fid, None).unwrap().kind, Kind::Surface(_)));
    app.dialog = None;
    let sheet = app.session.model.state().bodies.last().unwrap().name.clone();
    let mut d = start(&mut app, vec![], "surface.reverse_normal");
    d.inputs[0].items = vec![Sel::Body { name: sheet.clone() }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["body"]), ("surface.reverse_normal", &json!(sheet)), "{p}");
    app.session.execute(&id, &p).unwrap();
}

#[test]
fn surface_revolve_dialog_takes_curves_and_an_axis() {
    // A line beside the sketch's y axis, turned a quarter round: a quarter cylinder. Edit
    // Feature brings back the curve and the axis.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[3, 0], [3, 4]], "ids": ["side"]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let mut d = start(&mut app, vec![], "surface.revolve");
    d.inputs[0].items = vec![Sel::SketchCurve { id: "side".into(), sketch: None }];
    assert!(apply_commands(&app, &d).is_err(), "no axis yet");
    d.inputs[1].items = vec![Sel::Axis { name: "y".into(), feature: None }];
    if let Kind::Surface(crate::dialogs_surface::Surf::Revolve { angle, .. }) = &mut d.kind {
        *angle = "90 deg".into();
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["axis"], &p["curves"]), ("surface.revolve", &json!("y"), &json!(["side"])), "{p}");
    app.session.execute(&id, &p).unwrap();
    let area = app.session.model.state().bodies.last().unwrap().mesh().measure().area;
    let want = std::f64::consts::FRAC_PI_2 * 3.0 * 4.0;
    assert!((area - want).abs() < want * 2e-3, "{area} vs {want}");
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    // Editing brings the curves back from the sketch the feature is built on.
    assert_eq!(back.inputs[0].items, vec![Sel::SketchCurve { id: "side".into(), sketch: Some(1) }]);
    assert_eq!(back.inputs[1].items, vec![Sel::Axis { name: "y".into(), feature: None }]);
}

#[test]
fn surface_sweep_dialog_takes_curves_and_a_path() {
    // A line along y carried 5 up a line in the XZ plane: a 10 × 5 sheet. Edit Feature brings
    // back the curve and the path.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [0, 10]], "ids": ["l"]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": "XZ"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [0, 5]], "ids": ["up"]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let mut d = start(&mut app, vec![], "surface.sweep");
    d.inputs[0].items = vec![Sel::SketchCurve { id: "l".into(), sketch: None }];
    assert!(apply_commands(&app, &d).is_err(), "no path yet");
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["path"], &p["curves"]), ("surface.sweep", &json!(["up"]), &json!(["l"])), "{p}");
    assert_ne!(p["path_sketch"], p["sketch"], "{p}");
    app.session.execute(&id, &p).unwrap();
    let area = app.session.model.state().bodies.last().unwrap().mesh().measure().area;
    assert!((area - 50.0).abs() < 1e-6, "{area}");
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert_eq!(back.inputs[0].items, vec![Sel::SketchCurve { id: "l".into(), sketch: Some(1) }]);
    assert_eq!(back.inputs[1].items, vec![Sel::SketchCurve { id: "up".into(), sketch: Some(2) }]);
}

#[test]
fn profile_picks_keep_multiple_sketches_only_for_lofts() {
    let mut app = app_with(json!([
        {"command":"sketch.create","params":{"plane":"XY"}},
        {"command":"sketch.circle.center","params":{"center":[0,0],"radius":10}},
        {"command":"sketch.finish","params":{}},
        {"command":"sketch.create","params":{"plane":{"origin":[0,0,25],"x_dir":[1,0,0],"y_dir":[0,1,0]}}},
        {"command":"sketch.circle.center","params":{"center":[0,0],"radius":10}},
        {"command":"sketch.finish","params":{}}
    ]));
    let first = Sel::Profile { sketch: app.session.doc.features[0].id, index: 0 };
    let second = Sel::Profile { sketch: app.session.doc.features[1].id, index: 0 };
    for command in ["solid.loft", "surface.loft", "solid.extrude", "surface.extrude", "solid.revolve", "surface.revolve"] {
        let mut d = start(&mut app, vec![], command);
        d.pick(&app.session, first.clone());
        d.pick(&app.session, second.clone());
        if command.ends_with("loft") {
            assert_eq!(d.inputs[0].items, vec![first.clone(), second.clone()], "{command}");
            d.pick(&app.session, first.clone());
            assert_eq!(d.inputs[0].items, vec![second.clone()], "a second click removes only the picked section");
            d.pick(&app.session, first.clone());
            assert_eq!(d.inputs[0].items, vec![second.clone(), first.clone()], "sections retain their new pick order");
        } else {
            assert_eq!(d.inputs[0].items, vec![second.clone()], "{command} still takes profiles from one sketch");
        }
    }
}

#[test]
fn surface_loft_keeps_sections_picked_in_different_sketches() {
    let mut h = crate::scenario::Harness::new();
    let mut sketches = Vec::new();
    for z in [0, 25] {
        let sk = h.app.run("sketch.create", json!({"plane":{"origin":[0,0,z],"x_dir":[1,0,0],"y_dir":[0,1,0]}})).unwrap()["sketch"].as_u64().unwrap();
        sketches.push(sk);
        h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":10})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.set_origin_shown(false);
    h.call("ui.camera", json!({"target":[0,0,12.5],"yaw":-0.6,"pitch":0.5,"distance":100}));
    h.step(&json!({"start":"surface.loft"})).unwrap();
    h.step(&json!({"click":{"world":[0,0,0]}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Profile { sketch: sketches[0], index: 0 }]);
    h.step(&json!({"click":{"world":[0,0,25]}})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let picks = vec![Sel::Profile { sketch: sketches[0], index: 0 }, Sel::Profile { sketch: sketches[1], index: 0 }];
    assert_eq!(d.inputs[0].items, picks, "the second sketch must not replace the first loft section (#6400)");
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].0, "surface.loft");
    assert_eq!(commands[0].1["sections"], json!([{"sketch":sketches[0],"profiles":[0]}, {"sketch":sketches[1],"profiles":[0]}]));
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let state = h.app.session.model.state();
    let body = state.bodies.last().unwrap();
    assert!(body.body.is_surface());
    let area = body.mesh().measure().area;
    assert!((area - 2.0 * std::f64::consts::PI * 10.0 * 25.0).abs() < 1.0, "{area}");
    let feature = h.app.session.doc.features.last().unwrap().id;
    let reopened = crate::dialogs::for_feature(&h.app, feature, None).unwrap();
    assert_eq!(reopened.inputs[0].items, picks, "Edit Feature keeps both sections in pick order");
}

#[test]
fn surface_loft_dialog_makes_a_section_per_sketch() {
    // A line in each of two sketches 5 apart: two sections, a 10 × 5 strip; Edit Feature brings
    // the curves back.
    let mut app = app_with(json!([
        {"command": "construct.plane.offset", "params": {"base": "XY", "offset": 5, "name": "Mid"}},
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "ids": ["a"]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": "Mid"}},
        {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "ids": ["b"]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let mut d = start(&mut app, vec![], "surface.loft");
    d.inputs[0].items = vec![Sel::SketchCurve { id: "a".into(), sketch: None }];
    assert!(apply_commands(&app, &d).is_err(), "one section");
    d.inputs[0].items.push(Sel::SketchCurve { id: "b".into(), sketch: None });
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.loft");
    assert_eq!(p["sections"].as_array().map(Vec::len), Some(2), "{p}");
    assert_eq!((&p["sections"][0]["curves"], &p["sections"][1]["curves"]), (&json!(["a"]), &json!(["b"])), "{p}");
    app.session.execute(&id, &p).unwrap();
    let area = app.session.model.state().bodies.last().unwrap().mesh().measure().area;
    assert!((area - 50.0).abs() < 1e-6, "{area}");
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert_eq!(
        back.inputs[0].items,
        vec![Sel::SketchCurve { id: "a".into(), sketch: Some(2) }, Sel::SketchCurve { id: "b".into(), sketch: Some(3) }]
    );
}

#[test]
fn ruled_surface_dialog_takes_edges_a_face_and_a_direction() {
    // A box top's front and right edges, ruled across the top 2 mm with round corners: two
    // 10 × 2 strips and a quarter disc between them. Edit Feature brings it back; along a
    // direction it needs one, and keeps the one it was made with.
    let mut app = app_with(json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}}]));
    let mut d = start(&mut app, vec![], "surface.ruled");
    assert!(apply_commands(&app, &d).is_err(), "no edges yet");
    let edge = |i: usize, p: Vec3| Sel::Edge { body: "Box".into(), index: i, point: p };
    d.inputs[0].items = vec![edge(0, Vec3::new(5.0, 0.0, 10.0)), edge(1, Vec3::new(10.0, 5.0, 10.0))];
    d.inputs[1].items = vec![Sel::Face { body: "Box".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) }];
    if let Kind::Surface(crate::dialogs_surface::Surf::Ruled { distance, mode, round, .. }) = &mut d.kind {
        *distance = "2 mm".into();
        *mode = 1;
        *round = true;
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(
        (id.as_str(), &p["body"], &p["mode"], &p["corners"], &p["face"]),
        ("surface.ruled", &json!("Box"), &json!("tangent"), &json!("round"), &json!([5.0, 5.0, 10.0])),
        "{p}"
    );
    app.session.execute(&id, &p).unwrap();
    let m = app.session.model.state().bodies.last().unwrap().mesh().measure();
    let want = 40.0 + std::f64::consts::PI;
    assert!((m.area - want).abs() < want * 2e-3, "{} vs {want}", m.area); // (measured on meshes)
    let fid = app.session.doc.features.last().unwrap().id;
    let mut back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert_eq!((back.inputs[0].items.len(), back.inputs[1].items.len()), (2, 1));
    assert!(matches!(back.kind, Kind::Surface(crate::dialogs_surface::Surf::Ruled { mode: 1, round: true, .. })));
    if let Kind::Surface(crate::dialogs_surface::Surf::Ruled { mode, .. }) = &mut back.kind {
        *mode = 3;
    }
    assert!(apply_commands(&app, &back).is_err(), "a direction is needed");
    back.inputs[2].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    // Edit Feature runs the command's parameters as an edit of the feature.
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!((&p["params"]["mode"], &p["params"]["direction"]), (&json!("direction"), &json!([0.0, 0.0, 1.0])), "{p}");
}

#[test]
fn trim_dialog_accepts_a_whole_multiface_cutting_sheet() {
    let mut app = app_with(json!([
        {"command":"sketch.create","params":{"plane":"XY","name":"CutterProfile"}},
        {"command":"sketch.line","params":{"points":[[-5,3],[5,3],[15,7]],"ids":["c1","c2"]}},
        {"command":"sketch.finish","params":{}},
        {"command":"surface.extrude","params":{"sketch":"CutterProfile","curves":["c1","c2"],"start_offset":-5,"distance":10,"body_name":"Cutter"}},
        {"command":"sketch.create","params":{"plane":"XY","name":"FloorProfile"}},
        {"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[10,10]}},
        {"command":"sketch.finish","params":{}},
        {"command":"surface.patch","params":{"sketch":"FloorProfile","body_name":"Floor"}}
    ]));
    let cutter = app.session.world_state().unwrap().body("Cutter").unwrap().clone();
    assert_eq!(cutter.body.face_count(), 2);
    let mut d = start(&mut app, vec![], "surface.trim");
    assert_ne!(d.inputs[1].accept & crate::selection::BODIES, 0, "the Browser can pick the entire cutting sheet");
    d.inputs[0].items = vec![Sel::Body { name: "Floor".into() }];
    d.active = 1;
    d.pick(&app.session, Sel::Body { name: "Cutter".into() });
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "Cutter".into() }]);
    d.inputs[2].items = vec![Sel::Face { body: "Floor".into(), index: 0, point: Vec3::new(2.0, 1.0, 0.0) }];
    let (id, params) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(id, "surface.trim");
    assert_eq!(params["tool"], json!({"body":"Cutter"}));
    assert!(params.get("plane").is_none());
    d.inputs[1].items = vec![Sel::Face { body: "Cutter".into(), index: 0, point: Vec3::new(0.0, 3.0, 0.0) }];
    let face_params = apply_commands(&app, &d).unwrap().remove(0).1;
    assert!(face_params.get("plane").is_some(), "a picked planar face still uses its extended plane");
    assert!(face_params.get("tool").is_none());
    app.session.execute(&id, &params).unwrap();
    let feature = app.session.doc.features.last().unwrap().id;
    let restored = crate::dialogs::for_feature(&app, feature, None).unwrap();
    assert_eq!(restored.inputs[1].items, vec![Sel::Body { name: "Cutter".into() }]);
    let edited = apply_commands(&app, &restored).unwrap();
    assert_eq!(edited[0].1["params"]["tool"], json!({"body":"Cutter"}));
}

#[test]
fn trim_dialog_shows_why_ok_is_disabled() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.start("surface.trim");
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:trim_missing_input").is_some());
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Review captures use the existing real viewport renderer; normal regression runs need no GPU.
        if std::env::var_os("SOLIDCRAFT_REQUIRE_GPU").is_none() {
            return;
        }
        let Some(dir) = std::env::var_os("SOLIDCRAFT_SCENARIO_SHOTS").map(std::path::PathBuf::from) else { return };
        let dir = dir.join("viewport");
        std::fs::create_dir_all(&dir).unwrap();
        for (width, height) in [(1280, 720), (640, 480)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width":width,"height":height}));
            for (command, params) in [
                ("sketch.create", json!({"plane":"XY","name":"FloorProfile"})),
                ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})),
                ("sketch.finish", json!({})),
                ("surface.patch", json!({"sketch":"FloorProfile","body_name":"Floor"})),
                ("sketch.create", json!({"plane":"XY","name":"CutterProfile"})),
                ("sketch.line", json!({"points":[[-5,3],[5,3],[15,7]],"ids":["c1","c2"]})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch":"CutterProfile","curves":["c1","c2"],"start_offset":-5,"distance":10,"body_name":"Cutter"})),
            ] {
                h.app.run(command, params).unwrap();
            }
            h.app.session.selection.clear();
            h.app.run("view.fit", json!({})).unwrap();
            h.app.start("surface.trim");
            h.ctx = egui::Context::default();
            crate::fonts::setup_bundled_fonts(&h.ctx);
            solidcraft_theme::apply(&h.ctx);
            let mut gpu = crate::gpu::EguiFixture::new(&mut h.app, [width, height]).expect("review captures require the actual viewport renderer");
            let paint = |gpu: &mut crate::gpu::EguiFixture, h: &mut crate::scenario::Harness| {
                gpu.frame(&h.ctx, vec![], |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                })
            };
            for state in ["missing", "ready"] {
                if state == "ready" {
                    let dialog = h.app.dialog.as_mut().unwrap();
                    dialog.inputs[0].items = vec![Sel::Body { name: "Floor".into() }];
                    dialog.active = 1;
                    dialog.pick(&h.app.session, Sel::Body { name: "Cutter".into() });
                    dialog.inputs[2].items = vec![Sel::Face { body: "Floor".into(), index: 0, point: Vec3::new(2.0, 1.0, 0.0) }];
                }
                for _ in 0..8 {
                    paint(&mut gpu, &mut h);
                }
                if state == "ready" {
                    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
                    while std::time::Instant::now() < deadline {
                        paint(&mut gpu, &mut h);
                        if !h.app.preview.busy && (h.app.preview.active || h.app.preview.error.is_some()) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    assert!(h.app.preview.active && !h.app.preview.busy, "preview did not complete: {:?}", h.app.preview.error);
                    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
                }
                let pixels = paint(&mut gpu, &mut h);
                assert!(gpu.viewport_callbacks > 0, "the real viewport must be drawn");
                assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(f64::from(state == "ready")));
                image::RgbaImage::from_raw(width, height, pixels).unwrap().save(dir.join(format!("trim-{width}-{height}-{state}.png"))).unwrap();
            }
        }
    }
}

/// The script of the law extension tests: the square sheet 0…10 × 0…10 on XY (normal +z).
fn law_sheet_script() -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
    ]
}

/// A harness holding [`law_sheet_script`]'s sheet.
fn law_sheet() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (command, params) in law_sheet_script() {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    h
}

/// The Extend window opened on the sheet's edge through `edge`.
fn open_extend_on(h: &mut crate::scenario::Harness, edge: Vec3) {
    h.app.session.selection = vec![crate::dialogs::edge_sel(&h.app.session, edge).expect("the sheet's edge")];
    h.app.start("surface.extend");
    h.frames(2);
}

/// Picks `option` in the window's `row` dropdown, as a person does.
fn choose_in(h: &mut crate::scenario::Harness, row: &str, option: &str) {
    h.step(&json!({"click": {"handle": format!("dialog:{row}")}})).unwrap();
    h.step(&json!({"click": {"handle": format!("dialog:{row}:{option}")}})).unwrap();
    h.frames(2);
}

/// The open Extend window's own values: (distance, to object, type index, angle).
fn extend_values(h: &crate::scenario::Harness) -> (String, bool, usize, String) {
    match &h.app.dialog {
        Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { distance, to_object, mode, angle, .. }), .. }) => {
            (distance.clone(), *to_object, *mode, angle.clone())
        }
        other => panic!("the Extend window is open: {:?}", other.as_ref().map(|d| &d.kind)),
    }
}

/// Whether the open Extend window extends two faces at each other (Extent Type: Each Other).
fn extend_each_other(h: &crate::scenario::Harness) -> bool {
    matches!(&h.app.dialog, Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { each_other: true, .. }), .. }))
}

/// Sets the open Extend window's distance and angle, as typing them in their boxes does.
fn type_extend(h: &mut crate::scenario::Harness, distance: &str, angle: &str) {
    if let Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { distance: d, angle: a, .. }), .. }) = &mut h.app.dialog {
        *d = distance.into();
        *a = angle.into();
    }
    h.frames(2);
}

/// The last feature, an extension: its saved form.
fn last_extend(h: &crate::scenario::Harness) -> serde_json::Value {
    let kind = &h.app.session.doc.features.last().expect("a feature").kind;
    assert!(matches!(kind, solidcraft_engine::doc::FeatureKind::SurfaceExtend { .. }), "{kind:?}");
    serde_json::to_value(kind).unwrap()
}

/// The sheet's area and bounding box.
struct SheetMeasure {
    area: f64,
    bbox: SheetBox,
}

#[derive(Debug)]
struct SheetBox {
    min: Vec3,
    max: Vec3,
}

fn sheet_measure(h: &crate::scenario::Harness) -> SheetMeasure {
    let m = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap();
    let (lo, hi) = (m.bbox.min, m.bbox.max);
    SheetMeasure { area: m.area, bbox: SheetBox { min: Vec3::new(lo.x, lo.y, lo.z), max: Vec3::new(hi.x, hi.y, hi.z) } }
}

/// Extend's Type offers Law with its Angle (#22415). A new window starts on Continue, Natural,
/// with no Angle row; Law shows the Angle (0° by default) instead of the Continuity row and sends
/// `mode: law` with the angle, which builds
/// exactly the feature `surface.extend` builds from the same values: 5 mm at 30° off the sheet's
/// edge at x = 10, a strip 10 × 5, so 100 + 50 = 150 mm², its far edge at x = 10 + 5 cos 30° =
/// 14.330127, z = 5 sin 30° = 2.5. Editing it reopens Law at 30°; -30° turns the strip down to
/// z = -2.5; Continue (Natural) drops the angle (the plane continued to x = 15, flat). Tangent
/// sends its mode and no angle, as before. A law extension's History row has its own icon.
#[test]
fn extend_dialog_builds_a_law_extension_at_an_angle_and_reopens_it() {
    let mut h = law_sheet();
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    assert_eq!(extend_values(&h), ("10 mm".into(), false, 0, "0 deg".into()), "a new Extend starts Natural");
    assert!(crate::scenario::rect_of("dialog:row:Angle").is_none(), "no Angle row but for Law");
    assert!(crate::scenario::rect_of("dialog:row:Continuity").is_some(), "Continue shows the Continuity row");
    let sent = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    let (id, natural) = sent(&h);
    assert_eq!(id, "surface.extend");
    assert!(natural.get("mode").is_none() && natural.get("angle").is_none(), "{natural}");

    choose_in(&mut h, "Continuity", "Tangent (G1)");
    let (_, tangent) = sent(&h);
    assert_eq!(tangent["mode"], "tangent");
    assert!(tangent.get("angle").is_none(), "only a law extension takes an angle: {tangent}");

    // Perpendicular: a law strip at a right angle, Flip turning it to the other side; no Angle
    // or Continuity row.
    choose_in(&mut h, "Type", "ui.extend_perpendicular");
    assert_eq!(extend_values(&h).2, crate::dialogs_surface::EXTEND_PERPENDICULAR);
    assert!(crate::scenario::rect_of("dialog:row:Angle").is_none() && crate::scenario::rect_of("dialog:row:Continuity").is_none());
    let (_, square) = sent(&h);
    assert_eq!((&square["mode"], &square["angle"]), (&json!("law"), &json!("90 deg")), "{square}");
    if let Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { flip, .. }), .. }) = &mut h.app.dialog {
        *flip = true;
    }
    h.frames(2);
    let (_, flipped) = sent(&h);
    assert_eq!(flipped["angle"], "-90 deg", "{flipped}");

    choose_in(&mut h, "Type", "ui.angle");
    assert_eq!(extend_values(&h).2, crate::dialogs_surface::EXTEND_LAW);
    assert!(crate::scenario::rect_of("dialog:row:Angle").is_some(), "Law shows its Angle");
    assert!(crate::scenario::rect_of("dialog:row:Continuity").is_none(), "and no Continuity row");
    let (_, law) = sent(&h);
    assert_eq!((&law["mode"], &law["angle"]), (&json!("law"), &json!("0 deg")), "{law}");
    type_extend(&mut h, "5 mm", "30 deg");
    let (_, law) = sent(&h);
    assert_eq!((&law["distance"], &law["mode"], &law["angle"]), (&json!("5 mm"), &json!("law"), &json!("30 deg")), "{law}");
    assert!(law.get("up_to").is_none(), "{law}");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let m = sheet_measure(&h);
    let far_x = 10.0 + 5.0 * 30f64.to_radians().det_cos();
    assert!((m.area - 150.0).abs() < 1e-9, "{}", m.area);
    assert!((m.bbox.max.x - far_x).abs() < 1e-9 && (m.bbox.max.z - 2.5).abs() < 1e-9 && m.bbox.min.z.abs() < 1e-9, "{:?}", m.bbox);

    // The command given the same values by hand saves the same feature.
    let saved = last_extend(&h);
    let mut s = solidcraft_engine::Session::default();
    for (command, params) in law_sheet_script() {
        s.execute(command, &params).unwrap();
    }
    s.execute("surface.extend", &json!({"body":"Sheet","edges":[[10,5,0]],"distance":"5 mm","mode":"law","angle":"30 deg"})).unwrap();
    let by_command = serde_json::to_value(&s.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved, by_command);
    assert_eq!((&saved["mode"], &saved["angle"]), (&json!("law"), &json!("30 deg")));

    // Its History row has the law extension's own drawing, a real one.
    let kind = h.app.session.doc.features.last().unwrap().kind.clone();
    assert_eq!(crate::timeline::icon_of(&kind), "surface_extend_law");
    assert!(!crate::icon_svg::resolve("surface_extend_law").placeholder);

    // Editing it reopens Law at 30°, with nothing of it kept out of sight.
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let edit = |h: &mut crate::scenario::Harness| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
        h.frames(4);
    };
    edit(&mut h);
    assert_eq!(extend_values(&h), ("5 mm".into(), false, crate::dialogs_surface::EXTEND_LAW, "30 deg".into()));
    let extra = &h.app.dialog.as_ref().unwrap().extra;
    assert!(!extra.contains_key("mode") && !extra.contains_key("angle"), "{extra:?}");
    type_extend(&mut h, "5 mm", "-30 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(last_extend(&h)["angle"], "-30 deg");
    let m = sheet_measure(&h);
    assert!((m.area - 150.0).abs() < 1e-9 && (m.bbox.min.z + 2.5).abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{} {:?}", m.area, m.bbox);

    // Continue (Natural) drops the angle: the plane goes on flat to x = 15.
    edit(&mut h);
    choose_in(&mut h, "Type", "ui.extend_continue");
    assert_eq!(extend_values(&h).2, 0, "Continue starts Natural");
    assert!(crate::scenario::rect_of("dialog:row:Angle").is_none());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let saved = last_extend(&h);
    assert!(saved.get("mode").is_none() && saved.get("angle").is_none(), "{saved}");
    let m = sheet_measure(&h);
    assert!((m.area - 150.0).abs() < 1e-9 && (m.bbox.max.x - 15.0).abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{} {:?}", m.area, m.bbox);
    assert_eq!(crate::timeline::icon_of(&h.app.session.doc.features.last().unwrap().kind), "surface_extend");
}

/// Round corners and a fixed direction (#34043) that a script saved: OK on the unchanged window
/// rebuilds the same feature with either. A direction opens with Set by on Direction and no Angle
/// row; Set by Angle, 30° or 0°, takes its place. Continue drops the corners.
#[test]
fn the_extend_window_keeps_a_law_extensions_corners_and_direction() {
    let mut h = law_sheet();
    let ok = |h: &mut crate::scenario::Harness| {
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    };
    let edit = |h: &mut crate::scenario::Harness| {
        let name = h.app.session.doc.features.last().unwrap().name.clone();
        h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
        h.frames(4);
    };
    let law = |extra: serde_json::Value| {
        let mut p = json!({"body":"Sheet","edges":[[10,5,0]],"distance":"5 mm","mode":"law"});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        p
    };
    h.app.run("surface.extend", law(json!({"direction":[0.0,0.0,1.0]}))).unwrap();
    h.frames(4);
    let made = last_extend(&h);
    assert_eq!(made["direction"], json!([0.0, 0.0, 1.0]));
    edit(&mut h);
    ok(&mut h);
    assert_eq!(last_extend(&h), made);
    for angle in ["30 deg", "0 deg"] {
        edit(&mut h);
        assert!(!row_shown("Angle"), "a direction stands instead");
        choose_in(&mut h, "ui.extend_set_by", "ui.angle");
        assert!(row_shown("Angle"));
        assert_eq!(extend_values(&h).3, "0 deg", "the angle a new strip starts with");
        type_extend(&mut h, "5 mm", angle);
        ok(&mut h);
        let saved = last_extend(&h);
        assert_eq!(saved["angle"], angle);
        assert!(saved.get("direction").is_none(), "{saved}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(last_extend(&h), made);
    }
    // The unchanged OK was a step of its own: undone, then the extension, so that the edge is the
    // sheet's boundary again.
    for _ in 0..2 {
        h.app.run("edit.undo", json!({})).unwrap();
    }
    assert!((sheet_measure(&h).area - 100.0).abs() < 1e-9, "the square again: {}", sheet_measure(&h).area);

    h.app.run("surface.extend", law(json!({"corners":"round","angle":"30 deg"}))).unwrap();
    h.frames(4);
    let made = last_extend(&h);
    assert_eq!(made["corners"], "round");
    edit(&mut h);
    ok(&mut h);
    assert_eq!(last_extend(&h), made);
    edit(&mut h);
    choose_in(&mut h, "Type", "ui.extend_continue");
    ok(&mut h);
    let saved = last_extend(&h);
    assert!(saved.get("corners").is_none(), "{saved}");
}

/// An Angle strip's saved reference face (#35407) is in Measure from. OK keeps it while an
/// edge round it is picked: off a 20 mm box's top back edge from the top, unchanged, and moved to
/// the top front edge. With the bottom front edge, which it isn't beside, the face is dropped and
/// the strip built, 20 × 10 = 200 mm², where it would be refused; and so with a second strip's edge
/// that has none of the face's edges in its chain, the bottom left one beside the top back one: two
/// strips, 400 mm². With the top back and top front edges, two chains that both lie round it, it stays.
#[test]
fn the_extend_window_drops_a_reference_face_its_edges_left() {
    let (back, front) = ([10.0, 20.0, 20.0], [10.0, 0.0, 20.0]);
    for (edges, kept) in
        [(vec![], true), (vec![front], true), (vec![back, front], true), (vec![back, [0.0, 10.0, 0.0]], false), (vec![[10.0, 0.0, 0.0]], false)]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Box"})).unwrap();
        h.app
            .run(
                "surface.extend",
                json!({"body":"Box","edges":[[10,20,20]],"distance":"10 mm","mode":"law","angle":"0 deg","face":[10,10,20],"body_name":"Flange"}),
            )
            .unwrap();
        h.frames(4);
        let made = last_extend(&h);
        assert!(made.get("face").is_some(), "{made}");
        let name = h.app.session.doc.features.last().unwrap().name.clone();
        h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
        h.frames(4);
        if !edges.is_empty() {
            let on = |[x, y, z]: &[f64; 3]| crate::dialogs::edge_sel_on(&h.app.session, Some("Box"), Vec3::new(*x, *y, *z)).expect("the box's edge");
            let picks = edges.iter().map(on).collect();
            h.app.dialog.as_mut().unwrap().inputs[0].items = picks;
            h.frames(2);
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{edges:?}: {:?}", h.app.session.log);
        let saved = last_extend(&h);
        assert_eq!(saved.get("face"), kept.then_some(&made["face"]), "{edges:?}: {saved}");
        let world = h.app.session.world_state().unwrap();
        let strip = solidcraft_engine::kernel::measure(&world.body("Flange").unwrap().body).unwrap();
        assert!((strip.area - 200.0 * edges.len().max(1) as f64).abs() < 1e-9, "{edges:?}: {}", strip.area);
    }
}

/// Two faces extended at each other (#31078) show that limit in their Extend window: Extent
/// Type Each Other, no Distance field, `up_to: "each_other"` sent with no distance, and OK on the
/// unchanged window rebuilds the same feature. Choosing Distance shows its field and clears the
/// stored limit (`up_to: null`), so the distance typed is the one built. The issue's
/// sheet: the 20 × 20 square with strips off x = 20 (30°, 5 long) and y = 20 (15°, 8 long),
/// 660, each strip grown to meet the other: 660 + 25 sin 30° / (2 tan 15°) + 64 sin 15° /
/// (2 tan 30°).
#[test]
fn extend_dialog_keeps_two_faces_at_each_other() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let (a, b) = (30f64.to_radians(), 15f64.to_radians());
    let first = [20.0 + 2.5 * a.det_cos(), 20.0, 2.5 * a.det_sin()];
    let second = [20.0, 20.0 + 4.0 * b.det_cos(), 4.0 * b.det_sin()];
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
        ("surface.extend", json!({"body":"Sheet","edges":[[20,10,0]],"distance":5,"mode":"law","angle":"30 deg"})),
        ("surface.extend", json!({"body":"Sheet","edges":[[10,20,0]],"distance":8,"mode":"law","angle":"15 deg"})),
        ("surface.extend", json!({"body":"Sheet","edges":[first, second],"up_to":"each_other"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    let want = 660.0 + 25.0 * a.det_sin() / (2.0 * b.det_tan()) + 64.0 * b.det_sin() / (2.0 * a.det_tan());
    assert!((sheet_measure(&h).area - want).abs() < 1e-9, "{} vs {want}", sheet_measure(&h).area);
    let saved = last_extend(&h);
    assert_eq!(saved["up_to"], "each_other", "{saved}");

    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
    assert!(extend_each_other(&h) && !extend_values(&h).1, "the extent shows as Each Other");
    assert!(h.widget("Distance").is_none(), "Each Other has no distance to type");
    // An edit sends the feature's new params: each other, no distance.
    let (_, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert_eq!(sent["params"]["up_to"], "each_other", "{sent}");
    assert!(sent["params"].get("distance").is_none(), "{sent}");
    // Distance shows its field and drops the stored mutual limit from the feature.
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert!(!extend_each_other(&h) && !extend_values(&h).1);
    assert!(h.widget("Distance").is_some(), "Distance shows its field");
    let (_, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    assert!(sent["params"]["up_to"].is_null() && sent["params"]["distance"].is_string(), "{sent}");
    // Back to Each Other: OK leaves the feature as it was.
    choose_in(&mut h, "Extent Type", "ui.extend_each_other");
    assert!(extend_each_other(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(last_extend(&h)["up_to"], "each_other");
    assert!((sheet_measure(&h).area - want).abs() < 1e-9, "{} vs {want}", sheet_measure(&h).area);
}

/// Law up to an object (#22415): To Object with a box's bottom face at z = 2 (its plane extended)
/// at 30° stops the strip where it reaches z = 2, 4 long: 100 + 10 × 4 = 140 mm²; editing it shows
/// Law, 30° and To Object with the face.
#[test]
fn extend_dialog_takes_a_law_extension_up_to_a_face() {
    let mut h = law_sheet();
    h.app.run("solid.box", json!({"corner":[30,-5,2],"length":5,"width":20,"height":10,"body_name":"Block"})).unwrap();
    h.frames(2);
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    choose_in(&mut h, "Type", "ui.angle");
    type_extend(&mut h, "10 mm", "30 deg");
    choose_in(&mut h, "Extent Type", "ui.to_object");
    let pick = crate::dialogs::face_sel_on(&h.app.session, Some("Block"), Vec3::new(32.5, 5.0, 2.0)).expect("the box's bottom face");
    {
        let d = h.app.dialog.as_mut().unwrap();
        let active = d.active;
        d.inputs[active].items = vec![pick];
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let saved = last_extend(&h);
    assert_eq!((&saved["mode"], &saved["angle"]), (&json!("law"), &json!("30 deg")), "{saved}");
    let m = sheet_measure(&h);
    assert!((m.area - 140.0).abs() < 1e-9 && (m.bbox.max.z - 2.0).abs() < 1e-9, "{} {:?}", m.area, m.bbox);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
    let (_, to_object, mode, angle) = extend_values(&h);
    assert_eq!((to_object, mode, angle.as_str()), (true, crate::dialogs_surface::EXTEND_LAW, "30 deg"));
    let picked = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "To Object").map(|i| i.items.len());
    assert_eq!(picked, Some(1), "with the face picked");
}

/// What a law extension can't build is refused with the command's reason, shown in the window,
/// and the design stays as it was: an angle of 100°, past the right angle.
/// 30° then builds, and the reason goes.
#[test]
fn extend_dialog_shows_why_a_law_extension_is_refused_and_leaves_the_design() {
    // The reason the window shows: its own refusal of OK, else its preview's (the window draws the
    // preview's error under the form), once the preview has run.
    let reason = |h: &mut crate::scenario::Harness| -> Option<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            h.frames(2);
            let d = h.app.dialog.as_ref().expect("the window stays open");
            if let Some(e) = d.error.clone().or_else(|| h.app.preview.error.clone()) {
                return Some(e);
            }
            if std::time::Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let mut h = law_sheet();
    let before = h.app.session.doc.to_json();
    let count = h.app.session.doc.features.len();
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    choose_in(&mut h, "Type", "ui.angle");
    type_extend(&mut h, "5 mm", "100 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    let error = reason(&mut h);
    assert!(error.as_deref().is_some_and(|e| e.contains("90")), "the reason shows: {error:?}");
    assert_eq!(h.app.session.doc.features.len(), count);
    assert_eq!(h.app.session.doc.to_json(), before);

    // 30° builds: the reason goes once the preview has run again.
    type_extend(&mut h, "5 mm", "30 deg");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while (h.app.preview.busy || h.app.preview.error.is_some()) && std::time::Instant::now() < deadline {
        h.frames(2);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
}

#[test]
fn trim_dialog_takes_curves_several_keep_points_and_another_surface() {
    // Two 20 × 10 sheets crossing at x = 0 / z = 0 and a sketch line x = 3 on XY.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "F"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [-10, 0], "p1": [10, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.patch", "params": {"sketch": "F", "body_name": "Floor"}},
        {"command": "sketch.create", "params": {"plane": "YZ", "name": "W"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, -10], "p1": [10, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.patch", "params": {"sketch": "W", "body_name": "Wall"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Cut"}},
        {"command": "sketch.line", "params": {"points": [[3, -5], [3, 15]], "ids": ["c1"]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let face = |body: &str, p: [f64; 3]| Sel::Face { body: body.into(), index: 0, point: Vec3::new(p[0], p[1], p[2]) };
    let mut d = start(&mut app, vec![], "surface.trim");
    assert_eq!(d.inputs.len(), 5);
    d.inputs[0].items = vec![Sel::Body { name: "Floor".into() }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "c1".into(), sketch: None }];
    // Two places on the one face both count (a face pick would toggle the face off).
    d.inputs[2].toggle(vec![face("Floor", [1.0, 5.0, 0.0])]);
    d.inputs[2].toggle(vec![face("Floor", [-5.0, 5.0, 0.0])]);
    assert_eq!(d.inputs[2].items.len(), 2);
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["curves"]["curves"], json!(["c1"]), "{p}");
    assert_eq!(p["keep"], json!([[1.0, 5.0, 0.0], [-5.0, 5.0, 0.0]]), "{p}");
    app.session.execute(&id, &p).unwrap();
    let area = |app: &SolveApp, n: &str| app.session.world_state().unwrap().body(n).unwrap().mesh().measure().area;
    assert!((area(&app, "Floor") - 130.0).abs() < 1e-6, "{}", area(&app, "Floor"));
    app.session.execute("edit.undo", &json!({})).unwrap();
    // Mutual: the other surface replaces the tool; stitched into an L.
    d.inputs[1].items.clear();
    d.inputs[2].items = vec![face("Floor", [5.0, 5.0, 0.0])];
    d.inputs[3].items = vec![Sel::Body { name: "Wall".into() }];
    assert!(apply_commands(&app, &d).is_err(), "nothing kept of the wall yet");
    d.inputs[4].items = vec![face("Wall", [0.0, 5.0, 5.0])];
    if let Kind::Surface(crate::dialogs_surface::Surf::Trim { stitch, .. }) = &mut d.kind {
        *stitch = true;
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["with"], &p["keep_with"], &p["stitch"]), (&json!("Wall"), &json!([0.0, 5.0, 5.0]), &json!(true)), "{p}");
    assert!(p.get("extend").is_none() && p.get("plane").is_none(), "{p}");
    app.session.execute(&id, &p).unwrap();
    assert!((area(&app, "Floor") - 200.0).abs() < 1e-6 && app.session.world_state().unwrap().body("Wall").is_none());
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(
        back.kind,
        Kind::Surface(crate::dialogs_surface::Surf::Trim { stitch: true, extend: false, direction: None, face_normal: false })
    ));
    let counts: Vec<usize> = back.inputs.iter().map(|i| i.items.len()).collect();
    assert_eq!(counts, [1, 0, 1, 1, 1]);
}

/// Extend's Extent Type takes To Object (#16537): the window adds the To Object input, which
/// takes a face or a plane, and OK extends the edge up to it. Editing the feature again shows
/// To Object with the pick, and Distance replaces it.
#[test]
fn extend_dialog_goes_up_to_a_picked_face_or_plane() {
    // A flat sheet from x = 5 to x = 20 (y 0..10) on XY, and a box whose near face is at x = 30.
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"F"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[20,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch":"F","body_name":"Sheet"})).unwrap();
    h.app.run("solid.box", json!({"corner":[30,-5,-5],"length":5,"width":20,"height":10,"body_name":"Block"})).unwrap();
    h.frames(4);
    let x_span = |h: &crate::scenario::Harness| {
        let b = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox;
        (b.min.x, b.max.x)
    };
    let to_object = |h: &crate::scenario::Harness| {
        matches!(&h.app.dialog, Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { to_object: true, .. }), .. }))
    };
    let up_to = |h: &crate::scenario::Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtend { up_to, .. }) => up_to.clone(),
        _ => panic!("the last feature is an extend"),
    };
    let open = |h: &mut crate::scenario::Harness, edge: Vec3| {
        h.app.session.selection = vec![crate::dialogs::edge_sel(&h.app.session, edge).expect("the sheet's edge")];
        h.app.start("surface.extend");
        h.frames(2);
    };
    let choose = |h: &mut crate::scenario::Harness, extent: &str| {
        h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Extent Type:{extent}")}})).unwrap();
        h.frames(2);
    };

    // The edge at x = 20 up to the box's face at x = 30.
    open(&mut h, Vec3::new(20.0, 5.0, 0.0));
    assert!(!to_object(&h), "a new Extend starts with Distance");
    choose(&mut h, "ui.to_object");
    assert!(to_object(&h));
    let face = crate::dialogs::face_sel_on(&h.app.session, Some("Block"), Vec3::new(30.0, 5.0, 0.0)).expect("the box's face");
    assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "To Object needs a pick");
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.active_input().unwrap().label, "To Object", "the To Object input takes the next pick");
        let active = d.active;
        d.inputs[active].items = vec![face];
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(matches!(up_to(&h), Some(solidcraft_engine::doc::ExtendTo::Face(t)) if t.body.as_ref() == "Block"));
    let (lo, hi) = x_span(&h);
    assert!((lo - 5.0).abs() < 1e-6 && (hi - 30.0).abs() < 1e-6, "the sheet runs from 5 to 30: {lo} to {hi}");

    // Editing it shows To Object with the face; Distance (4 mm) replaces it: 20 + 4 = 24.
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
    assert!(to_object(&h), "editing shows To Object");
    let picked = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "To Object").map(|i| i.items.len());
    assert_eq!(picked, Some(1), "with the face picked");
    // A target the window can't show as a pick is kept unseen; Distance drops it, so going back
    // to To Object needs a new pick rather than bringing the old target back.
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("up_to".into(), json!({"body": "Block", "point": [30.0, 5.0, 0.0]}));
        for i in d.inputs.iter_mut().filter(|i| i.label == "To Object") {
            i.items.clear();
        }
    }
    assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_ok(), "the kept target stands in for the pick");
    choose(&mut h, "ui.distance");
    choose(&mut h, "ui.to_object");
    assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "Distance dropped the kept target");
    choose(&mut h, "ui.distance");
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert!(d.inputs.iter().all(|i| i.label != "To Object"), "Distance takes the To Object input away");
        if let Kind::Surface(crate::dialogs_surface::Surf::Extend { distance, .. }) = &mut d.kind {
            *distance = "4 mm".into();
        }
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(up_to(&h), None);
    let (_, hi) = x_span(&h);
    assert!((hi - 24.0).abs() < 1e-6, "the sheet ends at 24: {hi}");

    // The edge at x = 5 up to the YZ plane (x = 0).
    open(&mut h, Vec3::new(5.0, 5.0, 0.0));
    choose(&mut h, "ui.to_object");
    {
        let d = h.app.dialog.as_mut().unwrap();
        let active = d.active;
        d.inputs[active].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(matches!(up_to(&h), Some(solidcraft_engine::doc::ExtendTo::Plane(_))));
    let (lo, hi) = x_span(&h);
    assert!(lo.abs() < 1e-6 && (hi - 24.0).abs() < 1e-6, "the sheet runs from 0 to 24: {lo} to {hi}");

    // Without the YZ extension, the edge at x = 24 up to the whole box: its near face, at x = 30
    // (no sheet trimmed by an extension is extended up to anything yet). Editing shows the body.
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(4);
    open(&mut h, Vec3::new(24.0, 5.0, 0.0));
    choose(&mut h, "ui.to_object");
    {
        let d = h.app.dialog.as_mut().unwrap();
        let active = d.active;
        assert!(d.inputs[active].accept & crate::selection::BODIES != 0, "To Object takes a body");
        d.inputs[active].items = vec![Sel::Body { name: "Block".into() }];
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(matches!(up_to(&h), Some(solidcraft_engine::doc::ExtendTo::Body(b)) if b.as_ref() == "Block"));
    let (lo, hi) = x_span(&h);
    assert!((lo - 5.0).abs() < 1e-6 && (hi - 30.0).abs() < 1e-6, "the sheet runs from 5 to 30: {lo} to {hi}");
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
    let picked = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first().cloned());
    assert!(matches!(picked, Some(Sel::Body { name }) if name == "Block"), "editing shows the body");
}

/// Extend's Continuity row is the shared continuity picker with Natural first. Natural, the
/// default, sends no `mode`; Tangent (G1) and Curvature (G2) send theirs; an edit shows the stored
/// level; a law extension keeps its mode with no row.
#[test]
fn extend_dialog_chooses_the_continuity() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"F"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[20,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.patch", json!({"sketch":"F","body_name":"Sheet"})).unwrap();
    h.frames(4);
    // The extension's `mode` as OK sends it; an edit sends the extension inside its redefine.
    let sent = |h: &crate::scenario::Harness| {
        let (cmd, p) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        let p = if cmd == "timeline.redefine" { p["params"].clone() } else { p };
        assert!(p.get("edges").is_some(), "{cmd}: {p}");
        p.get("mode").cloned()
    };
    let choose = |h: &mut crate::scenario::Harness, option: &str| {
        h.step(&json!({"click": {"handle": "dialog:Continuity"}})).unwrap();
        h.step(&json!({"click": {"handle": format!("dialog:Continuity:{option}")}})).unwrap();
        h.frames(2);
    };
    let stored = |h: &crate::scenario::Harness| match h.app.session.doc.features.last().map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtend { mode, .. }) => *mode,
        _ => panic!("the last feature is an extend"),
    };
    h.app.session.selection = vec![crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 5.0, 0.0)).expect("the sheet's edge")];
    h.app.start("surface.extend");
    h.frames(2);
    assert_eq!(sent(&h), None, "Natural, the default, is not sent");
    choose(&mut h, "Tangent (G1)");
    assert_eq!(sent(&h), Some(json!("tangent")));
    choose(&mut h, "Curvature (G2)");
    assert_eq!(sent(&h), Some(json!("curvature")));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(stored(&h), solidcraft_engine::doc::ExtendMode::Curvature);
    // Editing shows Curvature (G2); Natural sends no mode, and the extension is natural again.
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": &name}})).unwrap();
    h.frames(4);
    assert!(matches!(&h.app.dialog, Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { mode: 2, .. }), .. })));
    assert!(!h.app.dialog.as_ref().unwrap().extra.contains_key("mode"), "the row holds the mode, not the kept values");
    choose(&mut h, "ui.extend_natural");
    assert_eq!(sent(&h), None);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(stored(&h), solidcraft_engine::doc::ExtendMode::Natural);
    // A law extension has no row; its mode is kept as stored.
    h.step(&json!({"call":"ui.editFeature","params":{"feature": &name}})).unwrap();
    h.frames(4);
    {
        let d = h.app.dialog.as_mut().unwrap();
        if let Kind::Surface(crate::dialogs_surface::Surf::Extend { mode, .. }) = &mut d.kind {
            *mode = 3;
        }
        d.extra.insert("mode".into(), json!("law"));
    }
    h.frames(2);
    assert!(crate::scenario::handle_at("dialog:Continuity").is_none(), "no Continuity row for a law extension");
    assert_eq!(sent(&h), Some(json!("law")));
}

/// What OK on the open window runs: the command's own params, whether it makes a feature or
/// changes one (`timeline.redefine` carries them inside).
fn extend_sent(h: &crate::scenario::Harness) -> serde_json::Value {
    let (command, sent) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    if command == "timeline.redefine" { sent["params"].clone() } else { sent }
}

/// Opens the last feature for editing, as a double-click on its History row does.
fn edit_last(h: &mut crate::scenario::Harness) {
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature": name}})).unwrap();
    h.frames(4);
}

fn press_ok(h: &mut crate::scenario::Harness) {
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
}

/// Whether the open window draws `row` (a labelled row or a checkbox).
fn row_shown(row: &str) -> bool {
    crate::scenario::rect_of(&format!("dialog:row:{row}")).is_some()
}

/// Every pick box of the open window is drawn by some control.
fn assert_picks_placed() {
    assert_eq!(crate::scenario::count_of("dialog:unplaced_picks"), Some(0.0), "a pick box no control drew");
}

/// A half cylinder of radius 10, 20 high, trimmed by a plane sloping from z = 15 at its two
/// straight sides (y = 0) to z = 10 at y = 10: 371.238898 mm².
fn half_cylinder_cut() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY","name":"S"})),
        ("sketch.arc.three_point", json!({"id":"a","start":[10,0],"through":[0,10],"end":[-10,0]})),
        ("sketch.finish", json!({})),
        ("surface.extrude", json!({"sketch":"S","curves":["a"],"distance":20,"body_name":"Sheet"})),
        ("surface.trim", json!({"body":"Sheet","plane":{"origin":[0,0,15],"normal":[0,0.5,1]},"keep":[0,10,1]})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    h
}

/// Back to Bounds is an Extent Type of its own: no Distance, Type, Continuity or pick box, only
/// `up_to: "bounds"` sent. The half cylinder's slanted trim is undone up to the height its sides
/// still reach: 10π × 15 = 150π mm². The Type chosen for a distance waits and comes back with it.
/// Editing opens on Back to Bounds, and OK leaves the feature exactly as it was; Distance drops it.
#[test]
fn extend_dialog_goes_back_to_the_surfaces_bounds() {
    let mut h = half_cylinder_cut();
    open_extend_on(&mut h, Vec3::new(0.0, 10.0, 10.0));
    for row in ["Extent Type", "Distance", "Type", "Continuity"] {
        assert!(row_shown(row), "a new Extend shows {row}");
    }
    choose_in(&mut h, "Type", "ui.angle");
    type_extend(&mut h, "5 mm", "30 deg");
    choose_in(&mut h, "Extent Type", "ui.extend_bounds");
    for row in ["Distance", "Type", "Continuity", "Angle", "Flip", "ui.extend_target_too"] {
        assert!(!row_shown(row), "Back to Bounds has no {row}");
    }
    assert!(h.app.dialog.as_ref().unwrap().inputs.iter().all(|i| i.label != "To Object"), "nor a pick box");
    assert_picks_placed();
    let sent = extend_sent(&h);
    assert_eq!(sent["up_to"], "bounds", "{sent}");
    for key in ["distance", "mode", "angle", "extend_target"] {
        assert!(sent.get(key).is_none(), "{key}: {sent}");
    }
    // Distance again: the Angle type and its values are as they were left.
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert_eq!(extend_values(&h), ("5 mm".into(), false, crate::dialogs_surface::EXTEND_LAW, "30 deg".into()));
    let sent = extend_sent(&h);
    assert_eq!((&sent["distance"], &sent["mode"], &sent["angle"]), (&json!("5 mm"), &json!("law"), &json!("30 deg")), "{sent}");
    assert!(sent.get("up_to").is_none(), "{sent}");

    choose_in(&mut h, "Extent Type", "ui.extend_bounds");
    press_ok(&mut h);
    let want = 150.0 * std::f64::consts::PI;
    let area = sheet_measure(&h).area;
    assert!((area - want).abs() < 1e-3 * want, "{area} vs {want}");
    let saved = last_extend(&h);
    assert_eq!(saved["up_to"], "bounds", "{saved}");

    // Edit Feature shows Back to Bounds, and OK changes nothing.
    edit_last(&mut h);
    assert!(
        matches!(&h.app.dialog, Some(Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Extend { bounds: true, .. }), .. })),
        "a saved Back to Bounds opens as one"
    );
    assert!(row_shown("Extent Type") && !row_shown("Distance") && !row_shown("Type") && !row_shown("Continuity"));
    assert_eq!(extend_sent(&h)["up_to"], "bounds");
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");

    // Distance shows its field and clears the stored bounds; To Object then needs a pick.
    edit_last(&mut h);
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert!(row_shown("Distance") && row_shown("Type") && row_shown("Continuity"));
    assert_eq!(extend_values(&h).0, "10 mm", "it starts as in a new window, not at the 0 mm saved for none");
    type_extend(&mut h, "5 mm", "0 deg");
    let sent = extend_sent(&h);
    assert!(sent["up_to"].is_null() && sent["distance"] == "5 mm", "{sent}");
    choose_in(&mut h, "Extent Type", "ui.to_object");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "the dropped bounds are no target");
    assert_picks_placed();
}

/// A distance a script saved beside `up_to: "bounds"`, which the extension doesn't use, stays with
/// Back to Bounds: OK leaves the feature as it was, also after a look at the other extents.
/// Distance shows and sends that value; To Object and Each Other send none.
#[test]
fn extend_dialog_keeps_a_distance_saved_beside_the_bounds() {
    let mut h = half_cylinder_cut();
    h.app.run("surface.extend", json!({"body":"Sheet","edges":[[0,10,10]],"up_to":"bounds","distance":"7 mm"})).unwrap();
    h.frames(4);
    let saved = last_extend(&h);
    assert_eq!((&saved["up_to"], &saved["distance"]), (&json!("bounds"), &json!("7 mm")), "{saved}");
    edit_last(&mut h);
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");

    edit_last(&mut h);
    choose_in(&mut h, "Extent Type", "ui.distance");
    let sent = extend_sent(&h);
    assert!(sent["up_to"].is_null() && sent["distance"] == "7 mm", "{sent}");
    type_extend(&mut h, "5 mm", "0 deg");
    assert_eq!(extend_sent(&h)["distance"], "5 mm", "the value typed wins");
    choose_in(&mut h, "Extent Type", "ui.extend_each_other");
    assert!(extend_sent(&h).get("distance").is_none());
    choose_in(&mut h, "Extent Type", "ui.to_object");
    extend_to(&mut h, Sel::Plane { name: "XY".into(), feature: None });
    assert!(extend_sent(&h).get("distance").is_none());
    choose_in(&mut h, "Extent Type", "ui.extend_bounds");
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "back on Back to Bounds, it is as it was saved");
}

/// Each Other shows Continuity and no Type: it only continues the two faces. A Type chosen for a
/// distance waits unsent, Continuity reading Natural (what is sent), and is there again with
/// Distance; a Continuity chosen under Each Other is sent.
#[test]
fn extend_dialog_shows_only_continuity_for_each_other() {
    let mut h = law_sheet();
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    choose_in(&mut h, "Type", "ui.extend_perpendicular");
    assert!(row_shown("Flip") && !row_shown("Continuity"));
    choose_in(&mut h, "Extent Type", "ui.extend_each_other");
    assert!(row_shown("Continuity"));
    for row in ["Distance", "Type", "Flip", "Angle", "ui.extend_target_too"] {
        assert!(!row_shown(row), "Each Other has no {row}");
    }
    let sent = extend_sent(&h);
    assert_eq!(sent["up_to"], "each_other", "{sent}");
    assert!(sent.get("mode").is_none() && sent.get("angle").is_none() && sent.get("distance").is_none(), "{sent}");
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert_eq!(extend_values(&h).2, crate::dialogs_surface::EXTEND_PERPENDICULAR, "the Type is as it was left");
    assert!(row_shown("Type") && row_shown("Flip"));

    choose_in(&mut h, "Extent Type", "ui.extend_each_other");
    choose_in(&mut h, "Continuity", "Tangent (G1)");
    let sent = extend_sent(&h);
    assert_eq!((&sent["up_to"], &sent["mode"]), (&json!("each_other"), &json!("tangent")), "{sent}");

    // That choice is Continuity's own: Perpendicular, then Angle, are still there with Distance,
    // and Tangent with Each Other after them.
    for (option, mode) in
        [("ui.extend_perpendicular", crate::dialogs_surface::EXTEND_PERPENDICULAR), ("ui.angle", crate::dialogs_surface::EXTEND_LAW)]
    {
        choose_in(&mut h, "Extent Type", "ui.distance");
        choose_in(&mut h, "Type", option);
        choose_in(&mut h, "Extent Type", "ui.extend_each_other");
        assert_eq!(extend_sent(&h)["mode"], "tangent", "{option}: Continuity is as it was left");
        choose_in(&mut h, "Continuity", "Curvature (G2)");
        choose_in(&mut h, "Continuity", "Tangent (G1)");
        choose_in(&mut h, "Extent Type", "ui.distance");
        assert_eq!(extend_values(&h).2, mode, "{option}: the Type is as it was left");
        assert_eq!(extend_sent(&h)["mode"], "law", "{option}");
    }
    choose_in(&mut h, "Type", "ui.extend_continue");
    assert_eq!(extend_sent(&h)["mode"], "tangent", "Continue shows the Continuity chosen");
}

/// The 20 × 20 sheet on XY with, past its edge at x = 20: a surface body Wall across x = 30,
/// y 5…11 and z -2…2 (24 mm²), narrower than the sheet, and a solid Block from x = 40.
fn sheet_and_wall() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY","name":"F"})),
        ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"F","body_name":"Sheet"})),
        ("sketch.create", json!({"plane":{"origin":[30,0,0],"x_dir":[0,1,0],"y_dir":[0,0,1]},"name":"W"})),
        ("sketch.rectangle.two_point", json!({"p0":[5,-2],"p1":[11,2]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch":"W","body_name":"Wall"})),
        ("solid.box", json!({"corner":[40,-5,-5],"length":5,"width":30,"height":10,"body_name":"Block"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    h
}

/// Puts `target` in the open Extend window's To Object box.
fn extend_to(h: &mut crate::scenario::Harness, target: Sel) {
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs.iter_mut().find(|i| i.label == "To Object").expect("the To Object box").items = vec![target];
    h.frames(2);
}

fn area_of(h: &crate::scenario::Harness, body: &str) -> f64 {
    solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body(body).unwrap().body).unwrap().area
}

/// Extend the target too shows with a whole surface body in To Object and nowhere else: not with
/// a distance, a plane, one face, a solid (whose faces can't grow), nor with nothing picked. It is
/// sent with every whole body, on or off, and never with another target.
#[test]
fn extend_dialog_shows_extend_the_target_with_a_surface_body_only() {
    const ROW: &str = "ui.extend_target_too";
    let mut h = sheet_and_wall();
    open_extend_on(&mut h, Vec3::new(20.0, 10.0, 0.0));
    assert!(!row_shown(ROW), "not with a distance");
    assert!(extend_sent(&h).get("extend_target").is_none());
    choose_in(&mut h, "Extent Type", "ui.to_object");
    assert!(!row_shown(ROW), "not with nothing picked");

    extend_to(&mut h, Sel::Body { name: "Wall".into() });
    assert!(row_shown(ROW), "with a surface body");
    assert_eq!(extend_sent(&h)["extend_target"], false, "said when it is off");
    let type_at = crate::scenario::rect_of("dialog:row:Type").unwrap();
    assert!(crate::scenario::rect_of(&format!("dialog:row:{ROW}")).unwrap().top() > type_at.bottom(), "below the rows that were there");
    assert_picks_placed();

    for (what, target) in [
        ("a plane", Sel::Plane { name: "YZ".into(), feature: None }),
        ("one face", crate::dialogs::face_sel_on(&h.app.session, Some("Wall"), Vec3::new(30.0, 8.0, 0.0)).expect("the wall's face")),
    ] {
        extend_to(&mut h, target);
        assert!(!row_shown(ROW), "not with {what}");
        assert!(extend_sent(&h).get("extend_target").is_none(), "{what}");
    }
    extend_to(&mut h, Sel::Body { name: "Block".into() });
    assert!(!row_shown(ROW), "not with a solid");
    assert_eq!(extend_sent(&h)["extend_target"], false);

    // Turned on for the wall and then moved to the solid, it stays in view to be turned off.
    extend_to(&mut h, Sel::Body { name: "Wall".into() });
    h.step(&json!({"click": {"handle": format!("dialog:{ROW}")}})).unwrap();
    h.frames(2);
    assert_eq!(extend_sent(&h)["extend_target"], true);
    extend_to(&mut h, Sel::Body { name: "Block".into() });
    assert!(row_shown(ROW), "on, so it can be turned off");
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert!(!row_shown(ROW));
    assert!(extend_sent(&h).get("extend_target").is_none(), "a distance has no target");
}

/// Extend the target too through OK and Edit Feature. On: the sheet reaches x = 30 (600 mm²) and
/// the wall grows from 6 to 20 wide, 4 high (80 mm²). The feature opens with it on, OK leaves it,
/// and turned off it stays off: the wall is 24 mm² again, then and after opening it once more.
#[test]
fn extend_dialog_keeps_extend_the_target_as_it_was_set() {
    const ROW: &str = "ui.extend_target_too";
    let mut h = sheet_and_wall();
    let areas = |h: &crate::scenario::Harness, wall: f64| {
        let got = (area_of(h, "Sheet"), area_of(h, "Wall"));
        assert!((got.0 - 600.0).abs() < 1e-6 && (got.1 - wall).abs() < 1e-6, "{got:?}, want 600 and {wall}");
    };
    open_extend_on(&mut h, Vec3::new(20.0, 10.0, 0.0));
    choose_in(&mut h, "Extent Type", "ui.to_object");
    extend_to(&mut h, Sel::Body { name: "Wall".into() });
    h.step(&json!({"click": {"handle": format!("dialog:{ROW}")}})).unwrap();
    press_ok(&mut h);
    areas(&h, 80.0);
    let saved = last_extend(&h);
    assert_eq!(saved["extend_target"], true, "{saved}");

    edit_last(&mut h);
    assert!(row_shown(ROW));
    assert_eq!(extend_sent(&h)["extend_target"], true, "it opens as saved");
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");
    areas(&h, 80.0);

    edit_last(&mut h);
    h.step(&json!({"click": {"handle": format!("dialog:{ROW}")}})).unwrap();
    h.frames(2);
    press_ok(&mut h);
    areas(&h, 24.0);
    edit_last(&mut h);
    assert!(row_shown(ROW));
    assert_eq!(extend_sent(&h)["extend_target"], false, "turned off, it stays off");
    press_ok(&mut h);
    areas(&h, 24.0);
}

/// Values a script saved that the window has no row for go through OK unchanged: the neighbouring
/// edges left as they are (`neighbours: false`), here with each extent the window sends.
#[test]
fn extend_dialog_keeps_neighbours_turned_off_by_a_script() {
    let mut h = half_cylinder_cut();
    h.app.run("surface.extend", json!({"body":"Sheet","edges":[[0,10,10]],"up_to":"bounds","neighbours":false})).unwrap();
    h.frames(4);
    let saved = last_extend(&h);
    assert_eq!(saved["neighbours"], false, "{saved}");
    edit_last(&mut h);
    assert_eq!(extend_sent(&h)["neighbours"], false);
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved);
    edit_last(&mut h);
    choose_in(&mut h, "Extent Type", "ui.distance");
    assert_eq!(extend_sent(&h)["neighbours"], false);
}

/// Makes the open window's `label` box the active one and picks `pick` into it, as a click on the
/// box and one in the view do.
fn pick_into(h: &mut crate::scenario::Harness, label: &str, pick: Sel) {
    let app = &mut *h.app;
    let d = app.dialog.as_mut().unwrap();
    d.active = d.inputs.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("the {label} box"));
    d.pick(&app.session, pick);
    h.frames(2);
}

/// Clears the open window's `label` box, as its × does.
fn clear_box(h: &mut crate::scenario::Harness, label: &str) {
    let d = h.app.dialog.as_mut().unwrap();
    let at = d.inputs.iter().position(|i| i.label == label).unwrap_or_else(|| panic!("the {label} box"));
    crate::dialogs::clear_input(d, at);
    h.frames(2);
}

fn origin_axis(name: &str) -> Sel {
    Sel::Axis { name: name.into(), feature: None }
}

const SET_BY: &str = "ui.extend_set_by";
const MEASURE_FROM: &str = "ui.extend_measure_from";

/// Type Angle set by a direction (#34043). Set by shows with Type Angle only; Direction swaps the
/// Angle row for a pick and Flip, needs a pick, and sends `direction` and no `angle`. 5 mm straight
/// down off the 10 mm square's edge: 100 + 50 = 150 mm², z = -5 at the lowest. Edited, it opens on
/// Direction with the saved one in its box and OK changes nothing; another pick replaces the saved
/// direction, and clearing the box leaves none. Set by Angle drops it for good.
#[test]
fn extend_dialog_sets_an_angle_strip_by_a_direction() {
    let mut h = law_sheet();
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    for kind in ["ui.extend_continue", "ui.extend_perpendicular"] {
        choose_in(&mut h, "Type", kind);
        assert!(!row_shown(SET_BY) && !row_shown("Direction"), "{kind}");
    }
    choose_in(&mut h, "Type", "ui.angle");
    assert!(row_shown(SET_BY) && row_shown("Angle"));
    for row in ["Direction", "Flip", MEASURE_FROM, "Corners"] {
        assert!(!row_shown(row), "one boundary edge at an angle has no {row}");
    }
    choose_in(&mut h, SET_BY, "ui.direction");
    assert!(row_shown("Direction") && row_shown("Flip") && !row_shown("Angle"));
    assert_picks_placed();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[d.active].label, "Direction", "the next click picks the direction");
    assert!(apply_commands(&h.app, d).is_err(), "a direction is needed");
    pick_into(&mut h, "Direction", origin_axis("Z"));
    let sent = extend_sent(&h);
    assert_eq!((&sent["mode"], &sent["direction"]), (&json!("law"), &json!([0.0, 0.0, 1.0])), "{sent}");
    assert!(sent.get("angle").is_none(), "{sent}");
    h.step(&json!({"click": {"handle": "dialog:Flip"}})).unwrap();
    h.frames(2);
    assert_eq!(extend_sent(&h)["direction"], json!([0.0, 0.0, -1.0]));
    // Another Type leaves the direction out, and it is there again with Angle.
    choose_in(&mut h, "Type", "ui.extend_perpendicular");
    let sent = extend_sent(&h);
    assert!(sent.get("direction").is_none() && sent["angle"] == "90 deg", "{sent}");
    choose_in(&mut h, "Type", "ui.angle");
    assert_eq!(extend_sent(&h)["direction"], json!([0.0, 0.0, -1.0]));
    type_extend(&mut h, "5 mm", "30 deg");
    press_ok(&mut h);
    let m = sheet_measure(&h);
    assert!((m.area - 150.0).abs() < 1e-6 && (m.bbox.min.z + 5.0).abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{} {:?}", m.area, m.bbox);
    let saved = last_extend(&h);
    assert_eq!(saved["direction"], json!([0.0, 0.0, -1.0]), "{saved}");
    assert!(saved.get("angle").is_none(), "{saved}");

    edit_last(&mut h);
    assert!(row_shown("Direction") && !row_shown("Angle"));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the edges take the next pick");
    assert_picks_placed();
    assert_eq!(extend_sent(&h)["direction"], json!([0.0, 0.0, -1.0]), "it opens as saved");
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");

    edit_last(&mut h);
    pick_into(&mut h, "Direction", origin_axis("X"));
    assert_eq!(extend_sent(&h)["direction"], json!([1.0, 0.0, 0.0]), "a pick replaces the saved direction");
    clear_box(&mut h, "Direction");
    assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "and clearing it does not bring the saved one back");
    choose_in(&mut h, SET_BY, "ui.angle");
    type_extend(&mut h, "5 mm", "30 deg");
    press_ok(&mut h);
    let changed = last_extend(&h);
    assert!(changed.get("direction").is_none() && changed["angle"] == "30 deg", "{changed}");
    edit_last(&mut h);
    assert!(row_shown("Angle") && !row_shown("Direction"), "and it stays an angle");
}

/// The 20 mm box with the Extend window open on its top back edge (y = z = 20).
fn extend_on_a_box_edge() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.frames(4);
    open_extend_on(&mut h, Vec3::new(10.0, 20.0, 20.0));
    h
}

/// Measure from (#35407) shows for a strip off an edge between two faces and nowhere else, reads
/// Automatic while empty, and never takes the next click by itself. 10 mm at 30° off the box's top
/// back edge: from the top, the strip reaches y = 20 + 10 cos 30°, z = 25; from the back, the two
/// swapped. Edited, the box holds the saved face and OK changes nothing; cleared, no face is saved.
#[test]
fn extend_dialog_measures_a_strips_angle_from_the_picked_face() {
    let mut h = extend_on_a_box_edge();
    assert!(!row_shown(MEASURE_FROM), "not with Continue");
    for kind in ["ui.extend_perpendicular", "ui.angle"] {
        choose_in(&mut h, "Type", kind);
        assert!(row_shown(MEASURE_FROM), "{kind}");
        assert_picks_placed();
        assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "{kind}: the edges keep the next pick");
        assert!(extend_sent(&h).get("face").is_none(), "{kind}: nothing sent while it is empty");
    }
    type_extend(&mut h, "10 mm", "30 deg");
    let face = |h: &crate::scenario::Harness, at: Vec3| crate::dialogs::face_sel_on(&h.app.session, Some("Box"), at).expect("a face of the box");
    let (top, back) = (Vec3::new(10.0, 10.0, 20.0), Vec3::new(10.0, 20.0, 10.0));
    let pick = face(&h, top);
    pick_into(&mut h, MEASURE_FROM, pick);
    assert_eq!(extend_sent(&h)["face"], json!([10.0, 10.0, 20.0]));
    // A direction takes nothing from the face; the pick is there again with Angle.
    choose_in(&mut h, SET_BY, "ui.direction");
    assert!(!row_shown(MEASURE_FROM));
    pick_into(&mut h, "Direction", origin_axis("Z"));
    assert!(extend_sent(&h).get("face").is_none());
    choose_in(&mut h, SET_BY, "ui.angle");
    assert_eq!(extend_sent(&h)["face"], json!([10.0, 10.0, 20.0]));
    press_ok(&mut h);
    let reach = |h: &crate::scenario::Harness| {
        let world = h.app.session.world_state().unwrap();
        let strip = world.bodies.iter().find(|b| b.name != "Box").expect("the strip, a body of its own");
        let m = solidcraft_engine::kernel::measure(&strip.body).unwrap();
        assert!((m.area - 200.0).abs() < 1e-6, "{}", m.area);
        (m.bbox.max.y, m.bbox.max.z)
    };
    let far = 20.0 + 10.0 * 30f64.to_radians().det_cos();
    let (y, z) = reach(&h);
    assert!((y - far).abs() < 1e-6 && (z - 25.0).abs() < 1e-6, "from the top: {y} {z}");
    let saved = last_extend(&h);

    edit_last(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(
        d.inputs.iter().any(|i| i.label == MEASURE_FROM && matches!(i.items.as_slice(), [Sel::Face { point, .. }] if point.dist(top) < 1e-9)),
        "the saved face is in its box: {:?}",
        d.inputs
    );
    assert_eq!(d.active, 0);
    assert_picks_placed();
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");

    edit_last(&mut h);
    let pick = face(&h, back);
    pick_into(&mut h, MEASURE_FROM, pick);
    press_ok(&mut h);
    let (y, z) = reach(&h);
    assert!((y - 25.0).abs() < 1e-6 && (z - far).abs() < 1e-6, "from the back: {y} {z}");

    edit_last(&mut h);
    clear_box(&mut h, MEASURE_FROM);
    assert!(row_shown(MEASURE_FROM), "the edge can still take either face");
    press_ok(&mut h);
    assert!(last_extend(&h).get("face").is_none(), "cleared, it stays cleared");
}

/// A saved face leaves Measure from when a chain of the edges has none round it, is back once each
/// has one again, and waits while no edge is picked: the top back edge with the bottom left one, two
/// chains, and with the back's left edge too, which joins them into one. Once another face is picked
/// or the box cleared, it stays away. One picked in the window stays: only the saved one goes with
/// its edges.
#[test]
fn extend_dialog_empties_measure_from_when_its_edges_leave_the_saved_face() {
    let mut h = extend_on_a_box_edge();
    choose_in(&mut h, "Type", "ui.angle");
    let face = |h: &crate::scenario::Harness, at: Vec3| crate::dialogs::face_sel_on(&h.app.session, Some("Box"), at).expect("a face of the box");
    let edge = |h: &crate::scenario::Harness, at: Vec3| crate::dialogs::edge_sel_on(&h.app.session, Some("Box"), at).expect("the box's edge");
    let pick = face(&h, Vec3::new(10.0, 10.0, 20.0));
    pick_into(&mut h, MEASURE_FROM, pick);
    press_ok(&mut h);

    edit_last(&mut h);
    let faces = |h: &crate::scenario::Harness| {
        let d = h.app.dialog.as_ref().unwrap();
        d.inputs.iter().find(|i| i.label == MEASURE_FROM).map_or(0, |i| i.items.len())
    };
    let pick_edges = |h: &mut crate::scenario::Harness, edges: Vec<Sel>| {
        h.app.dialog.as_mut().unwrap().inputs[0].items = edges;
        h.frames(2);
    };
    assert_eq!(faces(&h), 1);
    let saved = extend_sent(&h)["face"].clone();
    pick_edges(&mut h, Vec::new());
    assert_eq!(faces(&h), 1, "no edge yet: it waits");
    let (front_top, front_bottom) = (edge(&h, Vec3::new(10.0, 0.0, 20.0)), edge(&h, Vec3::new(10.0, 0.0, 0.0)));
    pick_edges(&mut h, vec![front_top.clone()]);
    assert_eq!(faces(&h), 1, "the top is beside this edge too");
    let (back_top, back_left, left_bottom) =
        (edge(&h, Vec3::new(10.0, 20.0, 20.0)), edge(&h, Vec3::new(0.0, 20.0, 10.0)), edge(&h, Vec3::new(0.0, 10.0, 0.0)));
    pick_edges(&mut h, vec![back_top.clone(), front_top]);
    assert_eq!(faces(&h), 1, "two chains, each with an edge round the top");
    pick_edges(&mut h, vec![back_top.clone(), left_bottom.clone()]);
    assert_eq!(faces(&h), 0, "the bottom left edge is a chain of its own, with none");
    assert!(extend_sent(&h).get("face").is_none());
    pick_edges(&mut h, vec![back_top.clone(), left_bottom.clone(), back_left]);
    assert_eq!(faces(&h), 1, "one chain again: the saved face is back");
    assert_eq!(extend_sent(&h)["face"], saved);
    clear_box(&mut h, MEASURE_FROM);
    pick_edges(&mut h, vec![back_top.clone(), left_bottom]);
    pick_edges(&mut h, vec![back_top.clone()]);
    assert_eq!(faces(&h), 0, "taken out by hand, it stays out");
    h.app.dialog = None;

    edit_last(&mut h);
    assert_eq!(faces(&h), 1);
    pick_edges(&mut h, vec![front_bottom]);
    assert_eq!(faces(&h), 0);
    assert!(row_shown(MEASURE_FROM), "empty: Automatic");
    assert!(extend_sent(&h).get("face").is_none());
    let pick = face(&h, Vec3::new(10.0, 0.0, 10.0));
    pick_into(&mut h, MEASURE_FROM, pick);
    assert_eq!(extend_sent(&h)["face"], json!([10.0, 0.0, 10.0]));
    pick_edges(&mut h, vec![back_top]);
    assert_eq!(extend_sent(&h)["face"], json!([10.0, 0.0, 10.0]), "the picked face stays, and the saved one doesn't come back over it");
}

/// A saved Angle strip changed to a direction in the window, and back: what OK runs names the new one
/// alone, and the feature keeps nothing of the old one, which an edit by a script refuses beside it
/// (#34043). 5 mm off the 10 mm square's edge at 30° reaches z = 2.5; along Z, 5.
#[test]
fn extend_dialog_changes_a_saved_angle_to_a_direction_and_back() {
    let mut h = law_sheet();
    h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": "5 mm", "mode": "law", "angle": "30 deg"})).unwrap();
    h.frames(4);
    let high = |h: &crate::scenario::Harness, z: f64| {
        let m = sheet_measure(h);
        assert!((m.area - 150.0).abs() < 1e-6 && (m.bbox.max.z - z).abs() < 1e-9, "{} {:?}, not {z} high", m.area, m.bbox);
    };
    high(&h, 2.5);
    edit_last(&mut h);
    choose_in(&mut h, SET_BY, "ui.direction");
    pick_into(&mut h, "Direction", origin_axis("Z"));
    let sent = extend_sent(&h);
    assert!(sent.get("angle").is_none() && sent["direction"] == json!([0.0, 0.0, 1.0]), "{sent}");
    press_ok(&mut h);
    let saved = last_extend(&h);
    assert!(saved.get("angle").is_none() && saved["direction"] == json!([0.0, 0.0, 1.0]), "{saved}");
    high(&h, 5.0);

    edit_last(&mut h);
    choose_in(&mut h, SET_BY, "ui.angle");
    type_extend(&mut h, "5 mm", "30 deg");
    let sent = extend_sent(&h);
    assert!(sent.get("direction").is_none() && sent["angle"] == "30 deg", "{sent}");
    press_ok(&mut h);
    let saved = last_extend(&h);
    assert!(saved.get("direction").is_none() && saved["angle"] == "30 deg", "{saved}");
    high(&h, 2.5);

    // A design that holds both goes by its angle, and so does the window.
    match h.app.session.doc_mut().features.last_mut().map(|f| &mut f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtend { direction, .. }) => *direction = Some(solidcraft_engine::doc::Dir(Vec3::Z)),
        k => panic!("{k:?}"),
    }
    edit_last(&mut h);
    assert!(row_shown("Angle") && !row_shown("Direction"));
    let sent = extend_sent(&h);
    assert!(sent.get("direction").is_none() && sent["angle"] == "30 deg", "{sent}");
}

/// Two strips off neighbouring edges can have a round corner (#34043). Corners shows with two edges
/// or more at an angle, not along a direction, and Round waits there unsent. 5 mm at 30° off two
/// edges of the 10 mm square: 100 + 2 · 50, and a quarter of a cone between them, slant 5 and
/// radius 5 cos 30°: π · 25 cos 30° / 4. OK on the unchanged window keeps it; Mitre stays Mitre.
#[test]
fn extend_dialog_rounds_a_strips_corner() {
    let mut h = law_sheet();
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    choose_in(&mut h, "Type", "ui.angle");
    assert!(!row_shown("Corners"), "one edge has no corner");
    let next = crate::dialogs::edge_sel(&h.app.session, Vec3::new(5.0, 10.0, 0.0)).expect("the sheet's next edge");
    pick_into(&mut h, "Edges", next);
    assert!(row_shown("Corners"));
    assert!(extend_sent(&h).get("corners").is_none(), "mitred, as the command does by itself");
    h.step(&json!({"click": {"handle": "dialog:Corners:Round"}})).unwrap();
    h.frames(2);
    assert_eq!(extend_sent(&h)["corners"], "round");
    choose_in(&mut h, "Type", "ui.extend_perpendicular");
    assert!(row_shown("Corners"));
    assert_eq!(extend_sent(&h)["corners"], "round");
    choose_in(&mut h, "Type", "ui.extend_continue");
    assert!(!row_shown("Corners"));
    assert!(extend_sent(&h).get("corners").is_none());
    choose_in(&mut h, "Type", "ui.angle");
    choose_in(&mut h, SET_BY, "ui.direction");
    pick_into(&mut h, "Direction", origin_axis("Z"));
    assert!(!row_shown("Corners"), "strips along one direction meet at every corner");
    assert!(extend_sent(&h).get("corners").is_none());
    choose_in(&mut h, SET_BY, "ui.angle");
    type_extend(&mut h, "5 mm", "30 deg");
    press_ok(&mut h);
    let want = 200.0 + std::f64::consts::PI * 25.0 * 30f64.to_radians().det_cos() / 4.0;
    let area = sheet_measure(&h).area;
    assert!((area - want).abs() < 1e-3, "{area} vs {want}");
    let saved = last_extend(&h);
    assert_eq!(saved["corners"], "round", "{saved}");

    edit_last(&mut h);
    assert!(row_shown("Corners"));
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved, "OK without a change keeps the feature");
    edit_last(&mut h);
    h.step(&json!({"click": {"handle": "dialog:Corners:Mitre"}})).unwrap();
    h.frames(2);
    press_ok(&mut h);
    assert!(last_extend(&h).get("corners").is_none());
    edit_last(&mut h);
    assert!(row_shown("Corners"));
    assert!(extend_sent(&h).get("corners").is_none(), "and it stays mitred");
}

/// A script can save a face to measure from beside a direction, which has no use for it: Edit
/// Feature shows it as saved, and OK keeps both. Cleared, it goes.
#[test]
fn extend_dialog_keeps_a_face_saved_with_a_direction() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    h.app
        .run(
            "surface.extend",
            json!({"body": "Box", "edges": [[10, 20, 20]], "distance": 10, "mode": "law", "direction": [0, 1, 1], "face": [10, 10, 20]}),
        )
        .unwrap();
    h.frames(4);
    let saved = last_extend(&h);
    edit_last(&mut h);
    assert!(row_shown("Direction") && row_shown(MEASURE_FROM));
    assert_picks_placed();
    press_ok(&mut h);
    assert_eq!(last_extend(&h), saved);
    edit_last(&mut h);
    let edge = |h: &crate::scenario::Harness, at: Vec3| crate::dialogs::edge_sel_on(&h.app.session, Some("Box"), at).expect("the box's edge");
    for (at, kept) in [(Vec3::new(10.0, 0.0, 0.0), false), (Vec3::new(10.0, 20.0, 20.0), true)] {
        let pick = edge(&h, at);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![pick];
        h.frames(2);
        assert_eq!((row_shown(MEASURE_FROM), extend_sent(&h).get("face").is_some()), (kept, kept), "{at:?}");
    }
    clear_box(&mut h, MEASURE_FROM);
    let sent = extend_sent(&h);
    assert!(sent.get("face").is_none() && sent.get("direction").is_some(), "{sent}");
    assert!(!row_shown(MEASURE_FROM));
    h.app.dialog = None;
    // With Direction the active box, Set by Angle hands the next click to the edges, not to the
    // face to measure from.
    edit_last(&mut h);
    let d = h.app.dialog.as_mut().unwrap();
    d.active = d.inputs.iter().position(|i| i.label == "Direction").expect("the Direction box");
    choose_in(&mut h, SET_BY, "ui.angle");
    assert!(row_shown(MEASURE_FROM));
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[d.active].label, "Edges");
}

/// A strip's saved direction fills its box: editing one, a right-click runs OK instead of stopping
/// at Direction, and a pick in another box does not hand the next click to it.
#[test]
fn extend_dialog_counts_a_saved_direction_as_picked() {
    let mut h = law_sheet();
    h.app.run("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": "5 mm", "mode": "law", "direction": [0, 0, 1]})).unwrap();
    h.frames(4);
    edit_last(&mut h);
    crate::dialogs::right_click(&mut h.app);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.confirm && d.inputs[d.active].label == "Edges", "the right-click goes straight to OK");
    h.app.dialog = None;
    edit_last(&mut h);
    choose_in(&mut h, "Extent Type", "ui.to_object");
    pick_into(&mut h, "To Object", Sel::Plane { name: "XZ".into(), feature: None });
    let d = h.app.dialog.as_ref().unwrap();
    assert!(d.inputs.iter().any(|i| i.label == "To Object" && !i.items.is_empty()), "the plane is picked: {:?}", d.inputs);
    assert_ne!(d.inputs[d.active].label, "Direction");
    assert!(d.extra.contains_key("direction"), "the saved direction stands");
    clear_box(&mut h, "Direction");
    crate::dialogs::right_click(&mut h.app);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!d.confirm && d.inputs[d.active].label == "Direction", "cleared, it asks for a pick");
}

/// With dialog values remembered, a new Extend after one Set by Direction starts at an angle: the
/// direction was picked for the last one, and an empty Direction box would take the first edge.
#[test]
fn a_new_extend_does_not_start_along_the_last_ones_direction() {
    let mut h = law_sheet();
    h.app.preferences.remember_dialog_values = true;
    open_extend_on(&mut h, Vec3::new(10.0, 5.0, 0.0));
    choose_in(&mut h, "Type", "ui.angle");
    choose_in(&mut h, SET_BY, "ui.direction");
    pick_into(&mut h, "Direction", origin_axis("Z"));
    press_ok(&mut h);
    h.app.session.selection.clear();
    h.app.start("surface.extend");
    h.frames(2);
    assert!(row_shown("Angle") && !row_shown("Direction"), "Type Angle comes back, without the direction");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the first click picks an edge");
}

/// In a part turned 90° about Z and moved 50 mm along X, a strip's face and direction are where the
/// part is shown. The 20 mm box's top back edge is shown at x = 30, its outside toward -X: 10 mm at
/// 30° from the top reaches x = 30 - 10 cos 30°, z = 25. Edited, the window sends the same face.
/// Set by Direction, the X axis turned round, it reaches x = 20 at z = 20, saved as the part's own
/// +Y and opened again as -X.
/// The part is active: a strip off a solid's edge is a new body, made in the solid's own component.
#[test]
fn extend_dialog_places_a_strip_in_a_moved_and_turned_part() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"})).unwrap();
    let occurrence = h.app.session.doc.occurrences.last().map(|o| o.id).unwrap_or_default();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [50, 0, 0]})).unwrap();
    h.frames(4);
    let near = |v: &serde_json::Value, want: [f64; 3]| (0..3).all(|i| v[i].as_f64().is_some_and(|x| (x - want[i]).abs() < 1e-9));
    let reach = |h: &crate::scenario::Harness| {
        let world = h.app.session.world_state().unwrap();
        let strip = world.bodies.iter().find(|b| b.name != "Box").expect("the strip, a body of its own");
        let m = solidcraft_engine::kernel::measure(&strip.body).unwrap();
        assert!((m.area - 200.0).abs() < 1e-6, "{}", m.area);
        (m.bbox.min.x, m.bbox.max.z)
    };
    open_extend_on(&mut h, Vec3::new(30.0, 10.0, 20.0));
    choose_in(&mut h, "Type", "ui.angle");
    let top = crate::dialogs::face_sel(&h.app.session, Vec3::new(40.0, 10.0, 20.0)).expect("the top, where it is shown");
    pick_into(&mut h, MEASURE_FROM, top);
    type_extend(&mut h, "10 mm", "30 deg");
    let sent = extend_sent(&h);
    assert!(near(&sent["face"], [40.0, 10.0, 20.0]), "{sent}");
    press_ok(&mut h);
    let (x, z) = reach(&h);
    let far = 30.0 - 10.0 * 30f64.to_radians().det_cos();
    assert!((x - far).abs() < 1e-6 && (z - 25.0).abs() < 1e-6, "{x} {z}");

    edit_last(&mut h);
    let sent = extend_sent(&h);
    assert!(near(&sent["face"], [40.0, 10.0, 20.0]), "the saved face, where it is shown: {sent}");
    choose_in(&mut h, SET_BY, "ui.direction");
    pick_into(&mut h, "Direction", origin_axis("X"));
    h.step(&json!({"click": {"handle": "dialog:Flip"}})).unwrap();
    h.frames(2);
    press_ok(&mut h);
    let (x, z) = reach(&h);
    assert!((x - 20.0).abs() < 1e-6 && (z - 20.0).abs() < 1e-6, "{x} {z}");
    let saved = last_extend(&h);
    assert!(near(&saved["direction"], [0.0, 1.0, 0.0]), "kept in the part's own frame: {saved}");

    edit_last(&mut h);
    let sent = extend_sent(&h);
    assert!(near(&sent["direction"], [-1.0, 0.0, 0.0]), "and shown where the part is: {sent}");
    press_ok(&mut h);
    let (x, z) = reach(&h);
    assert!((x - 20.0).abs() < 1e-6 && (z - 20.0).abs() < 1e-6, "OK without a change: {x} {z}");
    let saved = last_extend(&h);
    assert!(near(&saved["direction"], [0.0, 1.0, 0.0]), "the saved direction stays: {saved}");
}

/// The face to measure from goes with the edges' body: one on another body is refused in the window,
/// with the reason.
#[test]
fn extend_dialog_refuses_a_face_to_measure_from_on_another_body() {
    let mut h = extend_on_a_box_edge();
    choose_in(&mut h, "Type", "ui.angle");
    h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == MEASURE_FROM).expect("the Measure from box").items =
        vec![Sel::Face { body: "Other".into(), index: 0, point: Vec3::new(0.0, 0.0, 0.0) }];
    let refused = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(refused, crate::tr!("ui.extend_measure_from_body"));
}

/// A trim whose curves are projected along the surface's normal, made by a script. Edit
/// Feature keeps the choice: the dialog sends
/// `direction: "face_normal"` again, so OK does not turn the trim into a sweep along the
/// sketch's normal.
#[test]
fn trim_dialog_keeps_a_projection_along_the_surface_normal_through_edit_feature() {
    // A 20 × 10 sheet on XY cut along the sketch line x = 3, keeping x > 3: 7 × 10.
    let app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "F"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [-10, 0], "p1": [10, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.patch", "params": {"sketch": "F", "body_name": "Floor"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Cut"}},
        {"command": "sketch.line", "params": {"points": [[3, -5], [3, 15]], "ids": ["c1"]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.trim", "params": {"body": "Floor", "curves": {"sketch": "Cut", "direction": "face_normal"}, "keep": [5, 5, 0]}}
    ]));
    let area = app.session.world_state().unwrap().body("Floor").unwrap().mesh().measure().area;
    assert!((area - 70.0).abs() < 1e-6, "{area}");
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(back.kind, Kind::Surface(crate::dialogs_surface::Surf::Trim { face_normal: true, direction: None, .. })));
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!(p["params"]["curves"]["direction"], json!("face_normal"), "{p}");
}

/// The Trim dialog's "Project along the surface's normal" row shows while sketch curves are
/// the tool, and sends `direction: "face_normal"` while ticked; unticked, the curves are swept
/// along the sketch's normal as before (no `direction`).
#[test]
fn trim_dialog_chooses_a_projection_along_the_surface_normal() {
    // A 20 × 10 sheet on XY and the sketch line x = 3 on it: kept x > 3 is 7 × 10 = 70 either
    // way, as the sketch's normal and the sheet's are both +Z.
    let mut h = crate::scenario::Harness::new();
    for (cmd, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "F"})),
        ("sketch.rectangle.two_point", json!({"p0": [-10, 0], "p1": [10, 10]})),
        ("sketch.finish", json!({})),
        ("surface.patch", json!({"sketch": "F", "body_name": "Floor"})),
        ("sketch.create", json!({"plane": "XY", "name": "Cut"})),
        ("sketch.line", json!({"points": [[3, -5], [3, 15]], "ids": ["c1"]})),
        ("sketch.finish", json!({})),
    ] {
        h.app.run(cmd, p).unwrap();
    }
    h.frames(4);
    let label = solidcraft_ui_text::tr_by_id("ui.trim_face_normal").to_string();
    let handle = format!("dialog:{label}");
    h.app.start("surface.trim");
    h.frames(2);
    assert!(crate::scenario::handle_at(&handle).is_none(), "no row before curves are picked");
    let sketch = h.app.session.doc.features.last().unwrap().id;
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Floor".into() }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: "c1".into(), sketch: Some(sketch) }];
        d.inputs[2].items = vec![Sel::Face { body: "Floor".into(), index: 0, point: Vec3::new(5.0, 5.0, 0.0) }];
    }
    h.frames(2);
    assert!(crate::scenario::handle_at(&handle).is_some(), "the row shows with curves picked");
    let sent = |h: &crate::scenario::Harness| {
        let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert_eq!(cmd, "surface.trim");
        p["curves"].get("direction").cloned()
    };
    assert_eq!(sent(&h), None, "unticked: along the sketch's normal");
    h.step(&json!({"click": {"handle": handle}})).unwrap();
    h.frames(2);
    assert_eq!(sent(&h), Some(json!("face_normal")));
    let (cmd, p) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
    h.app.dialog = None;
    h.app.run(&cmd, p).unwrap();
    let area = h.app.session.world_state().unwrap().body("Floor").unwrap().mesh().measure().area;
    assert!((area - 70.0).abs() < 1e-6, "{area}");
}

#[test]
fn untrim_dialog_takes_a_face_its_holes_and_the_outer_boundary() {
    // A 40 × 20 × 2 plate with three holes: its top untrimmed (every hole) is the whole 800 mm²
    // rectangle; one hole picked by an edge; Edit Feature brings the picks and options back.
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 20, "height": 2, "body_name": "Plate"}},
        {"command": "solid.cylinder", "params": {"radius": 2, "height": 4, "base": [10, 10, -1], "operation": "cut", "targets": ["Plate"]}},
        {"command": "solid.cylinder", "params": {"radius": 2, "height": 4, "base": [20, 10, -1], "operation": "cut", "targets": ["Plate"]}},
        {"command": "solid.cylinder", "params": {"radius": 2, "height": 4, "base": [30, 10, -1], "operation": "cut", "targets": ["Plate"]}}
    ]));
    let mut d = start(&mut app, vec![], "surface.untrim");
    assert!(apply_commands(&app, &d).is_err(), "no face yet");
    d.inputs[0].items = vec![Sel::Face { body: "Plate".into(), index: 0, point: Vec3::new(5.0, 5.0, 2.0) }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["face"], &p["holes"]), ("surface.untrim", &json!({"body": "Plate", "point": [5.0, 5.0, 2.0]}), &json!("all")), "{p}");
    app.session.execute(&id, &p).unwrap();
    let m = app.session.model.state().bodies.last().unwrap().mesh().measure();
    assert!((m.area - 800.0).abs() < 1e-6, "{}", m.area);
    app.session.execute("edit.undo", &json!({})).unwrap();
    // Picked holes: none picked is refused; an edge of the middle hole sends its point.
    if let Kind::Surface(crate::dialogs_surface::Surf::Untrim { holes, outer, .. }) = &mut d.kind {
        *holes = 1;
        *outer = true;
    }
    assert!(apply_commands(&app, &d).is_err(), "no holes picked");
    d.inputs[1].items = vec![Sel::Edge { body: "Plate".into(), index: 0, point: Vec3::new(22.0, 10.0, 2.0) }];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["holes"], &p["outer"]), (&json!([[22.0, 10.0, 2.0]]), &json!(true)), "{p}");
    app.session.execute(&id, &p).unwrap();
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(back.kind, Kind::Surface(crate::dialogs_surface::Surf::Untrim { holes: 1, outer: true, in_place: false, .. })));
    assert_eq!((back.inputs[0].items.len(), back.inputs[1].items.len()), (1, 1));
}

/// Several faces in one Untrim (#34052): the Face box takes both sheets' faces and sends them as
/// `faces` (one face still goes as `face`); Edit Feature brings both back, and applying sends
/// both again, so an edit never drops a face.
#[test]
fn untrim_dialog_takes_several_faces_and_keeps_them_through_an_edit() {
    let square = |name: &str, z: f64| {
        json!([
            {"command": "sketch.create", "params": {"plane": "XY", "offset": z, "name": format!("S{name}")}},
            {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [20, 20]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "surface.patch", "params": {"sketch": format!("S{name}"), "body_name": name}}
        ])
    };
    let mut steps = square("A", 0.0).as_array().cloned().unwrap();
    steps.extend(square("B", 30.0).as_array().cloned().unwrap());
    let mut app = app_with(serde_json::Value::Array(steps));
    let mut d = start(&mut app, vec![], "surface.untrim");
    if let Kind::Surface(crate::dialogs_surface::Surf::Untrim { holes, outer, in_place, .. }) = &mut d.kind {
        (*holes, *outer, *in_place) = (2, true, true);
    }
    let a = Sel::Face { body: "A".into(), index: 0, point: Vec3::new(2.0, 2.0, 0.0) };
    let b = Sel::Face { body: "B".into(), index: 0, point: Vec3::new(2.0, 2.0, 30.0) };
    d.inputs[0].items = vec![a.clone()];
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(p.get("faces").is_none() && p["face"]["body"] == json!("A"), "{p}");
    d.inputs[0].items = vec![a, b];
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(p.get("face").is_none(), "{p}");
    assert_eq!(p["faces"], json!([{"body": "A", "point": [2.0, 2.0, 0.0]}, {"body": "B", "point": [2.0, 2.0, 30.0]}]), "{p}");
    // Picked holes take one face.
    if let Kind::Surface(crate::dialogs_surface::Surf::Untrim { holes, .. }) = &mut d.kind {
        *holes = 1;
    }
    d.inputs[1].items = vec![Sel::Edge { body: "A".into(), index: 0, point: Vec3::new(0.0, 10.0, 0.0) }];
    assert!(apply_commands(&app, &d).is_err(), "picked holes with two faces");
    app.session.execute(&id, &p).unwrap();
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert_eq!(back.inputs[0].items.len(), 2);
    // (an edit: the command's parameters under `params`)
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    let bodies: Vec<&str> = p["params"]["faces"].as_array().into_iter().flatten().filter_map(|f| f["body"].as_str()).collect();
    assert_eq!(bodies, ["A", "B"], "{p}");
}

/// An Untrim saved with `outer: "full"` (#34053) comes back through Edit Feature with its full
/// boundary kept: applying sends `"full"` again while the outer boundary is restored at all
/// (kept as it is, no `outer` is sent).
#[test]
fn untrim_dialog_keeps_a_full_outer_boundary_through_an_edit() {
    let app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "S"}},
        {"command": "sketch.arc.center_point", "params": {"center": [0, 0], "start": [10, 0], "end": [0, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "surface.extrude", "params": {"sketch": "S", "curves": ["a1"], "distance": 20, "body_name": "QC"}},
        {"command": "surface.untrim", "params": {"face": {"body": "QC", "point": [7.0710678, 7.0710678, 10]}, "outer": "full", "body_name": "Full"}}
    ]));
    let fid = app.session.doc.features.last().unwrap().id;
    let mut back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(back.kind, Kind::Surface(crate::dialogs_surface::Surf::Untrim { outer: true, full: true, .. })));
    // (an edit: the command's parameters under `params`)
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!(p["params"]["outer"], json!("full"), "{p}");
    if let Kind::Surface(crate::dialogs_surface::Surf::Untrim { outer, .. }) = &mut back.kind {
        *outer = false;
    }
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    assert!(p["params"].get("outer").is_none(), "{p}");
}

#[test]
fn offset_surface_dialog_takes_faces_a_distance_and_the_chain() {
    // A box top picked, moved up 5: a 10 × 10 square at z = 15; Edit Feature brings it back.
    let mut app = app_with(json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}}]));
    let mut d = start(&mut app, vec![], "surface.offset");
    assert!(apply_commands(&app, &d).is_err(), "no faces yet");
    d.inputs[0].items = vec![Sel::Face { body: "Box".into(), index: 0, point: Vec3::new(5.0, 5.0, 10.0) }];
    if let Kind::Surface(crate::dialogs_surface::Surf::Offset { distance, chain, .. }) = &mut d.kind {
        *distance = "5 mm".into();
        *chain = true;
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(
        (id.as_str(), &p["body"], &p["faces"], &p["chain"]),
        ("surface.offset", &json!("Box"), &json!([[5.0, 5.0, 10.0]]), &json!(true)),
        "{p}"
    );
    app.session.execute(&id, &p).unwrap();
    let m = app.session.model.state().bodies.last().unwrap().mesh().measure();
    assert!((m.area - 100.0).abs() < 1e-6, "{}", m.area);
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert_eq!(back.inputs[0].items.len(), 1);
}

/// Two faces of a box that share an edge, offset: a new feature sends joined corners and no
/// tolerance; an edit shows what was saved and changes only what is changed. An emptied tolerance
/// goes back to the default. A feature saved before the choice of corners shows Apart, and keeps it.
#[test]
fn offset_surface_dialog_sets_the_corners_and_the_tolerance() {
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::doc::{FeatureKind, IDENTITY};
    use solidcraft_engine::kernel::OffsetCorners;
    let mut app = app_with(json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}}]));
    let mut d = start(&mut app, vec![], "surface.offset");
    d.inputs[0].items = [Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0)].map(|p| crate::dialogs::face_sel(&app.session, p).unwrap()).to_vec();
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["corners"], p.get("tolerance"), p.get("chain")), (&json!("extended"), None, None), "{p}");
    if let Kind::Surface(Surf::Offset { apart, tolerance, .. }) = &mut d.kind {
        (*apart, *tolerance) = (true, "0.02 mm".into());
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["corners"], &p["tolerance"], &p["distance"]), (&json!("apart"), &json!("0.02 mm"), &json!("2 mm")), "{p}");
    app.session.execute(&id, &p).unwrap();
    let saved = app.session.doc.features.last().unwrap().clone();

    let mut back = crate::dialogs::for_feature(&app, saved.id, None).unwrap();
    assert!(
        matches!(&back.kind, Kind::Surface(Surf::Offset { apart: true, tolerance, chain: false, .. }) if tolerance == "0.02 mm"),
        "{:?}",
        back.kind
    );
    let (command, params) = apply_commands(&app, &back).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(saved.id).unwrap().kind, saved.kind, "OK without a change");
    if let Kind::Surface(Surf::Offset { apart, tolerance, .. }) = &mut back.kind {
        *apart = false;
        tolerance.clear();
    }
    let (command, params) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!((&params["params"]["corners"], &params["params"]["tolerance"]), (&json!("extended"), &json!(null)), "{params}");
    app.session.execute(&command, &params).unwrap();
    let mut expected = saved.kind.clone();
    if let FeatureKind::SurfaceOffset { corners, tolerance, .. } = &mut expected {
        (*corners, *tolerance) = (Some(OffsetCorners::Extended), None);
    }
    assert_eq!(app.session.doc.feature(saved.id).unwrap().kind, expected, "the corners and the tolerance alone change");

    let mut old = saved.kind;
    if let FeatureKind::SurfaceOffset { corners, tolerance, .. } = &mut old {
        (*corners, *tolerance) = (None, None);
    }
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &old, 0, &IDENTITY, &[]).unwrap();
    let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
    let (_, p) = crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap().remove(0);
    assert_eq!((&p["corners"], p.get("tolerance")), (&json!("apart"), None), "{p}");
}

/// Corners and the tolerance show only where faces can share an edge. Hidden (one face left, no
/// chain), they are not sent, so a tolerance the command refuses doesn't stop the offset, and an
/// edit keeps what the feature has saved. They are sent again with the second face.
#[test]
fn offset_surface_hidden_corners_and_tolerance_do_nothing() {
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::doc::FeatureKind;
    use solidcraft_engine::kernel::OffsetCorners;
    let mut app = app_with(json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}}]));
    let faces = [Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0)].map(|p| crate::dialogs::face_sel(&app.session, p).unwrap());
    let set = |d: &mut Dialog, value: &str| {
        let Kind::Surface(Surf::Offset { apart, tolerance, .. }) = &mut d.kind else { panic!("expected the Offset Surface dialog") };
        (*apart, *tolerance) = (true, value.into());
    };
    let mut d = start(&mut app, vec![], "surface.offset");
    d.inputs[0].items = faces.to_vec();
    set(&mut d, "100 mm");
    let (id, two) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&two["corners"], &two["tolerance"]), (&json!("apart"), &json!("100 mm")), "{two}");
    assert!(app.session.execute(&id, &two).is_err(), "the command refuses that tolerance");
    d.inputs[0].items.truncate(1);
    let (id, one) = apply_commands(&app, &d).unwrap().remove(0);
    assert!(one.get("corners").is_none() && one.get("tolerance").is_none(), "{one}");
    app.session.execute(&id, &one).unwrap();
    d.inputs[0].items = faces.to_vec();
    assert_eq!(apply_commands(&app, &d).unwrap()[0].1, two, "both are there again with the second face");

    set(&mut d, "0.02 mm");
    let (id, two) = apply_commands(&app, &d).unwrap().remove(0);
    let feature = app.session.execute(&id, &two).unwrap()["feature"].as_u64().unwrap();
    for value in ["100 mm", ""] {
        let mut back = crate::dialogs::for_feature(&app, feature, None).unwrap();
        set(&mut back, value);
        back.inputs[0].items.truncate(1);
        let (id, sent) = apply_commands(&app, &back).unwrap().remove(0);
        assert!(sent["params"].get("corners").is_none() && sent["params"].get("tolerance").is_none(), "{sent}");
        app.session.execute(&id, &sent).unwrap();
        let FeatureKind::SurfaceOffset { faces, corners, tolerance, .. } = &app.session.doc.feature(feature).unwrap().kind else { panic!() };
        assert_eq!((faces.len(), *corners), (1, Some(OffsetCorners::Apart)));
        assert_eq!(tolerance.as_ref().map(ToString::to_string).as_deref(), Some("0.02 mm"), "the saved value stays");
    }
}

/// Stitch's switches: a new one sends both off; both on are saved, shown again and kept by an
/// edit, and turned off they stay off.
#[test]
fn stitch_dialog_keeps_a_surface_and_takes_open_edges_as_intended() {
    use crate::dialogs_surface::Surf;
    use solidcraft_engine::doc::FeatureKind;
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Box"}},
        {"command": "surface.unstitch", "params": {"body": "Box", "faces": [[5, 5, 10]]}}
    ]));
    let sheets: Vec<Sel> = app.session.model.state().bodies.iter().map(|b| Sel::Body { name: b.name.clone() }).collect();
    assert_eq!(sheets.len(), 2);
    let mut d = start(&mut app, vec![], "surface.stitch");
    d.inputs[0].items = sheets;
    let (_, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["allow_open"], &p["stays_surface"], p.get("tolerance")), (&json!(false), &json!(false), None), "{p}");
    if let Kind::Surface(Surf::Stitch { allow_open, stays_surface, .. }) = &mut d.kind {
        (*allow_open, *stays_surface) = (true, true);
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&id, &p).unwrap();
    assert!(app.session.model.state().bodies.last().unwrap().body.is_surface(), "closed, and still a surface");
    let saved = app.session.doc.features.last().unwrap().clone();
    let mut back = crate::dialogs::for_feature(&app, saved.id, None).unwrap();
    let (command, params) = apply_commands(&app, &back).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert_eq!(app.session.doc.feature(saved.id).unwrap().kind, saved.kind, "OK without a change");
    if let Kind::Surface(Surf::Stitch { allow_open, stays_surface, .. }) = &mut back.kind {
        assert!(*allow_open && *stays_surface, "both are shown on");
        (*allow_open, *stays_surface) = (false, false);
    }
    let (command, params) = apply_commands(&app, &back).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    assert!(matches!(app.session.doc.feature(saved.id).unwrap().kind, FeatureKind::Stitch { allow_open: false, stays_surface: false, .. }));
    assert!(!app.session.model.state().bodies.last().unwrap().body.is_surface(), "the closed result is a solid again");
    let again = crate::dialogs::for_feature(&app, saved.id, None).unwrap();
    assert!(matches!(again.kind, Kind::Surface(Surf::Stitch { allow_open: false, stays_surface: false, .. })));
}

#[test]
fn patch_dialog_fills_a_loop_of_edges_that_is_not_planar() {
    // A box with its top cut away by a sideways cylinder: its rim is a closed loop of four
    // curved edges, not in a plane. Picking them in the Patch dialog fills it with one face.
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 28, "width": 28, "height": 20, "corner": [-14, -14, 0], "body_name": "Saddle"}},
        {"command": "solid.cylinder", "params": {"radius": 40, "height": 120, "base": [0, -60, 50], "axis": "Y", "operation": "cut", "targets": ["Saddle"]}}
    ]));
    let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
    let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
    let mut d = start(&mut app, vec![], "surface.patch");
    d.inputs[0].items = rim.iter().enumerate().map(|(i, p)| Sel::Edge { body: "Saddle".into(), index: i, point: *p }).collect();
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "surface.patch");
    app.session.execute(&cmds[0].0, &cmds[0].1).unwrap();
    let st = app.session.model.state();
    let fill = st.bodies.iter().find(|b| b.name != "Saddle").unwrap();
    assert!(fill.body.is_surface() && fill.body.face_count() == 1);
    // One smooth face over the rim: its area is close to the cylinder's inside the rim.
    let area = fill.mesh().measure().area;
    let want = 28.0 * 40.0 * 2.0 * (14.0f64 / 40.0).det_asin();
    assert!((area - want).abs() < want * 1e-2, "{area} vs {want}");
}

#[test]
fn the_patch_tool_takes_a_3d_spline() {
    // #16186: the Patch tool took no 3D spline. Its Boundary row wanted profiles or edges, so a
    // click on a spline of a 3D sketch found nothing to select. A tilted square of 3D splines is
    // a planar loop of its own: picking one of them fills the Patch with that loop.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.options", "params": {"sketch_3d": true}},
        {"command": "sketch.line3d", "params": {"points": [[0, 0, 0], [10, 0, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[10, 0, 10], [10, 10, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[10, 10, 10], [0, 10, 0]]}},
        {"command": "sketch.line3d", "params": {"points": [[0, 10, 0], [0, 0, 0]]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let sk = app.session.doc.features.last().unwrap().id;
    let st = app.session.model.state();
    let ss = st.sketch(sk).unwrap();
    assert_eq!(ss.profiles_3d.len(), 1, "the tilted square is one planar 3D loop");
    let spline = ss.sketch.wires[0].id.clone();
    let mut d = start(&mut app, vec![], "surface.patch");
    assert!(d.inputs[0].accept & crate::selection::CURVES != 0, "the Boundary row takes a spline");
    d.inputs[0].items = vec![Sel::SketchCurve { id: spline, sketch: Some(sk) }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "surface.patch");
    assert_eq!(cmds[0].1, json!({"sketch": sk, "profiles_3d": [0]}), "the loop the spline bounds");
    // The patch builds the face of the tilted square.
    app.session.execute(&cmds[0].0, &cmds[0].1).unwrap();
    let st = app.session.model.state();
    assert_eq!(st.bodies.len(), 1, "the patch is a body of its own");
    assert!(st.bodies[0].body.is_surface() && st.bodies[0].body.face_count() == 1);
}

#[test]
fn the_patch_tool_takes_a_3d_loop_that_lies_in_no_plane() {
    // #34059: the saddle of four 3D lines (corners rising and falling 4 mm in turn) is in no
    // plane, so it is listed after the planar loops, here as index 0. Picking one of its lines
    // fills the Patch with that loop.
    let mut app = app_with(json!([
        {"command": "sketch.create3d", "params": {"name": "A"}},
        {"command": "sketch.line3d", "params": {"points": [[0, 0, 0], [20, 0, 4], [20, 20, 0], [0, 20, 4], [0, 0, 0]]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let sk = app.session.doc.features.last().unwrap().id;
    let st = app.session.model.state();
    let ss = st.sketch(sk).unwrap();
    assert!(ss.profiles_3d.is_empty(), "no planar loop");
    let line = ss.sketch.wires[1].id.clone();
    let mut d = start(&mut app, vec![], "surface.patch");
    d.inputs[0].items = vec![Sel::SketchCurve { id: line, sketch: Some(sk) }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1, json!({"sketch": sk, "profiles_3d": [0]}), "the loop the line bounds");
    app.session.execute(&cmds[0].0, &cmds[0].1).unwrap();
    let st = app.session.model.state();
    assert!(st.bodies.len() == 1 && st.bodies[0].body.face_count() == 1);
    // Edited after a flat triangle took index 0, the Patch shows the saddle's four curves, and
    // keeps the saddle on OK.
    let patch = app.session.doc.features.last().unwrap().clone();
    for (cmd, params) in [
        ("sketch.edit", json!({"sketch": sk})),
        ("sketch.line3d", json!({"points": [[40, 0, 0], [50, 0, 0], [40, 0, 10], [40, 0, 0]]})),
        ("sketch.finish", json!({})),
        ("timeline.rollback", json!({})),
    ] {
        app.session.execute(cmd, &params).unwrap();
    }
    let d = crate::dialogs::for_feature(&app, patch.id, None).unwrap();
    assert_eq!(d.inputs[0].items.len(), 4, "{:?}", d.inputs[0].items);
    let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(p["params"]["profiles_3d"], json!([1]), "{p}");
    app.session.execute(&edit, &p).unwrap();
    assert_eq!(app.session.doc.feature(patch.id).unwrap().kind, patch.kind);
    // Its two high corners moved down, the saddle is a flat square, listed before the triangle or
    // after it. Shown in the dialog and left as it is, OK keeps the patch as it was saved, and bent
    // again it is the saddle's patch still (a flat loop saved by its index is refused once bent).
    let bend = |app: &mut SolveApp, z: f64| {
        let wires = app.session.model.state().sketch(sk).unwrap().sketch.wires.iter().map(|w| w.id.clone()).collect::<Vec<_>>();
        for (cmd, params) in [
            ("sketch.edit", json!({"sketch": sk})),
            ("sketch.move3d", json!({"wire": wires[0], "index": 1, "to": [20, 0, z]})),
            ("sketch.move3d", json!({"wire": wires[2], "index": 1, "to": [0, 20, z]})),
            ("sketch.finish", json!({})),
            ("timeline.rollback", json!({})),
        ] {
            app.session.execute(cmd, &params).unwrap();
        }
    };
    bend(&mut app, 0.0);
    assert_eq!(app.session.model.state().sketch(sk).unwrap().profiles_3d.len(), 2, "the square and the triangle");
    let d = crate::dialogs::for_feature(&app, patch.id, None).unwrap();
    assert_eq!(d.inputs[0].items.len(), 4, "{:?}", d.inputs[0].items);
    let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&edit, &p).unwrap();
    assert_eq!(app.session.doc.feature(patch.id).unwrap().kind, patch.kind);
    bend(&mut app, 4.0);
    let result = app.session.model.result(patch.id).unwrap();
    assert!(result.error.is_none(), "{:?}", result.error);
    // A 3D line across the saddle makes two flat triangles of its curves and leaves no loop that is
    // the patch's own: the dialog shows no boundary to turn into those triangles on OK.
    for (cmd, params) in [
        ("sketch.edit", json!({"sketch": sk})),
        ("sketch.line3d", json!({"points": [[0, 0, 0], [20, 20, 0]]})),
        ("sketch.finish", json!({})),
        ("timeline.rollback", json!({})),
    ] {
        app.session.execute(cmd, &params).unwrap();
    }
    let d = crate::dialogs::for_feature(&app, patch.id, None).unwrap();
    assert!(d.inputs[0].items.is_empty(), "{:?}", d.inputs[0].items);
    assert!(apply_commands(&app, &d).is_err(), "the boundary is to be picked again");
}

#[test]
fn editing_a_patch_on_3d_loops_keeps_the_order_they_were_picked_in() {
    // #35243: a Patch on two 3D loops, picked second loop first, comes back into the dialog and is
    // confirmed unchanged: it must send the same `profiles_3d`, in the stored order (the bodies'
    // names follow it), not the sketch's.
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY"}},
        {"command": "sketch.options", "params": {"sketch_3d": true}},
        {"command": "sketch.line3d", "params": {"points": [[0, 0, 0], [10, 0, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[10, 0, 10], [10, 10, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[10, 10, 10], [0, 10, 0]]}},
        {"command": "sketch.line3d", "params": {"points": [[0, 10, 0], [0, 0, 0]]}},
        {"command": "sketch.line3d", "params": {"points": [[30, 0, 0], [40, 0, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[40, 0, 10], [40, 10, 10]]}},
        {"command": "sketch.line3d", "params": {"points": [[40, 10, 10], [30, 10, 0]]}},
        {"command": "sketch.line3d", "params": {"points": [[30, 10, 0], [30, 0, 0]]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let sk = app.session.doc.features.last().unwrap().id;
    let st = app.session.model.state();
    let ss = st.sketch(sk).unwrap();
    assert_eq!(ss.profiles_3d.len(), 2, "two separate planar 3D loops");
    let curve_of = |loop_index: usize| ss.profiles_3d[loop_index].outer_curves[0].clone();
    let (first, second) = (curve_of(0), curve_of(1));
    let mut d = start(&mut app, vec![], "surface.patch");
    d.inputs[0].items = vec![Sel::SketchCurve { id: second, sketch: Some(sk) }, Sel::SketchCurve { id: first, sketch: Some(sk) }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1, json!({"sketch": sk, "profiles_3d": [1, 0]}), "the loops in the order they were picked");
    app.session.execute(&cmds[0].0, &cmds[0].1).unwrap();
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    let again = apply_commands(&app, &back).unwrap();
    assert_eq!(again[0].1["params"], cmds[0].1, "an unchanged edit sends the same loops in the same order");
}

#[test]
fn split_body_by_a_planar_face_follows_edits_and_reopens_on_the_saved_body() {
    for surface in [false, true] {
        for moved in [false, true] {
            let mut app = app_with(json!([
                {"command":"component.create","params":{"name":"Part","grounded":false}},
                {"command":"parameters.add","params":{"name":"tool_height","expression":"6 mm"}},
                {"command":"solid.box","params":{"length":20,"width":20,"height":20,"body_name":"Target"}},
                // An earlier face moves onto the original pick after the tool moves away.
                {"command":"solid.box","params":{"length":30,"width":30,"height":"16 mm - tool_height","corner":[-5,-5,0],"operation":"new","body_name":"Decoy"}}
            ]));
            if surface {
                for (command, params) in [
                    ("construct.plane.offset", json!({"base":"XY","offset":"tool_height","name":"CutPlane"})),
                    ("sketch.create", json!({"plane":"CutPlane","name":"ToolOutline"})),
                    ("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[25,25]})),
                    ("sketch.finish", json!({})),
                    ("surface.patch", json!({"sketch":"ToolOutline","body_name":"Tool"})),
                ] {
                    app.session.execute(command, &params).unwrap();
                }
            } else {
                app.session
                    .execute(
                        "solid.box",
                        &json!({"length":30,"width":30,"height":"tool_height","corner":[-5,-5,0],"operation":"new","body_name":"Tool"}),
                    )
                    .unwrap();
            }
            let index = app
                .session
                .model
                .state()
                .body("Tool")
                .unwrap()
                .body
                .faces(0.01)
                .unwrap()
                .into_iter()
                .find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99) && (face.centroid.z - 6.0).abs() < 1e-8)
                .unwrap()
                .index;
            if moved {
                app.session.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[0,0,-20]})).unwrap();
            }
            let frame = app.session.active_component_frame();
            let point = solidcraft_engine::doc::apply_point(&frame, Vec3::new(-2.0, -2.0, 6.0));
            let d = start(&mut app, vec![Sel::Body { name: "Target".into() }, Sel::Face { body: "Tool".into(), index, point }], "solid.split_body");
            let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
            let split = app.session.execute(&command, &params).unwrap()["feature"].as_u64().unwrap();
            let volumes = |app: &SolveApp| {
                let state = app.session.model.state();
                ["Target", "Target (1)"].map(|name| solidcraft_engine::kernel::measure(&state.body(name).unwrap().body).unwrap().volume)
            };
            let assert_volumes = |app: &SolveApp, expected: [f64; 2]| {
                assert!(
                    app.session.model.results.iter().all(|r| r.error.is_none()),
                    "surface={surface}, moved={moved}, expected={expected:?}: {:?}",
                    app.session.model.results
                );
                let actual = volumes(app);
                assert!(actual.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "surface={surface}, moved={moved}: {actual:?}");
            };
            // Keep the plane split's positive side in Target, including after edits.
            assert_volumes(&app, [5600.0, 2400.0]);
            app.session.execute("parameters.change", &json!({"name":"tool_height","expression":"10 mm"})).unwrap();
            assert_volumes(&app, [4000.0, 4000.0]);

            app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
            app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
            app.edit_feature(split);
            let d = app.dialog.as_ref().unwrap();
            let expected = solidcraft_engine::doc::apply_point(&frame, Vec3::new(-2.0, -2.0, 10.0));
            assert!(
                matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, point, .. }] if body == "Tool" && point.dist(expected) < 1e-6),
                "restore the moved tool, not the earlier coincident face: {:?}",
                d.inputs[1].items
            );
            let d = app.dialog.take().unwrap();
            crate::dialogs::run_dialog(&mut app, &d).unwrap();
            app.editing_state = None;
            assert_eq!(app.session.doc.marker, None);
            assert_volumes(&app, [4000.0, 4000.0]);
            app.session.execute("parameters.change", &json!({"name":"tool_height","expression":"12 mm"})).unwrap();
            assert_volumes(&app, [3200.0, 4800.0]);
        }
    }
}

#[test]
fn split_body_by_a_planar_tool_in_another_component_follows_its_placement() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":20,"width":20,"height":20,"body_name":"Target"}},
        {"command":"solid.box","params":{"length":30,"width":30,"height":10,"corner":[-5,-5,0],"operation":"new","body_name":"Decoy"}},
        {"command":"component.create","params":{"name":"ToolPart","grounded":false}},
        {"command":"solid.box","params":{"length":30,"width":30,"height":6,"corner":[-5,-5,0],"operation":"new","body_name":"Tool"}},
        {"command":"occurrence.move","params":{"occurrence":"ToolPart:1","translate":[0,0,4]}},
        {"command":"component.activate","params":{"component":0}}
    ]));
    let index = app
        .session
        .model
        .state()
        .body("Tool")
        .unwrap()
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99))
        .unwrap()
        .index;
    let d = start(
        &mut app,
        vec![Sel::Body { name: "Target".into() }, Sel::Face { body: "Tool".into(), index, point: Vec3::new(-2.0, -2.0, 10.0) }],
        "solid.split_body",
    );
    let (command, params) = apply_commands(&app, &d).unwrap().remove(0);
    app.session.execute(&command, &params).unwrap();
    let check = |app: &SolveApp, expected: [f64; 2]| {
        assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
        let state = app.session.model.state();
        let volumes = ["Target", "Target (1)"].map(|name| solidcraft_engine::kernel::measure(&state.body(name).unwrap().body).unwrap().volume);
        assert!(volumes.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{volumes:?}");
    };
    check(&app, [4000.0, 4000.0]);
    app.session.execute("occurrence.move", &json!({"occurrence":"ToolPart:1","translate":[0,0,2]})).unwrap();
    check(&app, [3200.0, 4800.0]);
}

#[test]
fn split_body_edit_keeps_the_side_names_of_saved_planes_and_surface_tools() {
    for surface_tool in [false, true] {
        let mut app = app_with(json!([
            {"command":"solid.box","params":{"length":20,"width":20,"height":20,"body_name":"Target"}},
            {"command":"solid.box","params":{"length":30,"width":30,"height":6,"corner":[-5,-5,0],"operation":"new","body_name":"Tool"}}
        ]));
        let params = if surface_tool {
            json!({"body":"Target","tool":{"body":"Tool","point":[-2,-2,6]}})
        } else {
            json!({"body":"Target","plane":{"origin":[-2,-2,6],"normal":[0,0,1]}})
        };
        let split = app.session.execute("solid.split_body", &params).unwrap()["feature"].as_u64().unwrap();
        app.session = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&app.session.doc.to_json()).unwrap());
        app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        let volumes = |app: &SolveApp| {
            let state = app.session.model.state();
            ["Target", "Target (1)"].map(|name| solidcraft_engine::kernel::measure(&state.body(name).unwrap().body).unwrap().volume)
        };
        let before = volumes(&app);
        app.edit_feature(split);
        let d = app.dialog.take().unwrap();
        crate::dialogs::run_dialog(&mut app, &d).unwrap();
        app.editing_state = None;
        assert_eq!(app.session.doc.marker, None);
        assert!(volumes(&app).iter().zip(before).all(|(a, b)| (a - b).abs() < 1e-6), "surface_tool={surface_tool}");
        app.session.execute("timeline.edit", &json!({"feature":"Box2","set":{"height":"10"}})).unwrap();
        let expected = if surface_tool { [4000.0, 4000.0] } else { [5600.0, 2400.0] };
        assert!(volumes(&app).iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "a saved explicit plane stays fixed");
    }
}

#[test]
fn split_body_edit_preserves_an_offset_plane_between_the_saved_sides() {
    use solidcraft_engine::doc::{FeatureKind, PlaneRef};

    let mut app = app_with(json!([
        {"command":"solid.box","params":{"corner":[0,0,0],"length":10,"width":4,"height":5,"body_name":"Block"}},
        {"command":"parameters.add","params":{"name":"trim_end","expression":"7 mm"}},
        {"command":"construct.plane.offset","params":{"base":"YZ","offset":2,"name":"Start"}}
    ]));
    let params = json!({
        "body":"Block","trim_planes":["Start",{"origin":[7,0,0],"normal":[1,0,0]}],"trim_piece":{"sides":[true,false]}
    });
    let id = app.session.execute("solid.split_body", &params).unwrap()["feature"].as_u64().unwrap();
    // A saved design can carry an offset directly, without a construction feature to pick.
    let FeatureKind::Split { plane_trim: Some(trim), .. } = &mut app.session.doc_mut().feature_mut(id).unwrap().kind else { panic!() };
    trim.planes[1] = PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "YZ".into() }), distance: "trim_end".into() };
    let saved = trim.clone();
    app.session.refresh();
    app.edit_feature(id);
    let d = app.dialog.take().unwrap();
    assert_eq!(d.inputs[1].items.len(), 2);
    let preview = crate::dialogs::preview_commands(&app, &d).unwrap();
    assert_eq!(app.session.preview(&preview).unwrap().after.bodies.len(), 3);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    let FeatureKind::Split { plane_trim: Some(trim), .. } = &app.session.doc.feature(id).unwrap().kind else { panic!() };
    assert_eq!(trim, &saved);
    app.session.execute("parameters.change", &json!({"name":"trim_end","expression":"8 mm"})).unwrap();
    let state = app.session.model.state();
    let bounds = state.body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.min.x - 2.0).abs() < 1e-6 && (bounds.max.x - 8.0).abs() < 1e-6, "{bounds:?}");
}

#[test]
fn split_body_edit_preserves_the_saved_name_point_in_a_placed_component() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"solid.box","params":{"length":20,"width":20,"height":20,"body_name":"Target"}},
        {"command":"construct.plane.offset","params":{"base":"XY","offset":6,"name":"CutPlane"}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[20,30,40]}}
    ]));
    let reply = app.session.execute("solid.split_body", &json!({"body":"Target","plane":"CutPlane","keep_name_at":[22,32,42]})).unwrap();
    let feature = reply["feature"].as_u64().unwrap();
    let check = |app: &crate::SolveApp| {
        let solidcraft_engine::doc::FeatureKind::Split { keep_name_at: Some(at), .. } = &app.session.doc.feature(feature).unwrap().kind else {
            panic!("the split retains its body-local name selector")
        };
        assert_eq!(at.0, Vec3::new(2.0, 2.0, 2.0));
        let state = app.session.model.state();
        let named = state.body("Target").unwrap();
        let volume = solidcraft_engine::kernel::measure(&named.body).unwrap().volume;
        assert!((volume - 2400.0).abs() < 1e-6, "the selected piece keeps the original name: {volume}");
    };
    check(&app);
    app.session.execute("occurrence.move", &json!({"occurrence":"Part:1","translate":[3,4,5]})).unwrap();
    app.edit_feature(feature);
    let d = app.dialog.take().unwrap();
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert_eq!(app.session.doc.marker, None);
    check(&app);
}

#[test]
fn split_body_keeps_all_pieces_from_several_planes_and_reopens_the_plane_list() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"corner":[0,0,0],"length":20,"width":10,"height":10,"body_name":"Target"}},
        {"command":"construct.plane.offset","params":{"base":"YZ","offset":5,"name":"First Cut"}},
        {"command":"construct.plane.offset","params":{"base":"YZ","offset":10,"name":"Middle Cut"}},
        {"command":"construct.plane.offset","params":{"base":"YZ","offset":15,"name":"Last Cut"}}
    ]));
    let names = ["First Cut", "Middle Cut", "Last Cut"];
    let ids = names.map(|name| app.session.doc.find_feature(name).unwrap().id);
    let planes: [Sel; 3] = std::array::from_fn(|i| Sel::Plane { name: names[i].into(), feature: Some(ids[i]) });
    let keys: [String; 3] = std::array::from_fn(|i| Sel::pick_key(names[i], Some(ids[i])));
    let target = Sel::Body { name: "Target".into() };
    let mut d = start(&mut app, vec![target, planes[0].clone(), planes[1].clone()], "solid.split_body");
    assert_eq!(d.inputs[1].items, planes[..2]);
    d.active = 1;
    d.pick(&app.session, planes[0].clone());
    let single = crate::dialogs::apply_commands(&app, &d).unwrap();
    assert_eq!(single[0].1, json!({"body":"Target","plane":keys[1]}));
    d.pick(&app.session, planes[2].clone());
    let commands = crate::dialogs::apply_commands(&app, &d).unwrap();
    assert_eq!(commands.as_slice(), &[("solid.split_body".into(), json!({"body":"Target","trim_planes":keys[1..]}))]);
    let count = app.session.doc.features.len();
    let made = app.session.execute(&commands[0].0, &commands[0].1).unwrap();
    assert_eq!(app.session.doc.features.len(), count + 1);
    assert_eq!(app.session.model.state().bodies.len(), 3);

    app.dialog = None;
    app.edit_feature(made["feature"].as_u64().unwrap());
    let mut edit = app.dialog.take().unwrap();
    assert!(matches!(edit.kind, crate::dialogs::Kind::Split { trim: false, .. }));
    assert_eq!(edit.inputs[1].items, planes[1..]);
    edit.active = 1;
    edit.remove_listed(&app.session, 1, 0, &planes[1]);
    let remaining = crate::dialogs::apply_commands(&app, &edit).unwrap();
    assert_eq!(remaining[0].1["params"], json!({"body":"Target","trim_planes":[keys[2]]}));
    edit.pick(&app.session, planes[0].clone());
    let changed = crate::dialogs::apply_commands(&app, &edit).unwrap();
    assert_eq!(changed[0].1["params"], json!({"body":"Target","trim_planes":[keys[2],keys[0]]}));
    crate::dialogs::run_dialog(&mut app, &edit).unwrap();
    assert_eq!(app.session.doc.features.len(), count + 1);
    assert_eq!(app.session.model.state().bodies.len(), 3);
}

#[test]
fn split_body_reselecting_the_same_crossing_planes_keeps_piece_names_in_order() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"corner":[-5,-5,-5],"length":10,"width":10,"height":10,"body_name":"Target"}}
    ]));
    let params = json!({"body":"Target","trim_planes":["XY","XZ"]});
    let split = app.session.execute("solid.split_body", &params).unwrap();
    assert_eq!(app.session.model.state().bodies.len(), 4);
    app.edit_feature(split["feature"].as_u64().unwrap());
    let mut edit = app.dialog.take().unwrap();
    edit.active = 1;
    let first = edit.inputs[1].items[0].clone();
    edit.remove_listed(&app.session, 1, 0, &first);
    edit.pick(&app.session, first);
    let commands = crate::dialogs::apply_commands(&app, &edit).unwrap();
    assert_eq!(commands[0].1["params"], params);
}

#[test]
fn split_body_a_face_pick_replaces_all_plane_tools_and_a_plane_replaces_the_face() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":20,"width":10,"height":10,"body_name":"Target"}}
    ]));
    let plane = |name: &str| Sel::Plane { name: name.into(), feature: None };
    let face = Sel::Face { body: "Target".into(), index: 0, point: Vec3::new(0.0, 0.0, 0.0) };
    let mut d = start(&mut app, vec![Sel::Body { name: "Target".into() }, plane("XY"), plane("XZ")], "solid.split_body");
    d.active = 1;
    d.pick(&app.session, face.clone());
    assert_eq!(d.inputs[1].items, std::slice::from_ref(&face));
    assert!(!d.inputs[1].multi);
    d.take_box(&app.session, vec![Sel::Body { name: "Target".into() }, plane("XY"), face.clone(), plane("XZ")], false);
    assert_eq!(d.inputs[1].items, [plane("XY"), plane("XZ")]);
    d.take_box(&app.session, vec![face.clone(), plane("YZ")], true);
    assert_eq!(d.inputs[1].items, [face]);
    d.pick(&app.session, plane("YZ"));
    assert_eq!(d.inputs[1].items, [plane("YZ")]);
    d.pick(&app.session, plane("XY"));
    assert_eq!(d.inputs[1].items, [plane("XY")]);
    assert!(!d.inputs[1].multi);
    d.prepare_add_pick(&app.session, &plane("XZ"));
    d.pick(&app.session, plane("XZ"));
    assert_eq!(d.inputs[1].items, [plane("XY"), plane("XZ")]);
}

/// #6422: a plain pick of the body to split is one body, as before. The add key and a box pick
/// several, which one OK splits with the same plane.
#[test]
fn split_body_takes_several_bodies_with_the_add_key_or_a_box() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":20,"width":10,"height":10,"body_name":"Left"}},
        {"command":"solid.box","params":{"corner":[30,0,0],"length":20,"width":10,"height":10,"body_name":"Right"}},
        {"command":"construct.plane.offset","params":{"base":"XY","offset":4,"name":"Cut"}}
    ]));
    let body = |name: &str| Sel::Body { name: name.into() };
    let (left, right) = (body("Left"), body("Right"));
    let mut d = start(&mut app, vec![], "solid.split_body");
    d.active = 0;
    d.pick(&app.session, left.clone());
    assert_eq!((d.inputs[0].items.as_slice(), d.active), (std::slice::from_ref(&left), 1), "one body, then the tool");
    d.active = 0;
    d.pick(&app.session, right.clone());
    assert_eq!(d.inputs[0].items, std::slice::from_ref(&right), "a plain pick replaces it");
    d.active = 0;
    d.take_box(&app.session, vec![left.clone(), right.clone()], false);
    assert_eq!(d.inputs[0].items, [left.clone(), right.clone()]);

    let mut d = start(&mut app, vec![], "solid.split_body");
    d.active = 0;
    for pick in [&left, &right] {
        d.prepare_add_pick(&app.session, pick);
        d.pick(&app.session, pick.clone());
    }
    assert_eq!((d.inputs[0].items.as_slice(), d.active), ([left.clone(), right.clone()].as_slice(), 0));
    d.active = 1;
    d.pick(&app.session, right.clone());
    assert!(d.inputs[1].items.is_empty(), "a body it splits is no tool");
    d.pick(&app.session, Sel::Plane { name: "Cut".into(), feature: None });
    let (_, p) = crate::dialogs::apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((&p["body"], &p["more_bodies"]), (&json!("Left"), &json!(["Right"])), "{p}");
    // Keep One Piece is about one body: the switch keeps the first, a box or the add key takes no
    // more, and a list that got there some other way is refused.
    let mut one = d.clone();
    crate::dialogs::split_trim::set_trim(&mut one, true);
    assert_eq!(one.inputs[0].items, std::slice::from_ref(&left));
    one.active = 0;
    one.prepare_add_pick(&app.session, &right);
    one.pick(&app.session, right.clone());
    assert_eq!(one.inputs[0].items, std::slice::from_ref(&right), "the add key replaces it");
    one.active = 0;
    one.take_box(&app.session, vec![left.clone(), right.clone()], false);
    assert_eq!(one.inputs[0].items.len(), 1, "{:?}", one.inputs[0].items);
    one.inputs[0].items = vec![left.clone(), right.clone()];
    one.inputs[1].items = vec![Sel::Plane { name: "Cut".into(), feature: None }];
    let refused = crate::dialogs::apply_commands(&app, &one).unwrap_err();
    assert_eq!(refused, crate::tr!("ui.split_body.trim.one_body"));
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    assert_eq!(app.session.model.state().bodies.len(), 4);
    app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(app.session.model.state().bodies.len(), 2);

    // A saved split is one body's: the add key picks another body in its place.
    let split = app.session.execute("solid.split_body", &json!({"body":"Left","plane":"Cut"})).unwrap();
    app.edit_feature(split["feature"].as_u64().unwrap());
    let mut d = app.dialog.take().unwrap();
    d.active = 0;
    d.prepare_add_pick(&app.session, &right);
    d.pick(&app.session, right.clone());
    assert_eq!(d.inputs[0].items, [right]);
}

#[test]
fn split_body_by_a_curved_face_sends_it_as_a_tool() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 30, "height": 20}},
        {"command": "solid.cylinder", "params": {"diameter": 20, "height": 40, "base": [20, 15, -10], "operation": "new"}}
    ]));
    let st = app.session.model.state();
    let cyl = st.bodies.iter().find(|b| b.name != "Body1").unwrap();
    let m = cyl.mesh();
    // A point on the round side.
    let p = Vec3::new(30.0, 15.0, 5.0);
    let t = m.triangles.iter().position(|t| crate::dialogs::point_tri_dist(p, m.tri(t).unwrap()) < 0.3).unwrap();
    let side = Sel::Face { body: cyl.name.clone(), index: m.tri_face[t] as usize, point: p };
    drop(st);
    let mut d = start(&mut app, vec![], "solid.split_body");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![side];
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert!(p["tool"]["point"].is_array() && p.get("plane").is_none(), "{p}");
}

/// #9305: the Split Body panel cuts with a surface body's picked faces as they are, or with the
/// whole surface body. A 10 mm cube from (0, 0, 5), and a sheet of two faces across it: y = 5
/// for x -3…5, then rising 1 in 2 to (13, 9), 20 mm high. "Whole body" sends the tool
/// face alone; "Picked faces" sends the other face too, and the cube splits into
/// 437.5 and 562.5 mm³ (the first face extended would halve it). Editing the split shows the
/// choice and the other face again, and running it keeps the parts.
#[test]
fn split_body_panel_sends_picked_faces_or_the_whole_surface_body() {
    use crate::dialogs::{Kind, SPLIT_TOOL_FACES};
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}}
    ]));
    app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Bend"})).unwrap();
    let curves = app.session.execute("sketch.line", &json!({"points": [[-3, 5], [5, 5], [13, 9]]})).unwrap()["created"]["curves"].clone();
    app.session.execute("sketch.finish", &json!({})).unwrap();
    app.session.execute("surface.extrude", &json!({"sketch": "Bend", "curves": curves, "distance": 20, "body_name": "Sheet"})).unwrap();
    let pick = |app: &SolveApp, p: Vec3| {
        let st = app.session.model.state();
        let index = solidcraft_engine::doc::appearance::face_index_at(st.body("Sheet").unwrap(), p).unwrap();
        Sel::Face { body: "Sheet".into(), index, point: p }
    };
    let first = pick(&app, Vec3::new(1.0, 5.0, 10.0));
    let second = pick(&app, Vec3::new(9.0, 7.0, 10.0));
    let Sel::Face { index: second_index, .. } = second.clone() else { panic!("a face") };
    let volumes = |app: &SolveApp| {
        let state = app.session.model.state();
        let mut v = ["Cube", "Cube (1)"].map(|name| solidcraft_engine::kernel::measure(&state.body(name).unwrap().body).unwrap().volume);
        v.sort_by(f64::total_cmp);
        v
    };
    let parts = |v: [f64; 2]| v.iter().zip([437.5, 562.5]).all(|(a, b)| (a - b).abs() < 1e-6);

    let mut d = start(&mut app, vec![Sel::Body { name: "Cube".into() }, first], "solid.split_body");
    d.kind = Kind::Split { sheet: 2, trim: false };
    let p = apply_commands(&app, &d).unwrap().remove(0).1;
    assert_eq!((p["tool_sheet"].as_str(), p.get("tool_faces")), (Some("body"), None), "{p}");
    d.kind = Kind::Split { sheet: 1, trim: false };
    let mut more = crate::selection::SelInput::new(SPLIT_TOOL_FACES, crate::selection::FACES, true);
    more.items = vec![second];
    d.inputs.push(more);
    let (command, p) = apply_commands(&app, &d).unwrap().remove(0);
    let sent: Vec<f64> = p["tool_faces"][0].as_array().unwrap().iter().filter_map(serde_json::Value::as_f64).collect();
    assert_eq!((p["tool_sheet"].as_str(), sent), (Some("faces"), vec![9.0, 7.0, 10.0]), "{p}");
    let split = app.session.execute(&command, &p).unwrap()["feature"].as_u64().unwrap();
    assert!(parts(volumes(&app)), "{:?}", volumes(&app));

    app.edit_feature(split);
    let d = app.dialog.take().unwrap();
    assert!(matches!(d.kind, Kind::Split { sheet: 1, trim: false }));
    let refilled = d.inputs.iter().find(|inp| inp.label == SPLIT_TOOL_FACES).map(|inp| inp.items.clone()).unwrap_or_default();
    assert!(matches!(refilled.as_slice(), [Sel::Face { index, .. }] if *index == second_index), "{refilled:?}");
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    app.editing_state = None;
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    assert!(parts(volumes(&app)), "{:?}", volumes(&app));
}

/// #13303: with "Whole body", the Split Body panel takes more surface bodies, picked
/// several at once. A 10 mm cube from (0, 0, 5), and flat surfaces at x = 3 (the tool), x = 8
/// and y = 6, each 20 mm high across it. A face picked on the tool's own body is not sent again.
/// The cube splits into slabs 3, 5 and 2 mm wide along x, each cut 6 and 4 mm along y, 10 mm
/// high: 180, 120, 300, 200, 120 and 80 mm³.
/// Editing the split shows the choice and the other bodies again, and running it keeps the parts.
#[test]
fn split_body_panel_sends_several_whole_surface_bodies() {
    use crate::dialogs::{Kind, SPLIT_TOOL_BODIES};
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}}
    ]));
    for (name, a, b) in [("AtX3", [3, -5], [3, 15]), ("AtX8", [8, -5], [8, 15]), ("AtY6", [-5, 6], [15, 6])] {
        app.session.execute("sketch.create", &json!({"plane": "XY", "name": name})).unwrap();
        let curves = app.session.execute("sketch.line", &json!({"points": [a, b]})).unwrap()["created"]["curves"].clone();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.session.execute("surface.extrude", &json!({"sketch": name, "curves": curves, "distance": 20, "body_name": name})).unwrap();
    }
    let point = Vec3::new(3.0, 2.0, 10.0);
    let tool = {
        let st = app.session.model.state();
        let index = solidcraft_engine::doc::appearance::face_index_at(st.body("AtX3").unwrap(), point).unwrap();
        Sel::Face { body: "AtX3".into(), index, point }
    };
    let volumes = |app: &SolveApp| {
        let state = app.session.model.state();
        let mut v: Vec<f64> =
            state.bodies.iter().filter(|b| b.name.starts_with("Cube")).map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let want = [80.0, 120.0, 120.0, 180.0, 200.0, 300.0];
    let parts = |v: Vec<f64>| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);

    let mut d = start(&mut app, vec![Sel::Body { name: "Cube".into() }, tool.clone()], "solid.split_body");
    d.kind = Kind::Split { sheet: 2, trim: false };
    let mut more = crate::selection::SelInput::new(SPLIT_TOOL_BODIES, crate::selection::BODIES, true);
    more.items = vec![Sel::Body { name: "AtX8".into() }, tool, Sel::Body { name: "AtY6".into() }];
    d.inputs.push(more);
    let (command, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((p["tool_sheet"].as_str(), &p["tool_bodies"]), (Some("body"), &json!(["AtX8", "AtY6"])), "{p}");
    let split = app.session.execute(&command, &p).unwrap()["feature"].as_u64().unwrap();
    assert!(parts(volumes(&app)), "{:?}", volumes(&app));

    app.edit_feature(split);
    let d = app.dialog.take().unwrap();
    assert!(matches!(d.kind, Kind::Split { sheet: 2, trim: false }));
    let refilled = d.inputs.iter().find(|inp| inp.label == SPLIT_TOOL_BODIES).map(|inp| inp.items.clone()).unwrap_or_default();
    assert_eq!(refilled, vec![Sel::Body { name: "AtX8".into() }, Sel::Body { name: "AtY6".into() }]);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    app.editing_state = None;
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    assert!(parts(volumes(&app)), "{:?}", volumes(&app));
}

/// Split Body's Splitting tool takes a whole surface body, picked in the browser or with the body
/// filter, as a face of it with "Whole body" does, and more surface bodies with it. The
/// cube and surfaces of `split_body_panel_sends_several_whole_surface_bodies`, and a bent sheet
/// whose first face extended would halve the cube: picked whole, it cuts 437.5 and 562.5 mm³ off
/// as its two faces do. A solid picked whole cuts along its faces (#2588): `Corner` reaches 3 mm
/// along x, 4 along y and 3 down into the cube, 36 mm³. The body being split is refused when
/// picked, and on OK.
#[test]
fn split_body_panel_takes_a_whole_surface_body_as_its_tool() {
    use crate::dialogs::{Kind, SPLIT_TOOL_BODIES};
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"corner": [0, 0, 5], "length": 10, "width": 10, "height": 10, "body_name": "Cube"}},
        {"command": "solid.box", "params": {"corner": [30, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": "Block"}}
    ]));
    for (name, points) in [("AtX3", json!([[3, -5], [3, 15]])), ("AtX8", json!([[8, -5], [8, 15]])), ("AtY6", json!([[-5, 6], [15, 6]]))] {
        app.session.execute("sketch.create", &json!({"plane": "XY", "name": name})).unwrap();
        let curves = app.session.execute("sketch.line", &json!({"points": points})).unwrap()["created"]["curves"].clone();
        app.session.execute("sketch.finish", &json!({})).unwrap();
        app.session.execute("surface.extrude", &json!({"sketch": name, "curves": curves, "distance": 20, "body_name": name})).unwrap();
    }
    app.session.execute("sketch.create", &json!({"plane": "XY", "name": "Bend"})).unwrap();
    let curves = app.session.execute("sketch.line", &json!({"points": [[-3, 5], [5, 5], [13, 9]]})).unwrap()["created"]["curves"].clone();
    app.session.execute("sketch.finish", &json!({})).unwrap();
    app.session.execute("surface.extrude", &json!({"sketch": "Bend", "curves": curves, "distance": 20, "body_name": "Bend"})).unwrap();
    let volumes = |app: &SolveApp| {
        let state = app.session.model.state();
        let mut v: Vec<f64> =
            state.bodies.iter().filter(|b| b.name.starts_with("Cube")).map(|b| solidcraft_engine::kernel::measure(&b.body).unwrap().volume).collect();
        v.sort_by(f64::total_cmp);
        v
    };
    let near = |v: Vec<f64>, want: &[f64]| v.len() == want.len() && v.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
    // The tool picked as a body, as the browser does with the Splitting tool active.
    let tool_pick = |app: &mut SolveApp, name: &str| {
        let mut d = start(app, vec![Sel::Body { name: "Cube".into() }], "solid.split_body");
        d.active = 1;
        d.pick(&app.session, Sel::Body { name: name.into() });
        d
    };

    let mut switched = tool_pick(&mut app, "Bend");
    switched.active = 1;
    let planes = ["XY", "XZ"].map(|name| Sel::Plane { name: name.into(), feature: None });
    for plane in &planes {
        switched.prepare_add_pick(&app.session, plane);
        switched.pick(&app.session, plane.clone());
    }
    // The body it splits is refused as its own tool, which leaves the planes picked.
    switched.pick(&app.session, Sel::Body { name: "Cube".into() });
    assert_eq!(switched.inputs[1].items, planes);
    switched.pick(&app.session, Sel::Body { name: "Bend".into() });
    assert_eq!(switched.inputs[1].items, [Sel::Body { name: "Bend".into() }]);

    // The body it splits is refused, saying why, and the tool stays empty.
    let why = crate::tr!("ui.split_body.tool_body_itself").to_string();
    let d = tool_pick(&mut app, "Cube");
    assert!(d.inputs[1].items.is_empty(), "{:?}", d.inputs[1].items);
    assert_eq!(d.error.as_deref(), Some(why.as_str()));
    let mut forced = d.clone();
    forced.inputs[1].items = vec![Sel::Body { name: "Cube".into() }];
    assert_eq!(apply_commands(&app, &forced).err(), Some(why), "on OK");

    // A solid picked whole cuts along its faces.
    app.session
        .execute("solid.box", &json!({"corner": [7, 6, 12], "length": 5, "width": 5, "height": 5, "operation": "new", "body_name": "Corner"}))
        .unwrap();
    let d = tool_pick(&mut app, "Corner");
    assert_eq!((d.inputs[1].items.as_slice(), d.error.as_deref()), ([Sel::Body { name: "Corner".into() }].as_slice(), None));
    let (command, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((p["tool"]["body"].as_str(), p["tool_sheet"].as_str()), (Some("Corner"), Some("body")), "{p}");
    app.session.execute(&command, &p).unwrap();
    assert!(near(volumes(&app), &[36.0, 964.0]), "{:?}", volumes(&app));
    app.session.execute("edit.undo", &json!({})).unwrap();
    app.session.execute("edit.undo", &json!({})).unwrap();

    // A bent sheet picked whole cuts with both its faces, whatever the Cut with choice says.
    let d = tool_pick(&mut app, "Bend");
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "Bend".into() }]);
    assert!(matches!(d.kind, Kind::Split { sheet: 0, trim: false }), "no default changes");
    let (command, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((p["tool"]["body"].as_str(), p["tool_sheet"].as_str(), p.get("tool_bodies")), (Some("Bend"), Some("body"), None), "{p}");
    app.session.execute(&command, &p).unwrap();
    assert!(near(volumes(&app), &[437.5, 562.5]), "{:?}", volumes(&app));
    app.session.execute("edit.undo", &json!({})).unwrap();
    assert!(near(volumes(&app), &[1000.0]), "{:?}", volumes(&app));

    // Picked whole, a surface body takes more surface bodies with it, its own name left out.
    let mut d = tool_pick(&mut app, "AtX3");
    let mut more = crate::selection::SelInput::new(SPLIT_TOOL_BODIES, crate::selection::BODIES, true);
    more.items = vec![Sel::Body { name: "AtX8".into() }, Sel::Body { name: "AtX3".into() }, Sel::Body { name: "AtY6".into() }];
    d.inputs.push(more);
    let (command, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((p["tool_sheet"].as_str(), &p["tool_bodies"]), (Some("body"), &json!(["AtX8", "AtY6"])), "{p}");
    let split = app.session.execute(&command, &p).unwrap()["feature"].as_u64().unwrap();
    let want = [80.0, 120.0, 120.0, 180.0, 200.0, 300.0];
    assert!(near(volumes(&app), &want), "{:?}", volumes(&app));

    // Edited, it shows as a face of the tool with "Whole body" and the other bodies.
    app.edit_feature(split);
    let d = app.dialog.take().unwrap();
    assert!(matches!(d.kind, Kind::Split { sheet: 2, trim: false }));
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Face { body, .. }] if body == "AtX3"), "{:?}", d.inputs[1].items);
    crate::dialogs::run_dialog(&mut app, &d).unwrap();
    app.editing_state = None;
    assert!(app.session.model.results.iter().all(|r| r.error.is_none()), "{:?}", app.session.model.results);
    assert!(near(volumes(&app), &want), "{:?}", volumes(&app));
}

/// Runs a primitive's dialog with `sels` pre-selected and returns the new body's centroid.
fn primitive_on(app: &mut SolveApp, sels: Vec<Sel>, id: &str, edit: impl FnOnce(&mut Dialog)) -> (serde_json::Value, Vec3) {
    let mut d = start(app, sels, id);
    edit(&mut d);
    let (cmd, p) = apply_commands(app, &d).unwrap().remove(0);
    let name = app.session.execute(&cmd, &p).unwrap()["created_bodies"][0].as_str().unwrap().to_string();
    let st = app.session.model.state();
    (p, st.body(&name).unwrap().mesh().measure().centroid)
}

/// The face of Body1 whose centre is at `c`, picked at `p`.
fn picked(app: &SolveApp, c: Vec3, p: Vec3) -> Sel {
    let Sel::Face { body, index, .. } = face(app, c) else { panic!("a face") };
    Sel::Face { body, index, point: p }
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 0.05
}

#[test]
fn primitives_go_on_the_picked_face() {
    // #580: a sphere (or any primitive) made with a face selected went to the origin.
    let mut app = boxed();
    let top = picked(&app, Vec3::new(20.0, 15.0, 20.0), Vec3::new(8.0, 10.0, 20.0));
    let (p, c) = primitive_on(&mut app, vec![top.clone()], "solid.sphere", |_| {});
    assert_eq!(p["center"], json!([8.0, 10.0, 20.0]), "{p}");
    assert!(near(c, Vec3::new(8.0, 10.0, 20.0)), "{c:?}");

    let (p, c) = primitive_on(&mut app, vec![top.clone()], "solid.cylinder", |_| {});
    assert_eq!(p["axis"], json!([0.0, 0.0, 1.0]), "standing on the top face: {p}");
    assert!(near(c, Vec3::new(8.0, 10.0, 30.0)), "{c:?}");

    // A box stands on the face, centred on the picked point across it. Sizes that are plain
    // lengths ("20 mm") give a plain corner.
    let (p, c) = primitive_on(&mut app, vec![top.clone()], "solid.box", |_| {});
    assert_eq!(p["corner"], json!([-2.0, 0.0, 20.0]), "{p}");
    assert!(near(c, Vec3::new(8.0, 10.0, 30.0)), "{c:?}");

    let (p, c) = primitive_on(&mut app, vec![top], "solid.torus", |_| {});
    assert_eq!(p["center"], json!([8.0, 10.0, 20.0]), "{p}");
    assert!(near(c, Vec3::new(8.0, 10.0, 20.0)), "{c:?}");
}

#[test]
fn a_box_stands_out_of_a_face_that_faces_down_an_axis() {
    let mut app = boxed();
    // The x = 0 side faces -X: the box goes the other way, away from the body.
    let side = picked(&app, Vec3::new(0.0, 15.0, 10.0), Vec3::new(0.0, 12.0, 8.0));
    let (_, c) = primitive_on(&mut app, vec![side.clone()], "solid.box", |_| {});
    assert!(near(c, Vec3::new(-10.0, 12.0, 8.0)), "{c:?}");
    // Sizes that are expressions stay expressions in the corner.
    app.session.execute("parameters.add", &json!({"name": "s", "expression": "6 mm"})).unwrap();
    let (p, c) = primitive_on(&mut app, vec![side.clone()], "solid.box", |d| {
        if let Kind::Primitive { fields, .. } = &mut d.kind {
            fields.iter_mut().for_each(|f| f.1 = "s".into());
        }
    });
    assert_eq!(p["corner"][0], json!("0 mm - (s)"), "{p}");
    assert!(near(c, Vec3::new(-3.0, 12.0, 8.0)), "{c:?}");
    // The cylinder's axis points out of the face.
    let (p, c) = primitive_on(&mut app, vec![side], "solid.cylinder", |_| {});
    assert_eq!(p["axis"], json!([-1.0, 0.0, 0.0]), "{p}");
    assert!(near(c, Vec3::new(-10.0, 12.0, 8.0)), "{c:?}");
}

/// A cone (#5641) stands on the picked face like the cylinder: its base on the face, its axis
/// out of it. The default is a full cone, whose centroid is a quarter of its height up.
#[test]
fn a_cone_stands_on_the_picked_face() {
    let mut app = boxed();
    let top = picked(&app, Vec3::new(20.0, 15.0, 20.0), Vec3::new(8.0, 10.0, 20.0));
    let (p, c) = primitive_on(&mut app, vec![top], "solid.cone", |_| {});
    assert_eq!((&p["base"], &p["axis"]), (&json!([8.0, 10.0, 20.0]), &json!([0.0, 0.0, 1.0])), "{p}");
    assert!(near(c, Vec3::new(8.0, 10.0, 25.0)), "{c:?}");
    let side = picked(&app, Vec3::new(0.0, 15.0, 10.0), Vec3::new(0.0, 12.0, 8.0));
    let (p, c) = primitive_on(&mut app, vec![side], "solid.cone", |_| {});
    assert_eq!(p["axis"], json!([-1.0, 0.0, 0.0]), "{p}");
    assert!(near(c, Vec3::new(-5.0, 12.0, 8.0)), "{c:?}");
}

#[test]
fn a_primitive_without_a_pick_or_with_its_position_cleared_stays_at_the_origin() {
    let mut app = boxed();
    let (p, c) = primitive_on(&mut app, vec![], "solid.sphere", |_| {});
    assert!(p.get("center").is_none(), "{p}");
    assert!(near(c, Vec3::ZERO), "{c:?}");
    let top = face(&app, Vec3::new(20.0, 15.0, 20.0));
    let (p, _) = primitive_on(&mut app, vec![top], "solid.sphere", |d| {
        if let Kind::Primitive { at, .. } = &mut d.kind {
            *at = None;
        }
    });
    assert!(p.get("center").is_none(), "{p}");
    // A vertex places it too.
    let v = Sel::Vertex { body: "Body1".into(), point: Vec3::new(40.0, 30.0, 20.0) };
    let (p, _) = primitive_on(&mut app, vec![v], "solid.sphere", |_| {});
    assert_eq!(p["center"], json!([40.0, 30.0, 20.0]), "{p}");
}

#[test]
fn patch_dialog_takes_continuity_and_points_and_brings_them_back() {
    // A tube with its top face taken off: the rim's edges, G1, through a point above it.
    let mut app = app_with(json!([
        {"command": "solid.cylinder", "params": {"radius": 10, "height": 30, "body_name": "Tube"}},
        {"command": "surface.unstitch", "params": {"body": "Tube", "faces": [[0, 0, 30]]}}
    ]));
    let rim: Vec<Sel> = {
        let st = app.session.model.state();
        let m = st.body("Tube").unwrap().mesh();
        m.edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.iter().all(|p| (p.z - 30.0).abs() < 1e-6))
            .map(|(i, e)| Sel::Edge { body: "Tube".into(), index: i, point: e[e.len() / 2] })
            .collect()
    };
    assert!(!rim.is_empty());
    let mut d = start(&mut app, vec![], "surface.patch");
    d.inputs[0].items = rim;
    d.inputs[1].items = vec![Sel::Vertex { body: "Tube".into(), point: Vec3::new(0.0, 0.0, 36.0) }];
    if let Kind::Surface(crate::dialogs_surface::Surf::Patch { continuity, .. }) = &mut d.kind {
        *continuity = solidcraft_engine::kernel::Continuity::G1;
    }
    let (id, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!((id.as_str(), &p["continuity"], &p["points"]), ("surface.patch", &json!("g1"), &json!([[0.0, 0.0, 36.0]])), "{p}");
    // A snap point (on no body: an edge's middle, a face's centre) passes through as a point too.
    assert_ne!(d.inputs[1].accept & crate::selection::SNAP_POINTS, 0, "Pass through takes snap points");
    let mut snapped = d.clone();
    snapped.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(0.0, 0.0, 36.0) }];
    assert_eq!(apply_commands(&app, &snapped).unwrap()[0].1["points"], json!([[0.0, 0.0, 36.0]]));
    app.session.execute(&id, &p).unwrap();
    let top = app.session.model.state().bodies.last().unwrap().mesh().bounds().max.z;
    assert!(top > 35.9, "the cap reaches the point: {top}");
    // Edit Feature: G1 again, and the point (on no face) kept as it was.
    let fid = app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&app, fid, None).unwrap();
    assert!(matches!(back.kind, Kind::Surface(crate::dialogs_surface::Surf::Patch { continuity: solidcraft_engine::kernel::Continuity::G1, .. })));
    let (_, p) = apply_commands(&app, &back).unwrap().remove(0);
    assert_eq!((&p["params"]["continuity"], &p["params"]["points"]), (&json!("g1"), &json!([[0.0, 0.0, 36.0]])), "{p}");
}

/// A box with its top face taken off, and the four edges of its rim.
fn cup() -> (Vec<serde_json::Value>, impl Fn(&SolveApp) -> Vec<Sel>) {
    let steps = vec![
        json!({"command": "solid.box", "params": {"length": 20, "width": 20, "height": 10, "body_name": "Cup"}}),
        json!({"command": "surface.unstitch", "params": {"body": "Cup", "faces": [[10, 10, 10]]}}),
    ];
    let rim = |app: &SolveApp| -> Vec<Sel> {
        let st = app.session.model.state();
        let m = st.body("Cup").unwrap().mesh();
        m.edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.iter().all(|p| (p.z - 10.0).abs() < 1e-6))
            .map(|(i, e)| {
                // The middle of a straight edge: its polyline is only its two ends.
                let (a, b) = (e[0], e[e.len() - 1]);
                Sel::Edge { body: "Cup".into(), index: i, point: Vec3::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0, (a.z + b.z) / 2.0) }
            })
            .collect()
    };
    (steps, rim)
}

/// A patch on a loop of edges has a Continuity row per edge, folded under "Continuity by edge"
/// and named as the list of picks names the edge. An edge set to another level than the
/// Continuity row goes as `{all, edges}`, and Edit Feature brings it back on its pick.
#[test]
fn patch_dialog_sets_a_continuity_per_edge() {
    let (steps, rim) = cup();
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for step in &steps {
        h.app.run(step["command"].as_str().unwrap(), step["params"].clone()).unwrap();
    }
    let edges = rim(&h.app);
    assert_eq!(edges.len(), 4, "{edges:?}");
    let Sel::Edge { index, point, .. } = edges[0].clone() else { panic!("{:?}", edges[0]) };
    h.call("ui.start", json!({"command": "surface.patch"}));
    h.frames(3);
    h.app.dialog.as_mut().unwrap().inputs[0].items = edges.clone();
    h.frames(3);
    assert!(h.widget("Continuity by edge").is_some(), "the per-edge rows sit in their own section");
    h.step(&json!({"widget": "Continuity by edge"})).unwrap();
    h.frames(3);
    let label = format!("Cup · edge {index}");
    assert!(h.widget(&label).is_some(), "a row per edge, named as the picks are: {label}");
    h.step(&json!({"click": {"handle": format!("dialog:{label}")}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": format!("dialog:{label}:Tangent (G1)")}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Kind::Surface(crate::dialogs_surface::Surf::Patch { continuity, edges: own, .. }) = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(*continuity, solidcraft_engine::kernel::Continuity::G0, "the Continuity row is left as it was");
    assert_eq!(own, &[crate::dialogs_surface::PatchEdge { body: "Cup".into(), point, g: solidcraft_engine::kernel::Continuity::G1 }]);
    let (id, p) = apply_commands(&h.app, d).unwrap().remove(0);
    assert_eq!(p["continuity"], json!({"all": "g0", "edges": [{"edge": [point.x, point.y, point.z], "g": "g1"}]}), "{p}");
    // A flat cap cannot be tangent to the box's upright walls, so the patch is built with that
    // edge's entry at Position (G0): what matters here is that its entry comes back on its pick.
    let mut built = p.clone();
    built["continuity"]["edges"][0]["g"] = json!("g0");
    h.app.session.execute(&id, &built).unwrap();
    let fid = h.app.session.doc.features.last().unwrap().id;
    let back = crate::dialogs::for_feature(&h.app, fid, None).unwrap();
    assert!(back.extra.get("continuity").is_none(), "the edge's own continuity is on its row, not kept aside: {:?}", back.extra);
    let Kind::Surface(crate::dialogs_surface::Surf::Patch { edges: own, .. }) = &back.kind else { panic!("{:?}", back.kind) };
    assert_eq!(own.len(), 1, "{own:?}");
    assert_eq!((own[0].point, own[0].g), (point, solidcraft_engine::kernel::Continuity::G0));
    // Set back to the Continuity row's level, the edge follows the row again.
    let mut d = back.clone();
    if let Kind::Surface(crate::dialogs_surface::Surf::Patch { edges: own, .. }) = &mut d.kind {
        own.clear();
    }
    let (_, p) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert!(p["params"].get("continuity").is_none() && p.get("continuity").is_none(), "{p}");
}

#[test]
fn patch_dialog_rows_are_translated() {
    for (lang, continuity, through, tangent) in [
        ("en", "Continuity", "Pass through", "Tangent (G1)"),
        ("de", "Stetigkeit", "Durch Punkte", "Tangente (G1)"),
        ("ja", "連続性", "通過点", "接線 (G1)"),
    ] {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = lang.into();
        h.app.home.open = false;
        h.call("ui.start", json!({"command": "surface.patch"}));
        h.frames(3);
        assert!(h.widget(continuity).is_some(), "{lang}: the Continuity row must show {continuity:?}");
        assert!(h.widget(through).is_some(), "{lang}: the points input must show {through:?}");
        // The continuity in the language too: the word, then its code (the shared picker).
        if let Some(crate::dialogs::Dialog { kind: Kind::Surface(crate::dialogs_surface::Surf::Patch { continuity, .. }), .. }) =
            h.app.dialog.as_mut()
        {
            *continuity = solidcraft_engine::kernel::Continuity::G1;
        }
        h.frames(2);
        assert!(h.widget(tangent).is_some(), "{lang}: the Tangent choice must show {tangent:?}");
    }
}

/// Midplane opens a two-plane dialog. Starting it with nothing selected used to run the
/// command and report that `a` is required.
#[test]
fn midplane_asks_for_two_planes_then_builds_the_one_between_them() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"20 mm","name":"Shelf"})).unwrap();
    h.app.start("construct.plane.midplane");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Midplane { other_bisector: false }));
    assert_eq!(d.inputs.len(), 2);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(!status.contains("is required"), "{status}");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Plane { name: "Shelf".into(), feature: None }];
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (_, _, pl) =
        solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|(_, name, _)| name != "Shelf").expect("the midplane");
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6, "{pl:?}");
    assert!((pl.origin.z - 10.0).abs() < 1e-6, "{pl:?}");
}

/// #36621: Midplane's Other bisector row previews and builds the plane that halves the larger
/// angle, and Edit Feature opens with it ticked.
#[test]
fn midplane_other_bisector_row_builds_and_reopens() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.at_angle", json!({"base":"XY","axis":"X","angle":"60 deg","name":"Slope"})).unwrap();
    h.app.start("construct.plane.midplane");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Plane { name: "Slope".into(), feature: None }];
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:checkbox:Other bisector"}})).unwrap();
    h.frames(3);
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (id, pl) = solidcraft_engine::view::construction_planes(&h.app.session)
        .into_iter()
        .find(|(_, name, _)| name != "Slope")
        .map(|(id, _, pl)| (id, pl))
        .expect("the midplane");
    assert!((pl.normal().dot(Vec3::Z).abs() - 0.5).abs() < 1e-9, "60° from XY: {pl:?}");
    h.app.edit_feature(id);
    h.settle();
    h.frames(3);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Midplane { other_bisector: true }));
    // Unticked again, the command leaves the option out and OK gives the usual bisector.
    h.step(&json!({"click":{"handle":"dialog:checkbox:Other bisector"}})).unwrap();
    h.frames(3);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(!json!(commands).to_string().contains("\"other_bisector\":true"), "{commands:?}");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    let usual = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|(at, ..)| *at == id).map(|(_, _, pl)| pl).unwrap();
    assert!((usual.normal().dot(Vec3::Z).abs() - 0.75_f64.sqrt()).abs() < 1e-9, "30° from XY: {usual:?}");
}

/// Offset Plane through a point: a vertex picked as well as the plane puts the plane through
/// it, the distance row goes away, and editing the plane shows both picks again.
#[test]
fn offset_plane_through_a_picked_vertex() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    h.app.start("construct.plane.offset");
    h.frames(1);
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs.len(), 2);
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 30.0, 20.0) }];
    assert!(d.primary().is_none(), "no distance to type or drag");
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands.first().map(|c| c.1.clone()), Some(json!({"base":"XY","through":{"vertex":[40.0,30.0,20.0]},"offset":null})));
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(3);
    axis_point_evidence(&mut h, "axis-point-result");
    let (id, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6 && (pl.origin.z - 20.0).abs() < 1e-6, "{pl:?}");
    let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(reopened.inputs[0].items, vec![Sel::Plane { name: "XY".into(), feature: None }]);
    assert!(matches!(reopened.inputs[1].items.as_slice(), [Sel::Vertex { body, .. }] if body == "Box"), "{:?}", reopened.inputs[1].items);
}

/// Plane at Angle's "Use axis direction only" option shows a Pivot pick and sends both parameters (#12041).
#[test]
fn plane_at_angle_direction_only_shows_a_pivot_and_applies() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(matches!(d.kind, Kind::AnglePlane { direction_only: false, .. }));
    assert!(!d.inputs.iter().any(|i| i.label == "Pivot"), "{:?}", d.inputs);
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    if let Kind::AnglePlane { direction_only, .. } = &mut d.kind {
        *direction_only = true;
    }
    // The dense form adds Pivot once the option is on; mirror that here for the parameter build.
    {
        let d = h.app.dialog.as_mut().unwrap();
        crate::dialogs::set_object_accepting(
            &mut d.inputs,
            &mut d.active,
            "Pivot",
            crate::selection::VERTICES | crate::selection::POINTS | crate::selection::CONSTRUCTION_POINTS,
            true,
        );
        let pivot = d.inputs.iter_mut().find(|i| i.label == "Pivot").expect("Pivot");
        pivot.items = vec![Sel::Vertex { body: "Box".into(), point: Vec3::new(40.0, 0.0, 0.0) }];
        if let Kind::AnglePlane { angle, .. } = &mut d.kind {
            *angle = "90 deg".into();
        }
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(
        commands.first().map(|c| c.1.clone()),
        Some(json!({
            "base": "XY",
            "axis": "Y",
            "angle": "90 deg",
            "direction_only": true,
            "pivot": {"vertex": [40.0, 0.0, 0.0]}
        }))
    );
    let (cmd, params) = commands.into_iter().next().unwrap();
    h.app.dialog = None;
    let id = h.app.run(&cmd, params).unwrap()["feature"].as_u64().unwrap();
    let pl = solidcraft_engine::view::construction_planes(&h.app.session)
        .into_iter()
        .find(|(fid, _, _)| *fid == id)
        .map(|(_, _, pl)| pl)
        .expect("the plane");
    assert!(pl.origin.dist(Vec3::new(40.0, 0.0, 40.0)) < 1e-3, "{pl:?}");
    assert!(pl.normal().cross(Vec3::X).len() < 1e-6, "{pl:?}");
    let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(matches!(reopened.kind, Kind::AnglePlane { direction_only: true, .. }), "{:?}", reopened.kind);
    assert!(reopened.inputs.iter().any(|i| i.label == "Pivot" && !i.items.is_empty()), "{:?}", reopened.inputs);
}

/// A new Plane at Angle starts with "Through the axis" off, as before; ticking it in the dialog
/// sends `through_axis` and the plane goes through an edge off the base (#6180).
#[test]
fn plane_at_angle_through_the_axis_starts_off_and_can_be_turned_on() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let mut made = Vec::new();
    for on in [true, false] {
        h.app.start("construct.plane.at_angle");
        h.frames(2);
        let d = h.app.dialog.as_mut().unwrap();
        assert!(matches!(d.kind, Kind::AnglePlane { through_axis: false, direction_only: false, .. }), "{:?}", d.kind);
        if let Kind::AnglePlane { through_axis, .. } = &mut d.kind {
            *through_axis = on;
        }
        d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        d.extra.insert("axis".into(), json!({"edge": [20, 0, 20]}));
        let (cmd, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert_eq!(params.get("through_axis"), on.then_some(&json!(true)), "{params}");
        h.app.dialog = None;
        made.push(h.app.run(&cmd, params).unwrap()["feature"].as_u64().unwrap());
    }
    let planes = solidcraft_engine::view::construction_planes(&h.app.session);
    let height = |id: u64| planes.iter().find(|(fid, _, _)| *fid == id).map(|(_, _, pl)| pl.height(Vec3::new(10.0, 0.0, 20.0)).abs()).unwrap();
    assert!(height(made[0]) < 1e-6, "through the top front edge");
    assert!((height(made[1]) - 20.0).abs() < 1e-6, "turned about the edge where it is, as before");
    // Reopened, each shows how it was made.
    let reopened = crate::dialogs::for_feature(&h.app, made[0], None).unwrap();
    assert!(matches!(reopened.kind, Kind::AnglePlane { through_axis: true, .. }), "{:?}", reopened.kind);
}

#[test]
fn offset_plane_picks_a_3d_spline_tip_and_keeps_its_reference() {
    check_offset_plane_wire_point(2, Vec3::new(50., 40., 30.));
}

#[test]
fn offset_plane_picks_a_3d_spline_interior_point_and_keeps_its_reference() {
    check_offset_plane_wire_point(1, Vec3::new(30., 25., 10.));
}

/// #2606: a construction axis alone places the plane and survives Edit Feature.
#[test]
fn plane_at_angle_from_one_preselected_axis_applies_and_reopens() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let made = h.app.run("construct.axis.two_points", json!({"a": {"point": [0, 0, 10]}, "b": {"point": [40, 0, 10]}, "name": "Bore axis"})).unwrap();
    let axis = Sel::Axis { name: "Bore axis".into(), feature: Some(made["feature"].as_u64().unwrap()) };
    h.app.session.selection = vec![axis.clone()];
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    let (id, _, plane) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!(plane.height(Vec3::new(0.0, 0.0, 10.0)).abs() < 1e-6);
    h.app.edit_feature(id);
    let reopened = h.app.dialog.as_mut().unwrap();
    assert!(reopened.inputs[0].items.is_empty(), "the automatic reference is not a picked plane");
    assert_eq!(reopened.inputs[1].items, vec![axis]);
    let Kind::AnglePlane { angle, .. } = &mut reopened.kind else { panic!("expected Plane at Angle") };
    *angle = "60 deg".into();
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    let (edited, _, turned) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert_eq!(edited, id);
    assert!(turned.height(Vec3::new(40.0, 0.0, 10.0)).abs() < 1e-6 && (turned.normal().z - 0.5).abs() < 1e-6, "{turned:?}");
    h.app.run("timeline.edit", json!({"feature": "Bore axis", "set": {"def.b": {"type": "point", "p": [0, 0, 50]}}})).unwrap();
    let (_, _, vertical) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!(vertical.normal().dist(Vec3::new(-3.0_f64.sqrt() / 2.0, 0.5, 0.0)) < 1e-6, "{vertical:?}");
}

/// #30164: a reversed plane made from an axis alone reopens with Reverse ticked, still needs no
/// Plane, and keeps its rotation handle.
#[test]
fn a_reversed_plane_at_angle_from_one_axis_is_edited_without_a_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let made = h.app.run("construct.plane.at_angle", json!({"axis": "X", "angle": "30 deg", "reverse": true})).unwrap();
    let id = made["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(4);
    assert!(crate::scenario::handle_at("angle_plane").is_some(), "the rotation handle is shown");
    let reopened = h.app.dialog.as_mut().unwrap();
    assert!(reopened.reverse && reopened.inputs[0].items.is_empty(), "Reverse is ticked and no plane is picked");
    let Kind::AnglePlane { angle, .. } = &mut reopened.kind else { panic!("expected Plane at Angle") };
    *angle = "60 deg".into();
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (edited, _, plane) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert_eq!(edited, id);
    let sin = 3.0_f64.sqrt() / 2.0;
    assert!(plane.normal().dist(Vec3::new(0.0, sin, -0.5)) < 1e-6, "{plane:?}");
}

/// A hidden component datum picked in the Browser keeps its placement and Plane at Angle's
/// canvas controls, both when starting the command and when editing the plane.
#[test]
fn plane_at_angle_from_one_preselected_component_axis_contains_the_moved_datum() {
    use solidcraft_engine::origins;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    let occurrence = h.app.session.doc.occurrences.iter().find(|o| o.component != 0).unwrap().id;
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [30, 20, 10]})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("browser.visibility", json!({"tree_folders": [origins::folder(&[occurrence])], "visible": false})).unwrap();
    let key = origins::key(&[occurrence], "Z");
    assert!(!h.app.session.construction_visible(&key), "the Origin folder stays hidden");
    h.app.session.selection = vec![Sel::Axis { name: key.clone(), feature: None }];
    h.app.start("construct.plane.at_angle");
    h.frames(4);
    let (anchor, direction) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).expect("the hidden datum anchors the angle box");
    assert!(anchor.dist(Vec3::new(30.0, 20.0, 10.0)) < 1e-6, "{anchor:?}");
    assert_eq!(direction, None);
    assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some(), "the angle box is shown");
    assert!(crate::scenario::handle_at("angle_plane").is_some(), "the rotation handle is shown");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (id, _, plane) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane is created");
    for z in [10.0, 40.0] {
        assert!(plane.height(Vec3::new(30.0, 20.0, z)).abs() < 1e-6, "{plane:?}");
    }
    h.app.edit_feature(id);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::Axis { name: key.clone(), feature: None }]);
    h.frames(4);
    assert!(!h.app.session.construction_visible(&key), "editing does not reveal the Origin folder");
    assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some(), "editing keeps the angle box");
    assert!(crate::scenario::handle_at("angle_plane").is_some(), "editing keeps the rotation handle");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
}

#[test]
fn plane_at_angle_from_one_axis_turns_with_the_handle() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.session.selection = vec![Sel::Axis { name: "Z".into(), feature: None }];
    h.app.start("construct.plane.at_angle");
    if let Kind::AnglePlane { angle, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *angle = "0 deg".into();
    }
    h.frames(4);
    assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some());
    h.step(&json!({"drag": [{"handle": "angle_plane"}, {"world": [0, 10, 0]}]})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    let (_, _, plane) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!(plane.normal().dist(-Vec3::X) < 1e-6, "{plane:?}");
}

/// Plane at Angle from one sketch line (#17274): a quarter turn from upright lays the plane on the
/// line's sketch, and Edit Feature reopens with the line in Axis.
#[test]
fn plane_at_angle_from_one_sketch_line_applies_and_reopens_with_the_line() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"ids":["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    let line = Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![line.clone()];
    if let Kind::AnglePlane { angle, .. } = &mut d.kind {
        *angle = "90 deg".into();
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let sent = json!({"axis": {"sketch": sketch, "curve": "hinge"}, "angle": "90 deg", "direction_only": false});
    assert_eq!(commands.first().map(|c| c.1.clone()), Some(sent));
    // The angle box stands beside the line and takes the keyboard when it appears; Enter from it
    // applies, as from a picked plane's.
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(3);
    let (id, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6 && pl.origin.z.abs() < 1e-6, "{pl:?}");
    let reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(reopened.inputs[0].items.is_empty(), "no plane was picked: {:?}", reopened.inputs[0].items);
    assert_eq!(reopened.inputs[1].items, vec![line]);
    let again = apply_commands(&h.app, &reopened).unwrap();
    assert!(again.iter().any(|(_, p)| p.to_string().contains(r#""curve":"hinge""#)), "OK keeps the line: {again:?}");
}

/// Plane at Angle started on a line selected in the open sketch (#17274) finishes the sketch and
/// keeps the line, also when another sketch has a line with its id: curve ids repeat from one
/// sketch to the next.
#[test]
fn plane_at_angle_takes_the_line_selected_in_the_open_sketch_when_another_has_its_id() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"ids":["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let open = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,20],[30,20]],"ids":["hinge"]})).unwrap();
    // As a click in the open sketch selects it: without its sketch.
    h.app.session.selection = vec![Sel::SketchCurve { id: "hinge".into(), sketch: None }];
    h.app.start("construct.plane.at_angle");
    h.frames(3);
    assert_eq!(h.app.session.active_sketch, None, "the command finishes the sketch");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[1].items.len(), 1, "the selected line is the axis: {:?}", d.inputs);
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands.first().map(|c| c.1["axis"].clone()), Some(json!({"sketch": open, "curve": "hinge"})));
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(3);
    let (_, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    for x in [0., 30.] {
        assert!((Vec3::new(x, 20., 0.) - pl.origin).dot(pl.normal()).abs() < 1e-6, "through the open sketch's line: {pl:?}");
    }
}

/// Plane at Angle from one sketch line (#17274) has the handle and the angle box a picked plane
/// gets (#17290): the handle turns the plane about the line, from where it stands square to the
/// sketch at 0 degrees, the way the saved plane turns.
#[test]
fn plane_at_angle_from_one_sketch_line_turns_with_the_handle() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    // Drawn towards -X: the plane turns about the line pointing as a model edge does, +X.
    h.app.run("sketch.line", json!({"points":[[30,0],[0,0]],"ids":["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    let line = Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) };
    let pick = |h: &mut crate::scenario::Harness| {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items.clear();
        d.inputs[1].items = vec![line.clone()];
    };
    pick(&mut h);
    if let Kind::AnglePlane { angle, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *angle = "0 deg".into();
    }
    h.frames(4);
    assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some(), "the angle box stands beside the line");
    // At 0 degrees the plane stands on the line square to XY, so the handle stands ten
    // millimetres above the line's start, (30, 0, 0). Turning about +X carries it towards -Y:
    // dropped at (30, -10, 10) it has turned 45 degrees.
    let mut at = |q: serde_json::Value| {
        let r = h.call("ui.at", q)["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    };
    let (handle, above) = (at(json!({"handle":"angle_plane"})), at(json!({"world":[30,0,10]})));
    assert!(handle.distance(above) < 2.0, "the handle stands at {handle:?}, not above the line's start at {above:?}");
    h.step(&json!({"drag":[{"handle":"angle_plane"},{"world":[30,-10,10]}]})).unwrap();
    let Some(d) = h.app.dialog.as_ref() else { panic!("the dialog stays open") };
    let Kind::AnglePlane { angle, .. } = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(angle, "45 deg", "the drag wrote the angle");
    // The drag ends with the pointer released over the view, which the dialog reads as a pick:
    // the line goes back in, as a user would put it.
    pick(&mut h);
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let (cmd, params) = commands.into_iter().next().unwrap();
    assert_eq!(params["angle"], "45 deg", "the command takes the dragged angle");
    h.app.dialog = None;
    let id = h.app.run(&cmd, params).unwrap()["feature"].as_u64().unwrap();
    let plane = solidcraft_engine::view::construction_planes(&h.app.session)
        .into_iter()
        .find(|(fid, _, _)| *fid == id)
        .map(|(_, _, pl)| pl)
        .expect("the plane");
    // The plane holds the line and the way the handle was dropped, (0, -1, 1) from the line.
    let n = plane.normal();
    assert!(n.x.abs() < 1e-6 && (n.y - n.z).abs() < 1e-6 && n.y.abs() > 0.7 && plane.origin.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-6, "{plane:?}");
}

/// Plane Along Path's handle (#26900) stands on the path where the plane does, and dragging it
/// slides the plane along the path in steps of 0.01: dropped over (30.3, 0, 0) on the box's front
/// edge (40 long), the position rounds to the hundredth there, 0.76 of the way (0.24 from the
/// edge's other end), and the plane made stands at (30.4, 0, 0). The release keeps the pick.
#[test]
fn plane_along_path_slides_with_the_handle() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.start("construct.plane.along_path");
    h.frames(2);
    let edge = Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::new(20.0, 0.0, 0.0) };
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![edge.clone()];
    h.frames(4);
    let mut at = |q: serde_json::Value| {
        let r = h.call("ui.at", q)["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    };
    let (handle, middle) = (at(json!({"handle":"path_plane"})), at(json!({"world":[20,0,0]})));
    assert!(handle.distance(middle) < 2.0, "the handle stands at {handle:?}, not at the edge's middle {middle:?}");
    h.step(&json!({"drag":[{"handle":"path_plane"},{"world":[30.3,0,0]}]})).unwrap();
    let Some(d) = h.app.dialog.as_ref() else { panic!("the dialog stays open") };
    let Kind::PathPlane { t, .. } = &d.kind else { panic!("{:?}", d.kind) };
    assert!(t == "0.76" || t == "0.24", "the drag wrote the position in steps of 0.01: {t}");
    assert_eq!(d.inputs[0].items, vec![edge], "the release picks nothing");
    let commands = apply_commands(&h.app, d).unwrap();
    let (cmd, params) = commands.into_iter().next().unwrap();
    h.app.dialog = None;
    let id = h.app.run(&cmd, params).unwrap()["feature"].as_u64().unwrap();
    let plane = solidcraft_engine::view::construction_planes(&h.app.session)
        .into_iter()
        .find(|(fid, _, _)| *fid == id)
        .map(|(_, _, pl)| pl)
        .expect("the plane");
    assert!(plane.origin.dist(Vec3::new(30.4, 0.0, 0.0)) < 1e-6, "{plane:?}");
}

/// Point Along Path has the handle of Plane Along Path (#20225): at half of a 100 mm sketch line it
/// stands at 50 mm, and pulled 25 mm along the line it writes 0.75. Editing the saved point starts
/// with the handle where the point is, on a model edge too, in a component that was moved.
#[test]
fn point_along_path_slides_with_the_handle() {
    let at = |h: &mut crate::scenario::Harness, q: serde_json::Value| {
        let r = h.call("ui.at", q)["result"].clone();
        egui::pos2(r[0].as_f64().unwrap() as f32, r[1].as_f64().unwrap() as f32)
    };
    let position = |h: &crate::scenario::Harness| {
        let Kind::Construct { t: Some(t), .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("{:?}", h.app.dialog) };
        t.clone()
    };
    let point = |h: &crate::scenario::Harness, id: u64| {
        solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == id).map(|p| p.2).unwrap()
    };
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[100,0]],"ids":["rail"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("construct.point.along_path");
    h.frames(2);
    // A pick that names its sketch and one that doesn't both find the line.
    for named in [None, Some(sketch)] {
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: "rail".into(), sketch: named }];
        h.frames(4);
        let (handle, middle) = (at(&mut h, json!({"handle":"path_plane"})), at(&mut h, json!({"world":[50,0,0]})));
        assert!(handle.distance(middle) < 2.0, "{named:?}: the handle stands at {handle:?}, not at the line's middle {middle:?}");
    }
    let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    h.step(&json!({"drag":[{"handle":"path_plane"},{"world":[75,0,0]}]})).unwrap();
    assert_eq!(position(&h), "0.75");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked, "the release picks nothing");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let id = h.app.session.doc.features.last().unwrap().id;
    assert!(point(&h, id).dist(Vec3::new(75.0, 0.0, 0.0)) < 1e-6, "{:?}", point(&h, id));

    // Tangent chain runs on over the line that continues the picked one, and a 3D sketch line works
    // like any other: at half, the handle stands at the middle of 100 mm, not of the 40 mm picked.
    for wire in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        let id = if wire {
            h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
            h.app.run("sketch.line3d", json!({"points":[[0,0,0],[100,0,0]]})).unwrap()["curves"][0].as_str().unwrap().to_string()
        } else {
            h.app.run("sketch.line", json!({"points":[[0,0],[40,0],[100,0]],"ids":["first","second"]})).unwrap();
            "first".to_string()
        };
        h.app.run("sketch.finish", json!({})).unwrap();
        h.call("ui.view", json!({"view":"home"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.app.start("construct.point.along_path");
        h.frames(2);
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id, sketch: Some(sketch) }];
        let Kind::Construct { chain, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *chain = Some(!wire);
        h.frames(4);
        let (handle, middle) = (at(&mut h, json!({"handle":"path_plane"})), at(&mut h, json!({"world":[50,0,0]})));
        assert!(handle.distance(middle) < 2.0, "3D sketch {wire}: the handle stands at {handle:?}, not at {middle:?}");
    }

    // A saved point on the edge of a part that was moved by 50 mm: the edge runs from 50 to 90 mm.
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]})).unwrap();
    h.app.run("construct.point.along_path", json!({"path": {"edge": [70, 0, 20]}, "t": 0.5})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.session.selection.clear();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.edit_feature(id);
    h.frames(4);
    let (handle, middle) = (at(&mut h, json!({"handle":"path_plane"})), at(&mut h, json!({"world":[70,0,20]})));
    assert!(handle.distance(middle) < 2.0, "the handle stands at {handle:?}, not on the moved edge's middle {middle:?}");
    h.step(&json!({"drag":[{"handle":"path_plane"},{"world":[80,0,20]}]})).unwrap();
    let t = position(&h);
    assert!(t == "0.75" || t == "0.25", "{t}");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert!(point(&h, id).dist(Vec3::new(80.0, 0.0, 20.0)) < 1e-6, "{:?}", point(&h, id));
}

/// Plane at Angle from a body edge alone (#20233) puts its angle box beside the edge, as a picked
/// plane does: the plane is measured from a face the engine finds, so there is no handle to drag.
#[test]
fn plane_at_angle_from_a_body_edge_shows_the_angle_box() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::new(20.0, 0.0, 20.0) }];
    h.frames(4);
    assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value")).is_some(), "the angle box stands beside the edge");
}

/// With Plane empty, Plane at Angle asks for a plane when Use axis direction only is on,
/// whether an axis or a sketch line is picked (#17274). The Plane tool
/// keeps choosing Plane Along Path for one sketch line, as the engine's `construct.plane` does
/// without an angle.
#[test]
fn plane_at_angle_direction_only_needs_a_plane_and_the_plane_tool_keeps_along_path() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,40],[30,40]],"ids":["hinge"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    let hinge = Sel::SketchCurve { id: "hinge".into(), sketch: Some(sketch) };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    if let Kind::AnglePlane { direction_only, .. } = &mut d.kind {
        *direction_only = true;
    }
    let refusal = |h: &crate::scenario::Harness| apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).err();
    assert_eq!(refusal(&h).as_deref(), Some("pick a plane: Use axis direction only projects the axis onto it"));
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![hinge.clone()];
    assert_eq!(refusal(&h).as_deref(), Some("pick a plane: Use axis direction only projects the axis onto it"));
    crate::dialogs::cancel(&mut h.app);
    h.app.session.selection = vec![hinge];
    h.app.start("construct.plane");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::PathPlane { .. }) && d.auto.is_some(), "{d:?}");
}

fn check_offset_plane_wire_point(index: usize, point: Vec3) {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let wire = h.app.run("sketch.spline3d", json!({"points":[[10,10,0],[30,25,10],[50,40,30]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.app.start("construct.plane.offset");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        d.active = 1;
    }
    h.frames(2);
    let [x, y] = h.at(&json!({"world":[point.x,point.y,point.z]})).unwrap();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    assert!(!h.app.preferences.select_3d_curve_points, "new point targets are opt-in");
    assert!(!crate::viewport::standalone_points(&h.app).contains(&point));
    assert!(
        crate::viewport::pick(&h.app, &proj, egui::pos2(x as f32, y as f32))
            .iter()
            .all(|hit| !matches!(hit, crate::viewport::Hit::SketchPoint3d { .. }))
    );
    h.call("ui.prefs", json!({"select_3d_curve_points":true}));
    h.frames(2);
    assert!(crate::viewport::standalone_points(&h.app).contains(&point));
    let hits = crate::viewport::pick(&h.app, &proj, egui::pos2(x as f32, y as f32));
    let hit = hits.iter().find(|hit| matches!(hit, crate::viewport::Hit::SketchPoint3d { .. })).expect("pickable 3D point");
    let picked = h.app.dialog.as_ref().unwrap().candidate(&h.app.session, hit).expect("accepted point reference");
    assert_eq!(picked, Sel::SketchPoint { id: format!("{sketch}:{wire}:{index}") });
    h.app.dialog.as_mut().unwrap().inputs[1].items = vec![picked];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["through"], json!({"sketch":sketch,"point":format!("{wire}:{index}")}));
    axis_point_evidence(&mut h, &format!("3d-node-offset-plane-{index}"));
    h.step(&json!({"key":"Enter"})).unwrap();
    let (feature, _, plane) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!((plane.origin.z - point.z).abs() < 1e-9);
    let reopened = crate::dialogs::for_feature(&h.app, feature, None).unwrap();
    assert_eq!(reopened.inputs[1].items, vec![Sel::SketchPoint { id: format!("{sketch}:{wire}:{index}") }]);
    h.call("ui.prefs", json!({"select_3d_curve_points":false}));
    assert!(!crate::viewport::standalone_points(&h.app).contains(&point));
}

/// A nearer wire node must not hide the planar point that Hole can retain as a reference.
#[test]
fn hole_keeps_planar_point_when_a_3d_wire_point_is_nearer() {
    use crate::viewport::{Hit, pick_cached, projection};
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":{"face":[20,15,20]}})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.point", json!({"point":[10,10],"id":"hole_point"})).unwrap();
    let point = h.app.session.model.state().sketch(sketch).unwrap().plane.to_world(Vec2::new(10., 10.));
    let node = point + Vec3::new(0.1, 0., 0.);
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    h.app.run("sketch.spline3d", json!({"points":[[node.x,node.y,node.z],[25,20,25],[30,25,30]]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.set_origin_shown(false);
    h.call("ui.prefs", json!({"select_3d_curve_points":true}));
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(2);
    let proj = projection(&h.app, h.app.viewport.rect.unwrap());
    let pos = proj.to_screen(node).unwrap();
    let separation = pos.distance(proj.to_screen(point).unwrap());
    assert!(separation > 0.01 && separation < 8., "both points are within the pick radius: {separation}");
    assert!(
        pick_cached(&mut h.app, &proj, pos).iter().any(|hit| matches!(hit, Hit::SketchPoint3d { .. })),
        "idle picking still takes the nearer wire node"
    );

    h.app.start("solid.hole");
    let hits = pick_cached(&mut h.app, &proj, pos);
    let planar =
        hits.iter().find(|hit| matches!(hit, Hit::SketchPoint { id, .. } if id == "hole_point")).expect("Hole retains the nearby planar point");
    assert!(!hits.iter().any(|hit| matches!(hit, Hit::SketchPoint3d { .. })));
    let d = h.app.dialog.as_ref().unwrap();
    let snap = d.face_snap(&h.app.session, &hits, true);
    let selected = d.candidate_on(&h.app.session, planar, snap.as_ref()).expect("point snaps onto the face");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![selected];
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["sketch"], sketch);
    assert_eq!(commands[0].1["points"], json!(["hole_point"]));
    assert!(commands[0].1.get("position").is_none(), "Hole remains linked to the planar point");
    axis_point_evidence(&mut h, "hole-near-wire-point");

    // Deliberately share a point mask to isolate the dialog policy in the pick cache.
    // Switching without moving the cursor must invalidate the construction hit.
    let mut construction = crate::dialogs::Dialog::for_command(&h.app, "construct.plane.offset").unwrap();
    construction.active = 1;
    let accept = construction.active_input().unwrap().accept;
    let mut hole = crate::dialogs::Dialog::for_command(&h.app, "solid.hole").unwrap();
    if let Kind::Hole { opts, .. } = &mut hole.kind {
        opts.multiple = true;
    }
    hole.inputs = vec![crate::selection::SelInput::new("Points", accept, true)];
    for _ in 0..2 {
        h.app.dialog = Some(construction.clone());
        assert!(pick_cached(&mut h.app, &proj, pos).iter().any(|hit| matches!(hit, Hit::SketchPoint3d { .. })));
        h.app.dialog = Some(hole.clone());
        let hits = pick_cached(&mut h.app, &proj, pos);
        assert!(!hits.iter().any(|hit| matches!(hit, Hit::SketchPoint3d { .. })));
        let selected = hits.iter().find_map(|hit| hole.candidate(&h.app.session, hit)).expect("Multiple Hole keeps its point target");
        assert_eq!(selected, Sel::SketchPoint { id: format!("{sketch}:hole_point") });
    }
    // Multiple Hole normally accepts points only, without Offset Plane's vertex targets.
    hole.inputs = vec![crate::selection::SelInput::new("Points", crate::selection::POINTS, true)];
    h.app.dialog = Some(hole.clone());
    let hits = pick_cached(&mut h.app, &proj, pos);
    let selected = hits.iter().find_map(|hit| hole.candidate(&h.app.session, hit)).expect("the normal Multiple Hole input keeps the planar point");
    assert_eq!(selected, Sel::SketchPoint { id: format!("{sketch}:hole_point") });
}

#[test]
fn hole_does_not_freeze_or_preselect_a_drawn_3d_wire_point() {
    use crate::viewport::Hit;
    let mut app = boxed();
    let sketch = app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let wire = app.run("sketch.spline3d", json!({"points":[[10,10,0],[15,12,10],[20,15,20]]})).unwrap()["curves"][0].as_str().unwrap().to_owned();
    app.run("sketch.finish", json!({})).unwrap();
    let selected = Sel::SketchPoint { id: format!("{sketch}:{wire}:2") };
    let mut d = start(&mut app, vec![selected], "solid.hole");
    assert!(d.inputs.iter().all(|input| input.items.is_empty()));
    let at = Vec3::new(20., 15., 20.);
    let Sel::Face { body, index, point } = face(&app, at) else { panic!("top face") };
    let face = Hit::Face { body, index, point };
    let node = Hit::SketchPoint3d { sketch, id: format!("{wire}:2"), at };
    assert!(d.face_snap(&app.session, &[face.clone(), node.clone()], true).is_none());
    assert!(d.candidate(&app.session, &node).is_none());
    assert!(d.candidate(&app.session, &face).is_some(), "ordinary face placement still works");
    if let Kind::Hole { opts, .. } = &mut d.kind {
        opts.multiple = true;
    }
    d.inputs = vec![crate::selection::SelInput::new("Points", crate::selection::POINTS, true)];
    assert!(d.candidate(&app.session, &node).is_none());
}

/// The ribbon's Plane opens as the method its picks call for: a plane alone opens Offset Plane,
/// with its Distance, and a second plane turns the window into Midplane. OK adds that method's
/// own feature.
#[test]
fn plane_tool_opens_as_the_method_its_picks_call_for() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"20 mm","name":"Shelf"})).unwrap();
    h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }];
    h.app.start("construct.plane");
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::OffsetPlane { .. }) && d.auto.is_some(), "{d:?}");
    assert_eq!(d.items(), vec![Sel::Plane { name: "XY".into(), feature: None }], "the selection is the first pick");
    assert!(h.app.dialog.as_mut().unwrap().primary().is_some_and(|(label, ..)| label == "Distance"), "Offset Plane's own value and handle");
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Plane { name: "Shelf".into(), feature: None });
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Midplane { other_bisector: false }), "a second plane chooses Midplane: {d:?}");
    assert_eq!(d.items(), vec![Sel::Plane { name: "XY".into(), feature: None }, Sel::Plane { name: "Shelf".into(), feature: None }]);
    // Clicking Shelf again takes it out: one plane chooses Offset Plane again.
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Plane { name: "Shelf".into(), feature: None });
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::OffsetPlane { .. }), "taking the second plane out chooses Offset Plane again: {d:?}");
    assert_eq!(d.items(), vec![Sel::Plane { name: "XY".into(), feature: None }]);
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Plane { name: "Shelf".into(), feature: None });
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Midplane { other_bisector: false }), "{d:?}");
    let commands = apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].0, "construct.plane.midplane", "OK runs the method's own command");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(2);
    let (_, _, pl) =
        solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|(_, name, _)| name != "Shelf").expect("the midplane");
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6 && (pl.origin.z - 10.0).abs() < 1e-6, "{pl:?}");
}

/// Ctrl+Z after a pick in Plane takes the pick back, and the window is the method the picks
/// before it called for again; Ctrl+Y picks it again. The design's history is left alone
/// (#24385).
#[test]
fn plane_tool_undo_takes_back_the_last_pick_before_the_design() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.call("ui.view", json!({"view": "iso"}));
    h.app.fit_view();
    h.settle();
    let depth = h.app.session.undo.len();
    h.app.start("construct.plane");
    h.frames(2);
    h.step(&json!({"click": {"world": [20, 15, 20]}})).unwrap();
    h.frames(2);
    let first = h.app.dialog.as_ref().map(|d| (d.items(), d.command())).unwrap();
    assert_eq!(first.0.len(), 1, "the top face: {first:?}");
    h.step(&json!({"click": {"world": [20, 0, 10]}})).unwrap();
    h.frames(2);
    let both = h.app.dialog.as_ref().map(|d| (d.items(), d.command())).unwrap();
    assert_eq!(both.0.len(), 2, "and the front face: {both:?}");
    let key = |h: &mut crate::scenario::Harness, key: &str| {
        h.step(&json!({"key": key, "cmd": true})).unwrap();
        h.frames(4);
    };
    key(&mut h, "Z");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.items(), d.command()), first, "the front face goes, and the method the top face called for is back");
    assert!(d.auto.is_some(), "the window still stands in for Plane");
    assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");
    key(&mut h, "Y");
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.items(), d.command()), both, "Redo picks the front face again");
}

/// Plane at Angle draws the tilted plane while its dialog is open, when created and when edited,
/// and redraws it when the angle changes (it used to show only the picked plane and the label).
#[test]
fn plane_at_angle_previews_the_tilted_plane_when_edited() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let id = h.app.run("construct.plane.at_angle", json!({"base":"XY","axis":"Y","angle":"45 deg"})).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::AnglePlane { .. }) && d.editing.is_some(), "{d:?}");
    assert!(d.previews(), "the edited plane is previewed");
    wait_feature_preview(&mut h);
    let first = h.app.preview.key;
    if let Kind::AnglePlane { angle, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *angle = "30 deg".into();
    }
    wait_feature_preview(&mut h);
    assert_ne!(h.app.preview.key, first, "a new angle redraws the preview");
}

/// Plane at Angle's preview carries a handle that turns the plane about its axis, and the angle
/// box reads the angle the drag writes and stays for typing an exact value (#17290).
#[test]
fn plane_at_angle_drags_the_preview_handle() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.start("construct.plane.at_angle");
    h.frames(2);
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert!(matches!(d.kind, Kind::AnglePlane { .. }), "{:?}", d.kind);
        d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
        if let Kind::AnglePlane { angle, .. } = &mut d.kind {
            *angle = "0 deg".into();
        }
    }
    h.frames(4);
    // The handle stands on the preview square's edge, ten millimetres from the plane's origin
    // along the edge the X axis does not run through. Dragging it to (0, 0, 10) turns the
    // plane through ninety degrees about the X axis.
    h.step(&json!({"drag":[{"handle":"angle_plane"},{"world":[0,0,10]}]})).unwrap();
    let Some(d) = h.app.dialog.as_ref() else { panic!("the dialog stays open") };
    let Kind::AnglePlane { angle, .. } = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(angle, "90 deg", "the drag wrote the angle");
    // The drag ends with the pointer released over the view, which the dialog reads as a pick:
    // the plane and the axis the command needs go back in, as a user would put them.
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
        d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    }
    // The command the dialog sends takes that angle, and the plane turns with it.
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["angle"], "90 deg", "the command takes the dragged angle");
    let (cmd, params) = commands.into_iter().next().unwrap();
    h.app.dialog = None;
    let id = h.app.run(&cmd, params).unwrap()["feature"].as_u64().unwrap();
    let plane = solidcraft_engine::view::construction_planes(&h.app.session)
        .into_iter()
        .find(|(fid, _, _)| *fid == id)
        .map(|(_, _, pl)| pl)
        .expect("the plane");
    let normal = plane.normal();
    assert!(normal.x.abs() < 1e-6 && (normal.y + 1.0).abs() < 1e-6 && normal.z.abs() < 1e-6, "the plane stands turned: {plane:?}");
}

/// #2474, #2494: every construct tool asks for what it needs. Started from the toolbar with
/// nothing selected, none of them runs its command and reports that `a` (or `face`, `edge`…)
/// is required; a construct command added later without a dialog fails here too.
#[test]
fn every_construct_tool_opens_a_dialog_instead_of_failing() {
    let mut h = crate::scenario::Harness::new();
    // A body, so the tools that need one are enabled.
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    let commands = h.app.session.execute("engine.commands", &json!({})).unwrap();
    // The best-fit plane is for scripts and agents so far: it has no dialog to open.
    let by_command_only = ["construct.plane.best_fit"];
    let ids: Vec<String> = commands
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .filter(|id| id.starts_with("construct.") && !by_command_only.contains(id))
        .map(String::from)
        .collect();
    assert!(ids.len() >= 17, "{ids:?}");
    for id in &ids {
        h.app.session.selection.clear();
        h.app.status = None;
        h.app.start(id);
        h.frames(1);
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(!status.contains("is required"), "{id}: {status}");
        assert!(h.app.dialog.as_ref().is_some_and(|d| !d.inputs.is_empty()), "{id} opens a dialog that asks for picks");
        crate::dialogs::cancel(&mut h.app);
    }
}

/// #2167: Delete Face asks for its faces instead of failing with "`faces` must be a list of
/// points or face names". Started with nothing selected it opens a dialog; with a face picked
/// first it takes that face, and OK takes the fillet off.
#[test]
fn delete_face_asks_for_faces_and_takes_the_preselected_one() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"B"})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[40,15,20]],"radius":5})).unwrap();
    let volume = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().body("B").unwrap().mesh().measure().volume;
    let filleted = volume(&h);

    h.app.session.selection.clear();
    h.app.start("face.delete");
    h.frames(1);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(!status.contains("must be a list"), "{status}");
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.inputs.is_empty()), "Delete Face opens a dialog that asks for faces");
    crate::dialogs::cancel(&mut h.app);

    // A point on the fillet's surface, 45 degrees round from its axis (35, y, 15).
    let r = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let point = Vec3::new(35.0 + r, 15.0, 15.0 + r);
    h.app.session.selection = vec![crate::dialogs::face_sel(&h.app.session, point).expect("the fillet face")];
    h.app.start("face.delete");
    h.frames(1);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1, "the selected face fills the input");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!(volume(&h) > filleted + 1.0, "the rounded edge is square again");
}

/// #18645, #4510: Delete Face with Heal unchecked leaves an open surface body rather than failing to heal.
#[test]
fn delete_face_without_healing_leaves_an_open_surface_body() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.remember_dialog_values = true;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Box"})).unwrap();

    let top_face = crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 10.0, 20.0)).expect("top face");
    h.app.session.selection = vec![top_face];
    h.app.start("face.delete");
    h.frames(1);

    match h.app.dialog.as_mut().map(|d| &mut d.kind) {
        Some(crate::dialogs::Kind::DeleteFaces { heal }) => {
            assert!(*heal, "Delete Face defaults to heal: true");
            *heal = false;
        }
        other => panic!("expected Kind::DeleteFaces, got {other:?}"),
    }

    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));

    let st = h.app.session.world_state().unwrap();
    let body = &st.body("Box").unwrap().body;
    assert!(body.is_surface(), "body is now a surface quilt");
    assert_eq!(body.face_count(), 5, "top face was deleted without healing");

    // Re-editing from timeline preserves heal: false (verifying against fresh defaults with memory off)
    let doc = &h.app.session.doc;
    let feat = doc.features.last().expect("DeleteFace feature");
    h.app.preferences.remember_dialog_values = false;
    let edit_dialog = crate::dialogs::for_feature(&h.app, feat.id, None).expect("edit dialog");
    assert!(matches!(edit_dialog.kind, crate::dialogs::Kind::DeleteFaces { heal: false }), "heal: false preserved in timeline edit");
    h.app.preferences.remember_dialog_values = true;

    // The next face.delete invocation remembers heal: false
    h.app.session.selection.clear();
    h.app.start("face.delete");
    h.frames(1);
    assert!(
        matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::DeleteFaces { heal: false })),
        "heal toggle is remembered across uses"
    );
    crate::dialogs::cancel(&mut h.app);
}

/// #18645, #4510: Delete Face dialog has a Heal toggle that starts enabled (heal: true)
/// across all tabs (preserving previous default solid behavior without changing defaults),
/// and can be unchecked to delete faces without healing leaving open surface bodies.
#[test]
fn delete_face_defaults_to_heal_true() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.remember_dialog_values = false;

    for tab in ["SOLID", "SURFACE"] {
        h.app.ui.tab = tab.into();
        h.app.start("face.delete");
        h.frames(1);
        assert!(
            matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::DeleteFaces { heal: true })),
            "Delete Face in {tab} tab defaults to heal: true"
        );
        crate::dialogs::cancel(&mut h.app);
    }

    // Context menu / command search path started while in Surface tab
    h.app.ui.tab = "SURFACE".into();
    h.app.command_tab_before_start = Some("SURFACE".into());
    h.app.start("face.delete");
    h.frames(1);
    assert!(
        matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::DeleteFaces { heal: true })),
        "Delete Face started from search/context menu in Surface tab defaults to heal: true"
    );
    crate::dialogs::cancel(&mut h.app);
}

/// A blind hole's wall picked alone: the healer refuses it, so the floor it closes in goes too.
/// The dialog's preview marks the floor on the plate as it was, apart from the picked wall, and
/// says so under the picks; OK deletes both and the status line says it once.
#[test]
fn delete_face_dialog_marks_and_names_the_floor_a_blind_holes_wall_takes() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [30, 20, 5], "radius": 3, "height": 6, "body_name": "Drill"})).unwrap();
    h.app.run("solid.combine", json!({"target": "Plate", "tools": ["Drill"], "operation": "cut"})).unwrap();
    let before = h.app.session.model.state();
    let plate = before.body("Plate").expect("the plate");
    let floor = solidcraft_engine::doc::appearance::face_index_at(plate, Vec3::new(30.0, 20.0, 5.0)).expect("the hole's floor");
    let floor_tris = plate.mesh().tri_face.iter().filter(|f| **f as usize == floor).count();
    assert!(floor_tris > 0);

    h.app.session.selection = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(33.0, 20.0, 7.5)).expect("the hole's wall")];
    h.app.start("face.delete");
    h.frames_after_preview(4);
    let grown = h.app.preview.grown.clone().expect("the preview takes the floor with the wall");
    assert_eq!((grown.body.as_str(), grown.faces.as_slice()), ("Plate", [floor].as_slice()));
    let line = "Delete Face: also removed 1 face (the face closed in by the pick)";
    assert!(h.widget(line).is_some(), "the dialog says so before OK");

    // The second highlight: the floor's triangles drawn through the model in the dropped-material
    // colour, and nothing else drawn that way.
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    let built = crate::preview::compute(&h.app.session, &commands, colors).unwrap();
    let mut scene = built.scene;
    let lost = scene.color(colors.lost);
    let records: Vec<&[u8]> = scene.xray.chunks(32).collect();
    assert_eq!(records.len(), 3 * floor_tris);
    assert!(records.iter().all(|r| r[24..28] == lost.0.to_le_bytes()));

    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.status.as_ref().map(|s| s.0.as_str()), Some(line));
    let after = h.app.session.model.state();
    let plate = &after.body("Plate").unwrap().body;
    assert_eq!(plate.face_count(), 6, "the plate is whole again");
}

/// #36916: Delete Face with Tangent Chain on takes a pocket's flat and round walls from a click on
/// one of them, and Apply keeps the dialog open, with the switch on, for the next pocket.
#[test]
fn delete_face_takes_tangent_walls_in_one_click_and_stays_open_for_the_next() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 10, "body_name": "Plate"})).unwrap();
    let volume =
        |h: &crate::scenario::Harness| solidcraft_engine::kernel::measure(&h.app.session.model.state().body("Plate").unwrap().body).unwrap().volume;
    let whole = volume(&h);
    for (name, x) in [("One", 10.0), ("Two", 50.0)] {
        h.app.run("solid.box", json!({"corner": [x, 10, -5], "length": 20, "width": 20, "height": 20, "body_name": name})).unwrap();
        let corners: Vec<_> = [(0.0, 10.0), (20.0, 10.0), (0.0, 30.0), (20.0, 30.0)].map(|(dx, y)| json!([x + dx, y, 5])).into();
        h.app.run("solid.fillet", json!({"body": name, "edges": corners, "radius": 4})).unwrap();
        h.app.run("solid.combine", json!({"target": "Plate", "tools": [name], "operation": "cut"})).unwrap();
    }
    let wall = |h: &crate::scenario::Harness, x: f64| crate::dialogs::face_sel(&h.app.session, Vec3::new(x, 20.0, 5.0)).expect("a pocket's wall");
    let picks = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().inputs[0].items.clone();

    h.app.start("face.delete");
    h.frames(2);
    let first = wall(&h, 10.0);
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, first.clone());
    h.frames(1);
    assert_eq!(picks(&h), vec![first.clone()], "Tangent Chain is off to begin with");
    h.step(&json!({"click": {"handle": "dialog:Tangent Chain"}})).unwrap();
    assert_eq!(picks(&h).len(), 8, "four flat walls and four round corners");
    h.step(&json!({"click": {"handle": "dialog:Tangent Chain"}})).unwrap();
    assert_eq!(picks(&h), vec![first], "unticked, the face picked by hand is left");
    h.step(&json!({"click": {"handle": "dialog:Tangent Chain"}})).unwrap();

    h.frames_after_preview(2);
    h.step(&json!({"widget": "Apply"})).unwrap();
    h.frames_after_preview(2);
    assert!(picks(&h).is_empty(), "open for the next pocket: {:?}", h.app.dialog.as_ref().unwrap().error);
    assert!((volume(&h) - whole).abs() > 100.0, "the second pocket is still there");

    let second = wall(&h, 50.0);
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, second);
    h.frames_after_preview(2);
    assert_eq!(picks(&h).len(), 8, "the switch stayed on");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!((volume(&h) - whole).abs() < 1e-6, "the plate is whole again");
    assert_eq!(h.app.session.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::DeleteFace { .. })).count(), 2);
}

/// #2494: two planes selected first, Axis Through Two Planes takes both and makes the axis
/// where they meet.
#[test]
fn axis_through_two_preselected_planes_builds_their_intersection() {
    let mut h = crate::scenario::Harness::new();
    h.app.session.selection = vec![Sel::Plane { name: "XY".into(), feature: None }, Sel::Plane { name: "XZ".into(), feature: None }];
    h.app.start("construct.axis.two_planes");
    h.frames(1);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Construct { .. }));
    assert_eq!((d.inputs[0].items.len(), d.inputs[1].items.len()), (1, 1), "each plane fills one input");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let axes = solidcraft_engine::view::construction_axes(&h.app.session);
    let (_, _, _, dir) = axes.first().expect("the axis");
    assert!(dir.cross(Vec3::X).len() < 1e-6, "XY and XZ meet along X: {dir:?}");
}

/// #2474: Plane Through Two Edges takes two edges picked in the dialog.
#[test]
fn plane_through_two_picked_edges() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.start("construct.plane.two_edges");
    h.frames(1);
    let edge = |p: Vec3| Sel::Edge { body: "Body1".into(), index: 0, point: p };
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![edge(Vec3::new(10.0, 0.0, 20.0))];
    d.inputs[1].items = vec![edge(Vec3::new(0.0, 10.0, 20.0))];
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (_, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6 && (pl.origin.z - 20.0).abs() < 1e-6, "the top face's plane: {pl:?}");
}

fn axis_point_evidence(h: &mut crate::scenario::Harness, name: &str) {
    if let Ok(dir) = std::env::var("SOLIDCRAFT_AXIS_POINT_EVIDENCE") {
        // Real egui output, with the font/icon texture deltas retained for the rasteriser.
        h.ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&h.ctx);
        let mut textures = std::collections::HashMap::new();
        let mut output = None;
        for frame in 0..12 {
            let mut drawn = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.))),
                    time: Some(frame as f64 / 60.),
                    ..Default::default()
                },
                |ui| h.app.ui(ui),
            );
            crate::ui_kit::test_textures_update(&mut textures, &drawn.textures_delta);
            drawn.textures_delta.clear();
            output = Some(drawn);
        }
        let output = output.unwrap();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600., 1000.));
        let image = crate::ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, bounds, &textures);
        std::fs::create_dir_all(&dir).unwrap();
        image.save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

/// An axis and an off-axis point fill the form and stay associative through an unchanged edit.
#[test]
fn plane_through_axis_and_point_preselects_creates_and_reopens_exact_references() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("construct.point.vertex", json!({"point":{"point":[20,10,0]},"name":"Peg"})).unwrap();
    h.app.session.selection = vec![Sel::Axis { name: "Z".into(), feature: None }, Sel::ConstructionPoint { name: "Peg".into(), feature: None }];
    h.app.ui.tab = "MODEL".into();
    h.frames(4);
    h.step(&json!({"click":{"handle":"panel:MODEL:CONSTRUCT"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dropdown:construct.plane.axis_point"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("axis-and-point form");
    assert_eq!((d.inputs[0].items.len(), d.inputs[1].items.len()), (1, 1));
    assert_eq!((d.inputs[0].label, d.inputs[1].label), ("Axis", "Point"));
    axis_point_evidence(&mut h, "axis-point-dialog");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(3);
    axis_point_evidence(&mut h, "axis-point-result");
    let (id, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!(pl.normal().dot(Vec3::Z).abs() < 1e-6);
    assert!((Vec3::new(20., 10., 0.) - pl.origin).dot(pl.normal()).abs() < 1e-6);
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(id);
    h.frames(2);
    assert!(h.app.dialog.is_some(), "construction plane can be edited");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.to_json(), before, "reopening and OK preserves saved references");
}

#[test]
fn plane_through_axis_and_point_edit_replaces_only_the_picked_saved_reference() {
    let mut h = crate::scenario::Harness::new();
    let made = h.app.run("construct.plane.axis_point", json!({"axis":{"axis":"Z"},"point":{"point":[10,0,0]},"name":"Fence"})).unwrap();
    let id = made["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(1);
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.active = 0;
        d.pick(&h.app.session, Sel::Axis { name: "Y".into(), feature: None });
    }
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let (_, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().unwrap();
    assert!(pl.normal().cross(Vec3::Z).len() < 1e-6, "Y and fixed [10,0,0] define XY: {pl:?}");
    let definition = h.app.run("timeline.inspect", json!({"feature":"Fence"})).unwrap();
    assert_eq!(definition["definition"]["plane"]["point"], json!({"type":"point","p":[10.,0.,0.]}));
}

#[test]
fn plane_through_axis_and_point_edit_in_a_moved_component_keeps_its_fixed_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":"Part:1","translate":[50,20,0]})).unwrap();
    let made = h.app.run("construct.plane.axis_point", json!({"axis":{"axis":"Z"},"point":{"point":[60,20,0]},"name":"Fence"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "editing maps saved local references through world and back once");
}

/// #12022: Plane Through Two Edges, Plane Through Three Points and Perpendicular Plane reopen
/// their own form from Edit Feature (not the command box with an empty `timeline.edit`), every
/// pick shown, and OK unchanged keeps the saved references exactly.
#[test]
fn every_plane_made_of_picks_reopens_its_form_and_ok_keeps_its_references() {
    let cases = [
        ("construct.plane.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [20, 30, 20]}})),
        ("construct.plane.three_points", json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"point": [0, 30, 0]}})),
        (
            "construct.plane.three_points",
            json!({"a": {"vertex": [0, 0, 20]}, "b": {"construct_point": "Peg"}, "c": {"sketch": "Marks", "point": "m"}}),
        ),
        ("construct.plane.perpendicular", json!({"plane": {"face": [20, 15, 0]}, "line": {"edge": [20, 0, 0]}})),
        ("construct.plane.perpendicular", json!({"plane": "XZ", "line": {"axis": "Z"}})),
        ("construct.plane.axis_point", json!({"axis": {"edge": [0, 0, 10]}, "point": {"vertex": [40, 30, 20]}})),
    ];
    for (command, params) in cases {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("construct.point.vertex", json!({"point": {"vertex": [40, 30, 0]}, "name": "Peg"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Marks"})).unwrap();
        h.app.run("sketch.point", json!({"point": [0, 30], "id": "m"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        let before = h.app.session.doc.to_json();
        h.app.edit_feature(id);
        h.frames(2);
        assert!(!h.app.ui.palette_open, "{command} {params}: no command box");
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} {params}: the plane's form"));
        assert!(matches!(&d.kind, crate::dialogs::Kind::Construct { command: c, .. } if *c == command), "{command}: {:?}", d.kind);
        assert!(d.inputs.iter().all(|i| i.items.len() == 1), "{command} {params}: every pick shown: {:?}", d.inputs);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command} {params}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(h.app.session.doc.to_json(), before, "{command} {params}: OK unchanged keeps the saved references");
    }
}

/// #12022: a new pick in a reopened Plane Through Three Points replaces only its own point.
#[test]
fn plane_through_three_points_edit_replaces_only_the_picked_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let made = h
        .app
        .run(
            "construct.plane.three_points",
            json!({"a": {"vertex": [0, 0, 20]}, "b": {"vertex": [40, 0, 20]}, "c": {"point": [0, 30, 20]}, "name": "Lid"}),
        )
        .unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    {
        // A saved point shows where it is in the model, not a sketch's (0, 0).
        let d = h.app.dialog.as_ref().unwrap();
        let labels: Vec<String> = d
            .inputs
            .iter()
            .map(|i| crate::dialogs::selection_label(&h.app.session, h.app.preferences.origin_plane_names, d, i, &i.items[0]))
            .collect();
        assert_eq!(labels, ["(0.00, 0.00, 20.00) mm", "(40.00, 0.00, 20.00) mm", "(0.00, 30.00, 20.00) mm"]);
    }
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.active = 2;
        d.pick(&h.app.session, Sel::Vertex { body: "Body1".into(), point: Vec3::new(40., 30., 0.) });
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let definition = h.app.run("timeline.inspect", json!({"feature": "Lid"})).unwrap();
    let plane = &definition["definition"]["plane"];
    assert_eq!(plane["a"]["type"], "vertex", "{plane}");
    assert_eq!(plane["a"]["at"], json!([0., 0., 20.]), "{plane}");
    assert_eq!(plane["c"]["at"], json!([40., 30., 0.]), "the new pick: {plane}");
    let (_, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|(_, n, _)| n == "Lid").unwrap();
    assert!(pl.normal().dot(Vec3::Z).abs() < 1. - 1e-6, "the plane tilts to the new point: {pl:?}");
}

/// #12022: in a moved component, an unchanged edit of a plane through three points maps its
/// saved references through the world and back once.
#[test]
fn plane_through_three_points_edit_in_a_moved_component_keeps_its_points() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0]})).unwrap();
    let made = h
        .app
        .run(
            "construct.plane.three_points",
            json!({"a": {"point": [50, 20, 0]}, "b": {"point": [60, 20, 0]}, "c": {"point": [50, 20, 10]}, "name": "Wall"}),
        )
        .unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    assert!(h.app.dialog.is_some(), "the plane's form");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "editing maps saved local references through world and back once");
}

/// #28024: every construction axis reopens its own form from Edit Feature (instead of
/// "Nothing to Edit"), every pick shown, and OK unchanged keeps the saved references exactly.
#[test]
fn every_axis_kind_reopens_its_form_and_ok_keeps_its_references() {
    let cases = [
        ("construct.axis.through_cylinder", json!({"face": {"face": [65, 0, 5]}})),
        ("construct.axis.normal_to_face", json!({"face": {"face": [20, 15, 20]}, "point": {"point": [20, 15, 25]}})),
        ("construct.axis.two_planes", json!({"a": "XZ", "b": "YZ"})),
        ("construct.axis.two_points", json!({"a": {"vertex": [0, 0, 0]}, "b": {"point": [40, 30, 20]}})),
        ("construct.axis.edge", json!({"edge": {"edge": [20, 0, 0]}})),
    ];
    for (command, params) in cases {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [60, 0, 0], "radius": 5, "height": 10})).unwrap();
        let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        let before = h.app.session.doc.to_json();
        h.app.edit_feature(id);
        h.frames(2);
        assert!(!h.app.ui.palette_open, "{command} {params}: no command box");
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} {params}: the axis's form"));
        assert!(matches!(&d.kind, crate::dialogs::Kind::Construct { command: c, .. } if *c == command), "{command}: {:?}", d.kind);
        assert!(d.inputs.iter().all(|i| i.items.len() == 1), "{command} {params}: every pick shown: {:?}", d.inputs);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command} {params}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(h.app.session.doc.to_json(), before, "{command} {params}: OK unchanged keeps the saved references");
    }
}

/// Edit Feature of a construction point opens its form, as of an axis, for every kind of point.
#[test]
fn every_point_kind_reopens_its_form_and_ok_keeps_its_references() {
    let cases = [
        ("construct.point.vertex", json!({"point": {"vertex": [40, 30, 20]}})),
        ("construct.point.two_edges", json!({"a": {"edge": [20, 0, 0]}, "b": {"edge": [40, 15, 0]}})),
        ("construct.point.three_planes", json!({"a": {"face": [40, 15, 10]}, "b": {"face": [20, 30, 10]}, "c": {"face": [20, 15, 20]}})),
        ("construct.point.center", json!({"of": {"edge": [65, 0, 10]}})),
        ("construct.point.edge_plane", json!({"edge": {"edge": [20, 0, 0]}, "plane": "YZ"})),
        ("construct.point.average", json!({"points": [{"vertex": [0, 0, 0]}, {"point": [40, 30, 20]}, {"vertex": [40, 0, 0]}]})),
    ];
    for (command, params) in cases {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("solid.cylinder", json!({"base": [60, 0, 0], "radius": 5, "height": 10})).unwrap();
        let id = h.app.run(command, params.clone()).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);
        let before = h.app.session.doc.to_json();
        h.app.edit_feature(id);
        h.frames(2);
        assert!(!h.app.ui.palette_open, "{command} {params}: no command box");
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} {params}: the point's form"));
        assert!(matches!(&d.kind, crate::dialogs::Kind::Construct { command: c, .. } if *c == command), "{command}: {:?}", d.kind);
        let shown = if command == "construct.point.average" { 3 } else { 1 };
        assert!(d.inputs.iter().all(|i| i.items.len() == shown), "{command} {params}: every pick shown: {:?}", d.inputs);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command} {params}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(h.app.session.doc.to_json(), before, "{command} {params}: OK unchanged keeps the saved references");
    }
}

/// A point taken out of a reopened Point at Average of Points leaves the average.
#[test]
fn point_average_edit_drops_a_removed_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let points = json!([{"vertex": [0, 0, 0]}, {"vertex": [40, 0, 0]}, {"vertex": [40, 30, 0]}]);
    let made = h.app.run("construct.point.average", json!({"points": points, "name": "Mid"})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    {
        let d = h.app.dialog.as_mut().expect("the point's form");
        let last = d.inputs[0].items.last().cloned().expect("the saved points are shown");
        d.remove_listed(&h.app.session, 0, 2, &last);
        assert_eq!(d.inputs[0].items.len(), 2, "{:?}", d.inputs[0].items);
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let points = solidcraft_engine::view::construction_points(&h.app.session);
    let mid = points.iter().find(|(_, name, _)| name == "Mid").map(|(_, _, at)| *at);
    assert!(mid.is_some_and(|at| at.dist(Vec3::new(20., 0., 0.)) < 1e-6), "the average of the two points left: {mid:?}");
}

/// The rows left in a reopened Point at Average of Points keep their saved references: a fixed
/// point stays a fixed point, not the vertex nearest it, and a component origin stays in the list.
#[test]
fn point_average_edit_keeps_the_references_of_the_rows_left() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    let origin = format!("o:{}/origin/O", part["occurrence"].as_u64().unwrap());
    h.app.run("solid.box", json!({"length": 100, "width": 100, "height": 100})).unwrap();
    let points = json!([origin, {"point": [10, 10, 10]}, {"point": [20, 10, 10]}, {"point": [30, 10, 10]}]);
    let made = h.app.run("construct.point.average", json!({"points": points, "name": "Mid"})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    {
        let d = h.app.dialog.as_mut().expect("the point's form");
        assert_eq!(d.inputs[0].items.len(), 4, "every saved point is a row, the origin too: {:?}", d.inputs[0].items);
        let last = d.inputs[0].items[3].clone();
        d.remove_listed(&h.app.session, 0, 3, &last);
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let definition = h.app.run("timeline.inspect", json!({"feature": "Mid"})).unwrap();
    let kept: Vec<_> = definition["definition"]["def"]["points"].as_array().unwrap().iter().map(|p| p["type"].clone()).collect();
    assert_eq!(kept, [json!("datum"), json!("point"), json!("point")], "{definition}");
    let points = solidcraft_engine::view::construction_points(&h.app.session);
    let mid = points.iter().find(|(_, name, _)| name == "Mid").map(|(_, _, at)| *at);
    assert!(
        mid.is_some_and(|at| at.dist(Vec3::new(10., 20. / 3., 20. / 3.)) < 1e-6),
        "(0+10+20, 0+10+10, 0+10+10) / 3: the average of the origin and the two points left: {mid:?}"
    );
}

/// In a moved component, an unchanged edit of a point at an average maps its saved references
/// through the world and back once, as an axis's are.
#[test]
fn point_average_edit_in_a_moved_component_keeps_its_points() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0]})).unwrap();
    let made = h.app.run("construct.point.average", json!({"points": [{"point": [50, 20, 0]}, {"point": [60, 20, 10]}], "name": "Mid"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    assert!(h.app.dialog.is_some(), "the point's form");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "editing maps saved local references through world and back once");
}

/// #28024: a new pick in a reopened Axis Through Two Points replaces only its own point.
#[test]
fn axis_through_two_points_edit_replaces_only_the_picked_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    let made = h.app.run("construct.axis.two_points", json!({"a": {"vertex": [0, 0, 0]}, "b": {"point": [40, 30, 20]}, "name": "Brace"})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.active = 1;
        d.pick(&h.app.session, Sel::Vertex { body: "Body1".into(), point: Vec3::new(40., 30., 0.) });
    }
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let definition = h.app.run("timeline.inspect", json!({"feature": "Brace"})).unwrap();
    let def = &definition["definition"]["def"];
    assert_eq!(def["a"]["type"], "vertex", "{def}");
    assert_eq!(def["a"]["at"], json!([0., 0., 0.]), "{def}");
    assert_eq!(def["b"]["type"], "vertex", "the new pick: {def}");
    assert_eq!(def["b"]["at"], json!([40., 30., 0.]), "the new pick: {def}");
}

/// #28024: in a moved component, an unchanged edit of an axis through two points maps its saved
/// references through the world and back once.
#[test]
fn axis_through_two_points_edit_in_a_moved_component_keeps_its_points() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0]})).unwrap();
    let made = h.app.run("construct.axis.two_points", json!({"a": {"point": [50, 20, 0]}, "b": {"point": [60, 20, 10]}, "name": "Brace"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    assert!(h.app.dialog.is_some(), "the axis's form");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "editing maps saved local references through world and back once");
}

/// #28024: in a moved component, an axis through a cylinder finds its face again. The refill
/// helpers read a saved point in the frame of the body it lies on and place it themselves, so the
/// reopened form asks them with the reference already in the world.
#[test]
fn axis_through_cylinder_edit_in_a_moved_component_shows_its_face_again() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 20, 0]})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [60, 20, 0], "radius": 5, "height": 10})).unwrap();
    let made = h.app.run("construct.axis.through_cylinder", json!({"face": {"face": [65, 20, 5]}, "name": "Spine"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the axis's form");
    assert!(d.inputs.iter().all(|i| i.items.len() == 1), "the face is shown: {:?}", d.inputs);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    // The reference is the same face in the component's own frame, not a world point.
    let definition = h.app.run("timeline.inspect", json!({"feature": "Spine"})).unwrap();
    let face = &definition["definition"]["def"]["face"];
    assert_eq!(face["type"], "face", "{face}");
    assert_eq!(face["at"], json!([15., 0., 5.]), "the picked point stays in the component's frame: {face}");
    let axes = solidcraft_engine::view::construction_axes(&h.app.session);
    assert!(axes.iter().any(|(_, name, _, dir)| name == "Spine" && dir.z.abs() > 1. - 1e-6), "the axis still runs along the cylinder: {axes:?}");
    // Making the axis named the cylinder's face where the component shows it (#30211), so the
    // edit changes nothing at all.
    assert_eq!(face["name"], "F3:side", "{face}");
    assert_eq!(h.app.session.doc.to_json(), before, "nothing else changes");
}

/// #28024: an edit starts from the saved axis. A plane selected before Edit Feature does not stand
/// in for a saved reference the reopened form cannot show.
#[test]
fn axis_edit_does_not_take_a_preselection_for_a_saved_plane() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let made = h
        .app
        .run("construct.axis.two_planes", json!({"a": {"plane": {"origin": [0, 0, 0], "normal": [0, 0, 1]}}, "b": "YZ", "name": "Corner"}))
        .unwrap();
    let before = h.app.session.doc.to_json();
    h.app.run("select.set", json!({"items": [{"type": "plane", "name": "XZ"}]})).unwrap();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the axis's form");
    assert!(d.inputs[0].items.is_empty(), "the preselected XZ is not the saved plane: {:?}", d.inputs);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "OK unchanged keeps the saved references");
}

/// #28024: a saved reference that no selection chip can stand for (a component origin point) is
/// still the input's value, so an unchanged edit of the axis completes and keeps it.
#[test]
fn axis_edit_keeps_a_reference_no_chip_can_show() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let part = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    let origin = format!("o:{}/origin/O", part["occurrence"].as_u64().unwrap());
    let made = h.app.run("construct.axis.two_points", json!({"a": origin, "b": {"point": [0, 0, 20]}, "name": "Mast"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the axis's form");
    assert!(d.inputs[0].items.is_empty(), "a component origin has no chip: {:?}", d.inputs);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "OK unchanged keeps the saved references");
}

/// #28024: a right-click confirms a reopened axis whose saved references have no chip, as OK and
/// Enter do. The references kept in the dialog's `extra` are the inputs' values, so no input asks
/// for a pick and the right-click runs OK instead of moving between the two.
#[test]
fn a_right_click_confirms_an_axis_edit_whose_references_have_no_chip() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.preferences.right_click_confirms = true;
    let made = h
        .app
        .run(
            "construct.axis.two_planes",
            json!({
                "a": {"plane": {"origin": [0, 0, 0], "normal": [0, 0, 1]}},
                "b": {"plane": {"origin": [0, 0, 0], "normal": [0, 1, 0]}},
                "name": "Corner"
            }),
        )
        .unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("the axis's form");
    assert!(d.inputs.iter().all(|i| i.items.is_empty()), "neither saved plane has a chip: {:?}", d.inputs);
    h.step(&json!({"click": {"world": [-30, -30, 0]}, "button": "right"})).unwrap();
    for _ in 0..30 {
        if h.app.dialog.is_none() {
            break;
        }
        h.frames(1);
    }
    let left = h.app.dialog.as_ref().map(|d| (d.active, d.error.clone()));
    assert!(h.app.dialog.is_none(), "the right-click ran OK: {left:?}");
    // The documents are compared as JSON values, as the tests beside this one do: the engine
    // writes a saved plane's directions back with the zero of the other sign, which is the same
    // number.
    let after: serde_json::Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(after, serde_json::from_str::<serde_json::Value>(&before).unwrap(), "an unchanged edit keeps the saved references");
}

/// #11228: a plane through an axis and a snapped middle reopens to edit and keeps the snap.
#[test]
fn plane_through_axis_and_a_snapped_point_reopens_and_keeps_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    let snap = json!({"type":"snap","of":{"type":"edge","at":[10,0,20]},"kind":"middle","at":[20,0,20]});
    let made = h.app.run("construct.plane.axis_point", json!({"axis":{"axis":"Z"},"point":snap,"name":"Fence"})).unwrap();
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(made["feature"].as_u64().unwrap());
    h.frames(1);
    assert!(h.app.dialog.is_some(), "the edit opens its dialog");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.to_json(), before, "the saved snap reference is kept");
}

/// #14695: Plane Along Path and Plane Through Point, Square To Line have a Distance, left out of the
/// command while it is empty; Edit on a plane with one opens on its picks and its distance.
#[test]
fn planes_along_a_path_and_square_to_a_line_take_a_distance() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Box"})).unwrap();
    let edge = json!({"edge": [20, 0, 0]});
    for (command, picks) in [
        ("construct.plane.along_path", json!({"path": edge, "t": 0})),
        ("construct.plane.square_to_line", json!({"line": edge, "point": {"vertex": [40, 30, 0]}})),
    ] {
        let mut p = picks.clone();
        p["distance"] = json!("8 mm");
        let id = h.app.run(command, p).unwrap()["feature"].as_u64().unwrap();
        let at = |h: &crate::scenario::Harness| {
            solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|x| x.0 == id).unwrap().2.origin.x
        };
        let first = at(&h);
        h.app.edit_feature(id);
        h.frames(1);
        let d = h.app.dialog.as_mut().unwrap();
        assert!(d.inputs.iter().filter(|i| i.accept != 0).take(2).all(|i| !i.items.is_empty()), "{command}: its picks are shown: {:?}", d.inputs);
        let distance = match &mut d.kind {
            Kind::PathPlane { distance, .. } | Kind::Construct { distance: Some(distance), .. } => distance,
            other => panic!("{command}: {other:?}"),
        };
        assert_eq!(distance, "8 mm", "{command}");
        *distance = "3 mm".into();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert!(((at(&h) - first).abs() - 5.0).abs() < 1e-9, "{command}: from {first} to {}", at(&h));
        h.app.edit_feature(id);
        h.frames(1);
        match &mut h.app.dialog.as_mut().unwrap().kind {
            Kind::PathPlane { distance, .. } | Kind::Construct { distance: Some(distance), .. } => distance.clear(),
            other => panic!("{command}: {other:?}"),
        }
        h.step(&json!({"key":"Enter"})).unwrap();
        let saved = serde_json::to_value(&h.app.session.doc.feature(id).unwrap().kind).unwrap();
        assert!(saved["plane"].get("distance").is_none(), "{command}: {saved}");
        assert!(((at(&h) - first).abs() - 8.0).abs() < 1e-9, "{command}: {}", at(&h));
    }
}

/// Point Along Path asks for its position too, and a missing pick names the input.
#[test]
fn point_along_path_has_its_position_and_missing_picks_are_named() {
    let mut h = crate::scenario::Harness::new();
    h.app.start("construct.point.along_path");
    h.frames(1);
    assert!(matches!(&h.app.dialog.as_ref().unwrap().kind, Kind::Construct { t: Some(t), .. } if t == "0.5"));
    h.step(&json!({"key":"Enter"})).unwrap();
    let e = h.app.dialog.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
    assert!(e.contains("path"), "{e}");
}

/// #17154: while Point Along Path is open, the view marks where the point will land, and the mark
/// follows the Position. Edit on the saved point reopens the dialog with its path and Position,
/// and OK moves the point.
#[test]
fn point_along_path_previews_its_position_and_edits_in_place() {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Rail"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.options", json!({"sketch_3d":true})).unwrap();
    let curve = h.app.run("sketch.line3d", json!({"points":[[0,0,0],[40,0,0]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.set_origin_shown(false);
    h.settle();
    // A star of three lines through `p` in the view's highlight overlay.
    let marked = |h: &crate::scenario::Harness, p: Vec3| {
        let scene = crate::viewport::build_highlight(&h.app);
        let middles: Vec<Vec3> = [&scene.lines, &scene.overlay]
            .into_iter()
            .flat_map(|bytes| bytes.chunks(crate::gpu::LINE_SIZE).filter(|c| c.len() == crate::gpu::LINE_SIZE))
            .map(|c| {
                let f = |i: usize| f64::from(f32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap()));
                Vec3::new((f(0) + f(3)) / 2.0, (f(1) + f(4)) / 2.0, (f(2) + f(5)) / 2.0)
            })
            .collect();
        middles.iter().filter(|m| m.dist(p) < 1e-3).count() >= 3
    };
    h.app.start("construct.point.along_path");
    h.frames(1);
    let set_t = |h: &mut crate::scenario::Harness, value: &str| {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::SketchCurve { id: curve.clone(), sketch: Some(sketch) }];
        let Kind::Construct { t: Some(t), .. } = &mut d.kind else { panic!("{:?}", d.kind) };
        *t = value.into();
    };
    set_t(&mut h, "0.25");
    wait_feature_preview(&mut h);
    assert!(marked(&h, Vec3::new(10.0, 0.0, 0.0)), "the mark at a quarter of the line: {:?}", h.app.preview.points);
    set_t(&mut h, "0.75");
    wait_feature_preview(&mut h);
    assert!(marked(&h, Vec3::new(30.0, 0.0, 0.0)), "the mark follows the Position: {:?}", h.app.preview.points);
    assert!(!marked(&h, Vec3::new(10.0, 0.0, 0.0)), "the old mark is gone");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let feature = h.app.session.doc.features.last().unwrap().clone();
    let at = |h: &crate::scenario::Harness| {
        solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == feature.id).map(|p| p.2)
    };
    assert!(at(&h).is_some_and(|p| p.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-6), "{:?}", at(&h));

    let (count, history) = (h.app.session.doc.features.len(), h.app.session.undo.len());
    h.app.edit_feature(feature.id);
    h.frames(2);
    let d = h.app.dialog.as_mut().expect("Edit opens the point's dialog");
    assert_eq!(d.inputs[0].items, vec![Sel::SketchCurve { id: curve.clone(), sketch: Some(sketch) }], "the path is picked");
    let Kind::Construct { command: "construct.point.along_path", t: Some(t), .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(t, "0.75", "the saved Position");
    *t = "0.5".into();
    wait_feature_preview(&mut h);
    assert!(marked(&h, Vec3::new(20.0, 0.0, 0.0)), "the edited point previews where it goes: {:?}", h.app.preview.points);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert_eq!(h.app.session.doc.features.len(), count, "edited in place, no new feature");
    assert_eq!(h.app.session.undo.len(), history + 1);
    assert!(at(&h).is_some_and(|p| p.dist(Vec3::new(20.0, 0.0, 0.0)) < 1e-6), "{:?}", at(&h));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.feature(feature.id).unwrap().kind, feature.kind);
}

/// #33741: while a round edge crosses the plane at two points, Point At Edge And Plane shows Other
/// side: the previewed point moves with it, OK saves it and Edit Feature brings it back. Picks with
/// one crossing show no check box.
#[test]
fn point_at_edge_and_plane_chooses_between_two_crossings() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"base": [0, 0, 0], "radius": 23, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"corner": [60, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
    h.app.set_origin_shown(false);
    h.settle();
    h.app.start("construct.point.edge_plane");
    h.frames(2);
    let shown = || crate::scenario::handle_at("dialog:Other side").is_some();
    let ticked = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Construct { other_side, .. } => *other_side,
        other => panic!("{other:?}"),
    };
    assert!(!shown(), "nothing picked yet");
    let round = crate::dialogs::edge_sel(&h.app.session, Vec3::new(23.0, 0.0, 20.0)).unwrap();
    let straight = crate::dialogs::edge_sel(&h.app.session, Vec3::new(80.0, 0.0, 20.0)).unwrap();
    let pick = |h: &mut crate::scenario::Harness, edge: &Sel| {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![edge.clone()];
        d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    };
    pick(&mut h, &round);
    wait_feature_preview(&mut h);
    assert!(shown(), "two crossings");
    let previewed = |h: &crate::scenario::Harness| h.app.preview.points.clone();
    let first = previewed(&h);
    let tick = |h: &mut crate::scenario::Harness, on: bool| {
        let Kind::Construct { other_side, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
        *other_side = Some(on);
        wait_feature_preview(h);
    };
    tick(&mut h, true);
    assert_ne!(format!("{:?}", previewed(&h)), format!("{first:?}"), "the preview moves to the other side");
    // A straight edge crosses once: the box goes, and its tick with it.
    pick(&mut h, &straight);
    wait_feature_preview(&mut h);
    assert!(!shown(), "one crossing");
    assert_eq!(ticked(&h), Some(false));

    pick(&mut h, &round);
    tick(&mut h, true);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let id = h.app.session.doc.features.last().unwrap().id;
    let at = |h: &crate::scenario::Harness| {
        solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == id).map(|p| p.2).unwrap()
    };
    let other = at(&h);
    assert!(other.x.abs() < 1e-6 && (other.y.abs() - 23.0).abs() < 1e-6, "{other:?}");
    let before = h.app.session.doc.to_json();
    h.app.edit_feature(id);
    h.frames(3);
    assert!(shown(), "editing it shows the check box");
    assert_eq!(ticked(&h), Some(true), "with the saved choice");
    h.step(&json!({"key": "Enter"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before, "OK unchanged keeps it");
    h.app.edit_feature(id);
    h.frames(3);
    tick(&mut h, false);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let now = at(&h);
    assert!(now.x.abs() < 1e-6 && (now.y + other.y).abs() < 1e-6, "unticked, the point is on the first side: {now:?}");
}

/// #33788 review: in a moved component, YZ is the component's own plane, so its round edge crosses
/// it at two points and Other side shows, while the point is made and while it is edited from the
/// root.
#[test]
fn point_at_edge_and_plane_in_a_moved_component_shows_other_side() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0]})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [100, 0, 0], "radius": 23, "height": 20})).unwrap();
    h.settle();
    h.app.start("construct.point.edge_plane");
    let round = crate::dialogs::edge_sel(&h.app.session, Vec3::new(123.0, 0.0, 20.0)).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![round];
    d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    wait_feature_preview(&mut h);
    let shown = || crate::scenario::handle_at("dialog:Other side").is_some();
    assert!(shown(), "two crossings");
    let Kind::Construct { other_side, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!() };
    *other_side = Some(true);
    h.frames(2);
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    let id = h.app.session.doc.features.last().unwrap().id;
    assert!(h.app.session.doc.to_json().contains("\"other_side\""), "the choice is saved");
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.edit_feature(id);
    h.frames(3);
    assert!(shown(), "editing it from the root shows the check box");
}

/// #17154 review: a point along a model edge reopens on its saved edge, and picking another edge
/// while editing moves the point there: the saved edge gives way to the new pick.
#[test]
fn editing_a_point_along_an_edge_takes_a_newly_picked_edge() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("construct.point.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": 0.5})).unwrap();
    h.app.set_origin_shown(false);
    h.settle();
    h.call("ui.view", json!({"view":"home"}));
    h.call("ui.view", json!({"view":"fit"}));
    let feature = h.app.session.doc.features.last().unwrap().clone();
    let at = |h: &crate::scenario::Harness| {
        solidcraft_engine::view::construction_points(&h.app.session).into_iter().find(|p| p.0 == feature.id).map(|p| p.2)
    };
    assert!(at(&h).is_some_and(|p| p.dist(Vec3::new(20.0, 0.0, 20.0)) < 1e-6), "{:?}", at(&h));
    h.app.edit_feature(feature.id);
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.extra.contains_key("path")), "the saved edge is kept until another is picked");
    h.step(&json!({"click":{"world":[40,15,20]}})).unwrap();
    h.frames(2);
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
    assert!(at(&h).is_some_and(|p| p.dist(Vec3::new(40.0, 15.0, 20.0)) < 1e-6), "the point moves to the new edge: {:?}", at(&h));
}

#[test]
fn preselected_sketch_tangent_chain_keeps_the_run_up_to_a_fork() {
    let mut app = app_with(json!([
        {"command":"sketch.create","params":{"plane":"XY","name":"Route"}},
        {"command":"sketch.line","params":{"points":[[0,0],[10,0],[20,0],[40,0]],"ids":["a","b","straight"]}},
        {"command":"sketch.line","params":{"points":[[20,0],[40,0.2]],"ids":["fork"]}},
        {"command":"sketch.finish","params":{}},
        {"command":"sketch.create","params":{"plane":"XY","name":"Other"}},
        {"command":"sketch.line","params":{"points":[[0,0],[10,0],[20,0]],"ids":["a","other"]}},
        {"command":"sketch.finish","params":{}}
    ]));
    let sketch = app.session.doc.find_feature("Route").unwrap().id;
    app.session.selection = vec![Sel::ExternalSketchCurve { sketch, id: "a".into() }];
    let mut d = crate::dialogs::Dialog::for_command(&app, "solid.pipe").unwrap();
    let pick = |id| crate::selection::curve_pick(id, sketch, None);
    assert_eq!(d.inputs[0].items, [pick("a")]);
    d.set_input_chain(&app.session, 0, true);
    assert_eq!(d.inputs[0].items, [pick("a"), pick("b")]);
    d.remove_listed(&app.session, 0, 1, &pick("b"));
    d.sync_input_chains(&app.session);
    assert!(d.inputs[0].items.is_empty());
}

/// Plane and Point Along Path with Tangent chain on light up the whole chain they run along,
/// the picked edge first; off, or where the chain is the edge alone, only the picked edge. Editing
/// a saved one shows its edge and chain picked again (#26900).
#[test]
fn along_path_lights_up_its_whole_tangent_chain() {
    let edges = |app: &SolveApp| app.highlighted().into_iter().filter(|s| matches!(s, Sel::Edge { .. })).collect::<Vec<_>>();
    // Pick `at` into a new dialog for `command` with Tangent chain `on`: what lights up.
    let lit = |h: &mut crate::scenario::Harness, command: &str, at: Vec3, on: bool| {
        h.app.dialog = None;
        h.app.session.selection.clear();
        h.step(&json!({"start": command})).unwrap();
        h.frames(2);
        let pick = crate::dialogs::edge_sel(&h.app.session, at).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![pick.clone()];
        match &mut d.kind {
            Kind::PathPlane { chain, .. } => *chain = on,
            Kind::Construct { chain, .. } => *chain = Some(on),
            other => panic!("{command}: {other:?}"),
        }
        let shown = edges(&h.app);
        assert_eq!(shown.first(), Some(&pick), "{command}: the pick first");
        shown
    };
    // The rim of a 40 × 30 × 20 box with its upright edges rounded: four sides and four rounds,
    // a closed chain.
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5})).unwrap();
    let front = Vec3::new(20.0, 0.0, 20.0);
    for command in ["construct.plane.along_path", "construct.point.along_path"] {
        assert_eq!(lit(&mut h, command, front, false).len(), 1, "{command}: off, only the pick");
        let on = lit(&mut h, command, front, true);
        assert_eq!(on.len(), 8, "{command}: the whole rim: {on:?}");
        assert!(on.iter().all(|e| matches!(e, Sel::Edge { point, .. } if (point.z - 20.0).abs() < 1e-6)), "{command}: {on:?}");
    }
    h.app.dialog = None;
    h.app.run("construct.plane.along_path", json!({"path": {"edge": [20, 0, 20]}, "t": 0.5, "chain": true})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.session.selection.clear();
    h.app.edit_feature(id);
    h.frames(2);
    assert_eq!(edges(&h.app).len(), 8, "editing it shows its whole chain: {:?}", edges(&h.app));
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.extra.contains_key("path")), "the saved edge is still what is sent");

    // One upright edge rounded: its round runs on into the front and left edges, which end at
    // corners, so the chain is open; the right edge has corners at both ends and is a chain alone.
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10]], "radius": 5})).unwrap();
    let round = Vec3::new(5.0 - 2.5 * std::f64::consts::SQRT_2, 5.0 - 2.5 * std::f64::consts::SQRT_2, 20.0);
    assert_eq!(lit(&mut h, "construct.plane.along_path", round, true).len(), 3, "the round, front and left edges");
    assert_eq!(lit(&mut h, "construct.plane.along_path", Vec3::new(40.0, 15.0, 20.0), true).len(), 1, "an edge alone");
}

/// Editing a Plane Along Path saved on an edge of a part that was moved shows that edge picked
/// where the part now stands: the saved point is in the part's frame (#26900).
#[test]
fn editing_a_plane_along_an_edge_of_a_moved_part_picks_that_edge() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 0, 0]})).unwrap();
    h.app.run("construct.plane.along_path", json!({"path": {"edge": [55, 0, 10]}, "t": 0.5})).unwrap();
    let id = h.app.session.doc.features.last().unwrap().id;
    h.app.session.selection.clear();
    h.app.edit_feature(id);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    let Some(Sel::Edge { body, point, .. }) = d.inputs[0].items.first() else { panic!("{:?}", d.inputs[0].items) };
    assert!(!body.is_empty() && point.dist(Vec3::new(55.0, 0.0, 10.0)) < 1e-6, "{body} {point:?}");
    assert!(d.extra.contains_key("path"), "the saved edge is still what is sent");
}

pub(crate) fn mesh_conversion_harness() -> crate::scenario::Harness {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let body = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.session = solidcraft_engine_app::session_new(doc);
    h
}

/// Frames until a conversion OK started beside the window is in and applied. It waits for the
/// worker however long it takes; the deadline only reports a worker that is stuck.
fn until_conversion_applied(h: &mut crate::scenario::Harness) {
    let stuck = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while h.app.applying.is_some() {
        assert!(std::time::Instant::now() < stuck, "the conversion's worker is stuck");
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.frames(1);
}

#[test]
fn mesh_context_menu_opens_tools_on_the_named_mesh() {
    use crate::context_menu::{Target, items, run_item};
    let mut h = mesh_conversion_harness();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Solid"})).unwrap();
    let mesh = Target::Body { name: "Mesh".into() };
    let solid = Target::Body { name: "Solid".into() };
    assert!(!items(&h.app, &solid).iter().any(|i| matches!(i.id.as_str(), "mesh.convert" | "mesh.reduce")));
    for id in ["mesh.convert", "mesh.reduce"] {
        // A menu opened on a browser row uses that row, not an unrelated selection.
        h.app.session.selection = vec![Sel::Body { name: "Solid".into() }];
        let menu = items(&h.app, &mesh);
        let item = menu.iter().find(|i| i.id == id).unwrap();
        assert!(item.enabled);
        run_item(&mut h.app, item, egui::Pos2::ZERO);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, [Sel::Body { name: "Mesh".into() }]);
        crate::dialogs::cancel(&mut h.app);
    }
    h.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    let viewport = items(&h.app, &Target::Viewport);
    for id in ["mesh.convert", "mesh.reduce"] {
        assert!(viewport.iter().any(|i| i.id == id && i.enabled), "{id}");
    }
}

/// #3001: Convert Mesh opens a dialog instead of failing with "select a mesh body". With the
/// mesh selected first it takes it, and OK rebuilds it as faces.
#[test]
fn convert_mesh_asks_for_the_body_and_converts_the_selected_one() {
    let mut h = mesh_conversion_harness();
    h.app.start("mesh.convert");
    h.frames(1);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert!(!status.contains("select a mesh body"), "{status}");
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::MeshConvert { .. })));
    crate::dialogs::cancel(&mut h.app);

    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    h.app.start("mesh.convert");
    h.frames(1);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Body { name: "Mesh".into() }]);
    h.step(&json!({"key":"Enter"})).unwrap();
    until_conversion_applied(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let state = h.app.session.model.state();
    assert!(!state.body("Mesh").unwrap().body.is_mesh(), "rebuilt as faces");
}

/// #2698: Section Stack opens a dialog that takes the selected mesh body and a plane, and OK
/// sketches a section on each plane (the 10 x 20 x 30 mm box every 10 mm up from XY, from 0 to 30
/// kept just inside its ends: 0.001, 10.001, 20.001 and 29.999) without changing the mesh. With
/// dialog values remembered, the next one keeps the spacing but not the ends, which belonged to
/// that body: it spans its body again.
#[test]
fn section_stack_takes_the_mesh_and_a_plane_and_sketches_each_section() {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let body = solidcraft_engine::kernel::box_solid(Vec3::ZERO, Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.remember_dialog_values = true;
    h.app.session = solidcraft_engine_app::session_new(doc);
    h.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    h.app.start("mesh.section_stack");
    h.frames(1);
    let d = h.app.dialog.as_mut().expect("the Section Stack dialog");
    assert!(matches!(d.kind, Kind::MeshSectionStack { .. }), "{:?}", d.kind);
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Mesh".into() }]);
    // OK with no plane is refused in the dialog, and nothing is made.
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_some(), "no plane yet");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[1].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    if let Kind::MeshSectionStack { spacing, from, to, .. } = &mut d.kind {
        *spacing = "10 mm".into();
        *from = "0 mm".into();
        *to = "30 mm".into();
    }
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let state = h.app.session.model.state();
    let heights: Vec<f64> = h
        .app
        .session
        .doc
        .features
        .iter()
        .filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
        .filter_map(|f| state.sketch(f.id).map(|sk| sk.plane.origin.z))
        .collect();
    assert_eq!(heights.len(), 4, "{heights:?}");
    for (z, want) in heights.iter().zip([0.001, 10.001, 20.001, 29.999]) {
        assert!((z - want).abs() < 1e-9, "{heights:?}");
    }
    assert!(state.body("Mesh").unwrap().body.is_mesh());
    h.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    h.app.start("mesh.section_stack");
    h.frames(1);
    let d = h.app.dialog.as_ref().expect("the Section Stack dialog again");
    let Kind::MeshSectionStack { spacing, from, to, .. } = &d.kind else { panic!("{:?}", d.kind) };
    assert_eq!((spacing.as_str(), from.as_str(), to.as_str()), ("10 mm", "", ""));
}

/// Extruding a stack of an open mesh makes no slab where a section does not close: the status
/// line says how many, and why. The section at the stack's end never has one, and is not reported.
#[test]
fn section_stack_says_how_many_sections_it_could_not_extrude() {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let body = solidcraft_engine::kernel::box_solid(solidcraft_kernel::api::Vec3::ZERO, solidcraft_kernel::api::Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    for open in [false, true] {
        // Open: the face at x = 10 is left out, so every section across it is an open outline.
        let triangles: Vec<u32> = mesh
            .triangles
            .iter()
            .filter(|t| !open || !t.iter().all(|i| mesh.positions.get(*i as usize).is_some_and(|p| (p.x - 10.).abs() < 1e-6)))
            .flatten()
            .copied()
            .collect();
        let mut doc = Document::default();
        doc.add_feature(
            FeatureKind::MeshImport {
                file: "box.stl".into(),
                meshes: vec![MeshData {
                    name: "Mesh".into(),
                    positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                    triangles: triangles.into(),
                    color: None,
                    corner_normals: Default::default(),
                    fan_diagonals: Default::default(),
                }],
            },
            Some("Imported mesh"),
        )
        .unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.session = solidcraft_engine_app::session_new(doc);
        h.app.status = None;
        let reply = h.app.run("mesh.section_stack", json!({"body": "Mesh", "plane": "XY", "spacing": "10 mm", "extrude": true})).unwrap();
        let status = h.app.status.clone().map(|(text, _, error)| (text, error));
        if open {
            let said = "Section Stack: sections drawn but not extruded: 3. no closed outline to extrude";
            assert_eq!(status, Some((said.to_string(), false)), "{reply}");
        } else {
            assert_eq!(status, None, "{reply}");
        }
    }
}

/// Direct calls, previews and dialog apply all use the one source-bound naming scheme.
#[test]
fn mesh_conversion_direct_and_dialog_commands_use_source_bound_names() {
    let mut direct = mesh_conversion_harness();
    direct.app.run("mesh.convert", json!({"body":"Mesh"})).unwrap();
    let state = direct.app.session.model.state();
    assert!(solidcraft_engine::doc::naming::face_names(state.body("Mesh").unwrap()).iter().all(|name| name.contains(":mesh:")));
    let saved = direct.app.session.doc.to_json();
    let cold = solidcraft_engine_app::session_new(solidcraft_engine::doc::Document::from_json(&saved).unwrap());
    assert_eq!(
        solidcraft_engine::doc::naming::face_names(cold.model.state().body("Mesh").unwrap()),
        solidcraft_engine::doc::naming::face_names(state.body("Mesh").unwrap())
    );

    let mut dialog = mesh_conversion_harness();
    dialog.app.apply_off_thread = Some(std::time::Duration::ZERO);
    dialog.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    dialog.app.start("mesh.convert");
    dialog.frames(1);
    let commands = crate::dialogs::apply_commands(&dialog.app, dialog.app.dialog.as_ref().unwrap()).unwrap();
    let preview = crate::dialogs::preview_commands(&dialog.app, dialog.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands, preview);
    assert_eq!(commands[0].0, "mesh.convert");
    assert_eq!(commands[0].1, json!({"body":"Mesh","tolerance":"0.05 mm","method":"standard"}));
    dialog.step(&json!({"key":"Enter"})).unwrap();
    until_conversion_applied(&mut dialog);
    assert!(dialog.app.dialog.is_none());
    let state = dialog.app.session.model.state();
    assert!(solidcraft_engine::doc::naming::face_names(state.body("Mesh").unwrap()).iter().all(|name| name.contains(":mesh:")));
}

/// Repeated OK on an unsupported open mesh keeps the dialog and the imported design.
#[test]
fn failed_convert_mesh_submissions_keep_the_dialog_and_original_mesh() {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "open-tetrahedron.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: vec![0., 0., 0., 8., 0., 0., 0., 8., 0., 0., 0., 8.].into(),
                triangles: vec![0, 2, 1, 0, 1, 3, 0, 3, 2].into(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported open mesh"),
    )
    .unwrap();
    doc.features.last_mut().unwrap().body_names = vec!["Mesh".into()];
    let mut h = crate::scenario::Harness::new();
    h.app.session = solidcraft_engine_app::session_new(doc);
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.app.session.selection = vec![Sel::Body { name: "Mesh".into() }];
    let before = h.app.session.doc.to_json();
    h.app.start("mesh.convert");
    h.frames(1);
    for _ in 0..3 {
        let (finish, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(h.app.applying.is_some(), "each retry computes beside the window");
        assert_eq!(h.app.session.doc.to_json(), before, "the pending conversion leaves the imported design alone");
        finish.send(()).unwrap();
        until_conversion_applied(&mut h);
        let dialog = h.app.dialog.as_ref().expect("failed conversion stays open");
        assert!(dialog.error.as_ref().is_some_and(|e| e.contains("mesh conversion")), "{:?}", dialog.error);
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.session.model.state().body("Mesh").unwrap().body.is_mesh());
    }
    crate::dialogs::cancel(&mut h.app);
    h.frames(1);
    assert!(h.app.dialog.is_none());
}

/// #3745: hovering a large body never waits for its pick index. A long modelled thread's mesh
/// has a quarter of a million triangles and its index took a third of a second to make, on the
/// first hover, in the frame. Now the index is made on a worker and the first hovers scan the
/// mesh. Checked without timing: the worker is held at a gate, so the index is certainly still
/// being made during the hover, and the hover must still find the face under the pointer. Were
/// the hover to build the index itself it would not be pending, and a hover that waited on the
/// worker would never return while the gate is closed.
#[test]
fn hovering_a_large_body_does_not_wait_for_its_pick_index() {
    // A closed ball of 300 000 triangles, inserted as a mesh body.
    let (rings, segments) = (500usize, 300usize);
    let at = |i: usize, j: usize| {
        let (theta, phi) = (std::f64::consts::PI * i as f64 / rings as f64, std::f64::consts::TAU * j as f64 / segments as f64);
        [20.0 * theta.det_sin() * phi.det_cos(), 20.0 * theta.det_sin() * phi.det_sin(), 20.0 * theta.det_cos()]
    };
    let mut stl = vec![0u8; 80];
    let mut tris: Vec<[[f64; 3]; 3]> = Vec::new();
    for i in 0..rings {
        for j in 0..segments {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            if i > 0 {
                tris.push([a, b, d]);
            }
            if i + 1 < rings {
                tris.push([b, c, d]);
            }
        }
    }
    stl.extend((tris.len() as u32).to_le_bytes());
    for t in &tris {
        stl.extend([0u8; 12]);
        for p in t {
            for c in p {
                stl.extend((*c as f32).to_le_bytes());
            }
        }
        stl.extend([0u8; 2]);
    }
    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("ball.stl");
    std::fs::write(&path, stl).unwrap();
    h.app.run("file.insert_mesh", json!({"path": path.to_string_lossy()})).unwrap();
    let mesh = h.app.session.world_state().unwrap().bodies[0].mesh();
    assert!(mesh.triangles.len() > 250_000, "{}", mesh.triangles.len());
    let gate = h.app.viewport.pick_index.gate();
    gate.set_closed(true);
    h.app.fit_view();
    h.frames(3);
    let at = h.at(&json!({"world": [0.0, -20.0, 0.0]})).unwrap();
    h.step(&json!({"move": at})).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(crate::viewport::Hit::Face { .. })), "{:?}", h.app.viewport.hover);
    assert_eq!(h.app.viewport.pick_index.pending(), 1, "the hover should have left the index to the worker");
    // Let the worker finish so it does not outlive the test holding the mesh.
    gate.set_closed(false);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while h.app.viewport.pick_index.pending() > 0 && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(h.app.viewport.pick_index.pending(), 0, "the index should be made once the worker is let go");
}

/// #4452: with Combine open, bodies clicked in the Browser fill its inputs, as clicks on them
/// in the view do: the first is the target, the next the tools. Overlapping bodies are often
/// only told apart in the Browser.
#[test]
fn combine_takes_bodies_clicked_in_the_browser() {
    for layout in ["docked", "floating"] {
        for control in [false, true] {
            combine_takes_bodies_clicked_in_the_browser_in(layout, control);
        }
    }
}

/// `control`: click the rows as the control channel's `ui.click` does (move, press and release
/// in one frame), as an agent or a live screenshot run does.
fn combine_takes_bodies_clicked_in_the_browser_in(layout: &str, control: bool) {
    let mut h = crate::scenario::Harness::new();
    h.step(&json!({"call": "ui.set", "params": {"layout": layout}})).unwrap();
    h.frames(2);
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("solid.box", json!({"corner": [10, 10, 10], "length": 20, "width": 20, "height": 20, "body_name": "Cutter"})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.combine");
    h.frames(2);
    for label in ["Block", "Cutter"] {
        if control {
            let rows = h.call("ui.handles", json!({"prefix": "row:"}))["result"].clone();
            let rows = rows.get("handles").cloned().unwrap_or(rows);
            let row = rows.as_array().unwrap().iter().find(|r| r["name"] == format!("row:{label}")).cloned().unwrap();
            h.call("ui.click", json!({"x": row["x"], "y": row["y"]}));
            h.frames(2);
        } else {
            h.step(&json!({"click": {"browser": label}})).unwrap();
            h.frames(1);
        }
    }
    let d = h.app.dialog.as_ref().expect("Combine stays open");
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Block".into() }], "{layout} control={control} target: {:?}", d.inputs);
    assert_eq!(d.inputs[1].items, vec![Sel::Body { name: "Cutter".into() }], "{layout} control={control} tools: {:?}", d.inputs);
}

/// The model's box (what every `projection` reads for the scene's depth) is kept per world state,
/// so a design with hundreds of sketches no longer samples them all again each frame, and it still
/// follows the model: a sketch added far away grows it.
#[test]
fn model_bounds_are_kept_until_the_model_changes() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Near"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 10}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let near = crate::viewport::model_bounds(&app);
    assert!((near.max.x - 10.0).abs() < 1e-6, "{near:?}");
    assert_eq!(crate::viewport::model_bounds(&app), near, "the same state gives the same box");
    for (cmd, p) in [
        ("sketch.create", json!({"plane": "XY", "name": "Far"})),
        ("sketch.circle.center", json!({"center": [500, 0], "radius": 5})),
        ("sketch.finish", json!({})),
    ] {
        app.run(cmd, p).unwrap();
    }
    let far = crate::viewport::model_bounds(&app);
    assert!((far.max.x - 505.0).abs() < 1e-6, "a new sketch grows the box: {far:?}");
}

/// What the refinement reads of each body whatever the view (its id, whether it may be refined,
/// the ids of every body) is taken once per model, not each time the view rests: the same
/// state gives the same record, and a new body makes a new one with it.
#[test]
fn the_refinements_record_of_the_bodies_is_kept_until_the_model_changes() {
    let mut app = boxed();
    let record = |app: &SolveApp| {
        let st = crate::open_meshing::shown_world(app);
        let bounds = crate::viewport::body_bounds(app, &st);
        (st.clone(), crate::viewport::lod_bodies(app, &st, &bounds))
    };
    let (st, one) = record(&app);
    assert_eq!(one.bodies.len(), 1);
    assert_eq!(one.bodies[0], (crate::display_lod::body_id(&st.bodies[0]).0, true), "a solid may be refined");
    assert!(one.live.contains(&one.bodies[0].0));
    assert!(std::sync::Arc::ptr_eq(&one, &record(&app).1), "the same state gives the same record");
    app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new"})).unwrap();
    let (st, two) = record(&app);
    assert_eq!(two.bodies.len(), 2, "a new body makes a new record");
    for (b, (id, refined)) in st.bodies.iter().zip(&two.bodies) {
        assert_eq!(*id, crate::display_lod::body_id(b).0);
        assert!(*refined && two.live.contains(id));
    }
}

/// #2747: the Revolve window takes a planar body face as its profile, as the engine already
/// does: the box's front face (on Y = 0, from the Z axis to X = 40) turned about Z is a
/// Ø80 × 20 cylinder.
#[test]
fn face_then_revolve_turns_the_face() {
    let mut app = boxed();
    let front = face(&app, Vec3::new(20.0, 0.0, 10.0));
    let mut d = start(&mut app, vec![front], "solid.revolve");
    assert_eq!(d.inputs[0].items.len(), 1, "the face is the profile");
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["face"], json!([20.0, 0.0, 10.0]), "{:?}", cmds[0].1);
    assert_eq!(cmds[0].1["face_body"], "Body1");
    assert!(cmds[0].1.get("sketch").is_none(), "{:?}", cmds[0].1);
    for (cmd, p) in cmds {
        app.run(&cmd, p).unwrap();
    }
    let st = crate::open_meshing::session_world(&app.session);
    let made = st.bodies.iter().find(|b| b.name != "Body1").expect("the revolve makes a new body");
    let v = solidcraft_engine::doc::kernel::measure(&made.body).unwrap().volume;
    let want = std::f64::consts::PI * 40.0 * 40.0 * 20.0;
    assert!((v - want).abs() < want * 1e-3, "{v} vs {want}");
}

/// #4830: the Loft window takes a sketch point as an apex: a 20 × 20 square lofted to a point
/// 30 above its middle is a pyramid of 20² · 30 / 3 = 4000 mm³.
#[test]
fn a_loft_from_a_profile_to_a_sketch_point_is_a_pyramid() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Base"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [-10, -10], "p1": [10, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "sketch.create", "params": {"plane": {"origin": [0, 0, 30], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Tip"}},
        {"command": "sketch.point", "params": {"point": [0, 0], "id": "apex"}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let base = app.session.doc.find_feature("Base").unwrap().id;
    let tip = app.session.doc.find_feature("Tip").unwrap().id;
    let mut d = start(&mut app, vec![], "solid.loft");
    d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }];
    // A finished sketch's point, as a click on it gives.
    d.inputs[0].toggle(vec![Sel::SketchPoint { id: format!("{tip}:apex") }]);
    assert_eq!(d.inputs[0].items.len(), 2, "{:?}", d.inputs[0].items);
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["sections"][1], json!({"sketch": tip, "point": "apex"}), "{:?}", cmds[0].1);
    for (cmd, p) in cmds {
        app.run(&cmd, p).unwrap();
    }
    let st = crate::open_meshing::session_world(&app.session);
    let v = solidcraft_engine::doc::kernel::measure(&st.bodies[0].body).unwrap().volume;
    assert!((v - 4000.0).abs() < 4.0, "{v}");
}

/// #2820: the Pipe window has an Operation row, so a pipe can cut; editing a cutting pipe keeps
/// its operation.
#[test]
fn a_pipe_cuts_from_its_window_and_keeps_the_cut_when_edited() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"corner": [-30, -30, -5], "length": 60, "width": 60, "height": 10}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Path"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 20, "id": "c"}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let mut d = start(&mut app, vec![Sel::SketchCurve { id: "c".into(), sketch: None }], "solid.pipe");
    let Kind::Pipe { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!(*operation, 0, "a pipe makes a new body unless told otherwise");
    *operation = 2;
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["operation"], "cut", "{:?}", cmds[0].1);
    let volume = |app: &SolveApp| {
        let st = crate::open_meshing::session_world(&app.session);
        assert_eq!(st.bodies.len(), 1, "one body: {:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
        solidcraft_engine::doc::kernel::measure(&st.bodies[0].body).unwrap().volume
    };
    let before = volume(&app);
    for (cmd, p) in cmds {
        app.run(&cmd, p).unwrap();
    }
    assert!(volume(&app) < before - 1.0, "the pipe cut a groove into the box");
    let pipe = app.session.doc.features.last().unwrap().id;
    let d = crate::dialogs::for_feature(&app, pipe, None).unwrap();
    assert!(matches!(d.kind, Kind::Pipe { operation: 2, .. }), "{:?}", d.kind);
    let (edit, p) = apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(edit, "timeline.redefine");
    assert_eq!(p["params"]["operation"], "cut", "{p}");
}

/// #18344: the Pipe window has a Type row, so a hollow pipe is a choice and not a word in the
/// Wall field. The wall the window holds is the pipe's wall: a thickness typed in it is never
/// dropped, and a tube without a thickness is refused.
#[test]
fn a_pipe_is_hollow_when_its_window_says_so() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "Path"}},
        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 20, "id": "c"}},
        {"command": "sketch.finish", "params": {}},
    ]));
    let mut d = start(&mut app, vec![Sel::SketchCurve { id: "c".into(), sketch: None }], "solid.pipe");
    assert!(matches!(d.kind, Kind::Pipe { hollow: 0, .. }), "{:?}", d.kind);
    // A solid pipe has no wall.
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1.get("wall").is_none(), "{:?}", cmds[0].1);
    // A hollow one has one.
    let Kind::Pipe { hollow, wall, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *hollow = 1;
    *wall = "2 mm".into();
    let cmds = apply_commands(&app, &d).unwrap();
    assert_eq!(cmds[0].1["wall"], "2 mm", "{:?}", cmds[0].1);
    // A hollow pipe with no wall is refused: it would be a solid rod.
    let Kind::Pipe { wall, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    wall.clear();
    assert!(apply_commands(&app, &d).is_err(), "a hollow pipe without a wall");
    // Solid ignores the inactive thickness and keeps the hollow draft.
    let Kind::Pipe { hollow, wall, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *hollow = 0;
    *wall = "2 mm".into();
    let cmds = apply_commands(&app, &d).unwrap();
    assert!(cmds[0].1.get("wall").is_none());
    assert!(matches!(&d.kind, Kind::Pipe { wall, .. } if wall == "2 mm"));
}

#[test]
fn construction_points_fill_three_point_plane_dialog() {
    let mut h = crate::scenario::Harness::new();
    let points = [[20, 15, 10], [40, 15, 10], [20, 35, 10]];
    let mut ids = Vec::new();
    for (i, point) in points.iter().enumerate() {
        ids.push(
            h.app.run("construct.point.vertex", json!({"point":{"point":point},"name":format!("Point{}", i+1)})).unwrap()["feature"]
                .as_u64()
                .unwrap(),
        );
    }
    h.app.start("construct.plane.three_points");
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let proj = crate::viewport::projection(&h.app, rect);
    for point in points {
        let pos = proj.to_screen(Vec3::new(point[0] as f64, point[1] as f64, point[2] as f64)).unwrap();
        let hits = crate::viewport::pick(&h.app, &proj, pos);
        let mut d = h.app.dialog.take().unwrap();
        let sel = hits.iter().find_map(|hit| d.candidate(&h.app.session, hit)).expect("construction point accepted");
        d.pick(&h.app.session, sel);
        h.app.dialog = Some(d);
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    for (key, id) in ["a", "b", "c"].into_iter().zip(ids) {
        assert_eq!(commands[0].1[key], json!({"construct_point": id.to_string()}), "the pick goes by its id (#28984)");
    }
    for (cmd, params) in commands {
        h.app.run(&cmd, params).unwrap();
    }
    let planes = solidcraft_engine::view::construction_planes(&h.app.session);
    assert_eq!(planes.len(), 1);
    assert!((planes[0].2.origin.z - 10.0).abs() < 1e-9);
    assert!(planes[0].2.normal().dot(Vec3::Z).abs() > 1.0 - 1e-9);
}

/// #6106: with Extrude open, a sketch clicked in the Browser fills Profiles with all of its
/// profiles, so one OK extrudes every area.
#[test]
fn extrude_takes_every_profile_of_a_sketch_clicked_in_the_browser() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 40], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.extrude");
    h.frames(2);
    h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("Extrude stays open");
    let first =
        h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).map(|f| f.id).unwrap();
    assert_eq!(
        d.inputs[0].items,
        vec![Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: first, index: 1 }],
        "both rectangles of the clicked sketch, not the last sketch's circle"
    );
}

/// #7381: the surface forms of Extrude, Revolve and Sweep take a sketch clicked in the Browser as
/// Extrude does: every profile of it, and only of it.
#[test]
fn surface_forms_take_every_profile_of_a_sketch_clicked_in_the_browser() {
    for command in ["surface.extrude", "surface.revolve", "surface.sweep"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [0, 40], "radius": 5})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.selection.clear();
        h.app.start(command);
        h.frames(2);
        h.step(&json!({"click": {"browser": "Sketch2"}})).unwrap();
        h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
        h.frames(2);
        let first =
            h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).map(|f| f.id).unwrap();
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} stays open"));
        assert_eq!(
            d.inputs[0].items,
            vec![Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: first, index: 1 }],
            "{command}: both rectangles of the sketch clicked last, not the circle clicked before"
        );
    }
}

/// #7381: with Sweep open, a sketch clicked in the Browser becomes its profile, the sketch its
/// path is drawn in does not, and the sweep along that path is the expected rod.
#[test]
fn sweep_takes_a_sketch_clicked_in_the_browser_as_its_profile() {
    let mut h = crate::scenario::Harness::new();
    let profile = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // A path 30 long up the Z axis, in a sketch standing on the X axis, beside a square of its own.
    let path = h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}})).unwrap()["sketch"]
        .as_u64()
        .unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [30, 0]], "ids": ["p"]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [5, 10], "p1": [10, 15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.sweep");
    h.frames(2);
    h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
    h.frames(2);
    let mut d = h.app.dialog.take().expect("Sweep stays open");
    assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch: profile, index: 0 }], "the circle of the clicked sketch");
    d.active = 1;
    d.pick(&h.app.session, Sel::SketchCurve { id: "p".into(), sketch: Some(path) });
    // Back in Profile, the path's sketch is clicked: its square is no profile for this path.
    d.active = 0;
    h.app.dialog = Some(d);
    h.step(&json!({"click": {"browser": "Sketch2"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.take().expect("Sweep stays open");
    assert_eq!(d.inputs[0].items, vec![Sel::Profile { sketch: profile, index: 0 }], "the path's own sketch leaves the profile as it was");
    let (command, params) = apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!(command, "solid.sweep");
    // Run as OK runs it: after a row click the Browser has the keyboard, and Enter there opens
    // the row's sketch.
    h.app.session.execute(&command, &params).unwrap();
    let volume = h.app.session.model.state().bodies.last().unwrap().mesh().measure().volume;
    let rod = std::f64::consts::PI * 2.0 * 2.0 * 30.0;
    assert!((volume - rod).abs() < rod * 0.01, "a rod of radius 2 and length 30: {volume} against {rod}");
}

/// #7381: with Loft open, each sketch clicked in the Browser adds its profile as the next section,
/// a sketch clicked again stays where it is, and the loft is the expected frustum.
#[test]
fn loft_takes_each_sketch_clicked_in_the_browser_as_a_section() {
    for command in ["solid.loft", "surface.loft"] {
        let mut h = crate::scenario::Harness::new();
        let mut sketches = Vec::new();
        for (z, radius) in [(0, 10), (25, 5)] {
            let sk = h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
                .as_u64()
                .unwrap();
            sketches.push(sk);
            h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": radius})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
        }
        h.app.session.selection.clear();
        h.app.start(command);
        h.frames(2);
        for row in ["Sketch1", "Sketch2", "Sketch1"] {
            h.step(&json!({"click": {"browser": row}})).unwrap();
        }
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} stays open"));
        assert_eq!(
            d.inputs[0].items,
            vec![Sel::Profile { sketch: sketches[0], index: 0 }, Sel::Profile { sketch: sketches[1], index: 0 }],
            "{command}: one section per sketch, in click order"
        );
        let (id, params) = apply_commands(&h.app, d).unwrap().remove(0);
        assert_eq!(id, command);
        // Run as OK runs it: after a row click the Browser has the keyboard, and Enter there
        // opens the row's sketch.
        h.app.session.execute(&id, &params).unwrap();
        let state = h.app.session.model.state();
        let measured = state.bodies.last().unwrap().mesh().measure();
        let pi = std::f64::consts::PI;
        if command == "solid.loft" {
            // A frustum 25 high from radius 10 to 5.
            let frustum = pi * 25.0 / 3.0 * (100.0 + 50.0 + 25.0);
            assert!((measured.volume - frustum).abs() < frustum * 0.01, "{command}: {} against {frustum}", measured.volume);
        } else {
            // Its side alone: slant height times the mean circumference.
            let side = pi * (10.0 + 5.0) * (25.0f64 * 25.0 + 5.0 * 5.0).sqrt();
            assert!((measured.area - side).abs() < side * 0.01, "{command}: {} against {side}", measured.area);
        }
    }
}

/// #7381: a sketch partly in a Loft, clicked again after another sketch, keeps one section: the
/// areas it lacks go beside its own, not into a third section after the other sketch.
#[test]
fn loft_puts_the_rest_of_a_sketch_clicked_again_beside_its_section() {
    let mut h = crate::scenario::Harness::new();
    let first = h.app.run("sketch.create", json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.circle.center", json!({"center": [-20, 0], "radius": 5})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [20, 0], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let second = h.app.run("sketch.create", json!({"plane": {"origin": [0, 0, 25], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})).unwrap()["sketch"]
        .as_u64()
        .unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.loft");
    h.frames(2);
    // One circle of the first sketch, as a pick in the view gives it.
    let mut d = h.app.dialog.take().expect("Loft opens");
    d.pick(&h.app.session, Sel::Profile { sketch: first, index: 0 });
    h.app.dialog = Some(d);
    h.step(&json!({"click": {"browser": "Sketch2"}})).unwrap();
    h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().expect("Loft stays open");
    assert_eq!(
        d.inputs[0].items,
        vec![Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: first, index: 1 }, Sel::Profile { sketch: second, index: 0 }],
        "the first sketch's other circle beside its first"
    );
    let (_, params) = apply_commands(&h.app, d).unwrap().remove(0);
    assert_eq!(params["sections"], json!([{"sketch": first, "profiles": [0, 1]}, {"sketch": second, "profiles": [0]}]), "two sections, not three");
}

fn first_input_after_selecting_a_sketch_in_the_browser(command: &str, drawn: &[(&str, serde_json::Value)]) -> (Vec<Sel>, u64) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    for (cmd, params) in drawn {
        h.app.run(cmd, params.clone()).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center": [0, 40], "radius": 5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection.clear();
    h.frames(2);
    h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
    h.frames(2);
    let first =
        h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).map(|f| f.id).unwrap();
    assert_eq!(h.app.session.selection, [Sel::Feature { id: first }], "the Browser click selects Sketch1");
    h.app.start(command);
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command} opens a panel"));
    (d.inputs[0].items.clone(), first)
}

fn two_rectangles() -> [(&'static str, serde_json::Value); 2] {
    [("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})), ("sketch.rectangle.two_point", json!({"p0": [40, 0], "p1": [50, 10]}))]
}

#[test]
fn extrude_takes_every_profile_of_a_sketch_selected_in_the_browser_before_it_starts() {
    let (items, first) = first_input_after_selecting_a_sketch_in_the_browser("solid.extrude", &two_rectangles());
    assert_eq!(items, [Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: first, index: 1 }]);
}

/// #22624
#[test]
fn press_pull_takes_every_profile_of_a_sketch_selected_in_the_browser_before_it_starts() {
    let (items, first) = first_input_after_selecting_a_sketch_in_the_browser("solid.press_pull", &two_rectangles());
    assert_eq!(items, [Sel::Profile { sketch: first, index: 0 }, Sel::Profile { sketch: first, index: 1 }]);
}

/// With Extrude open, Enter after a sketch clicked in the Browser into its Profiles presses OK and
/// extrudes, instead of opening the clicked sketch and dropping the form.
#[test]
fn enter_after_a_sketch_clicked_in_the_browser_into_extrude_presses_ok() {
    let mut h = crate::scenario::Harness::new();
    assert!(h.app.preferences.navigation.browser_arrow_keys, "the Browser takes Enter after a row click by default");
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.selection.clear();
    h.app.start("solid.extrude");
    if let Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *distance = "5".into();
    }
    h.frames(2);
    h.step(&json!({"click": {"browser": "Sketch1"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().expect("Extrude stays open").inputs[0].items.len(), 1, "the sketch's rectangle is the profile");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert!(h.app.dialog.is_none(), "Enter pressed OK: {:?}", h.app.dialog.as_ref().map(|d| &d.kind));
    assert!(h.app.session.active_sketch.is_none(), "the clicked sketch was not opened");
    let bodies = h.app.session.model.state().bodies.len();
    assert_eq!(bodies, 1, "the rectangle was extruded");
}

/// A selected sketch with one profile gives that one; one with no closed profile gives none, not
/// the last sketch's circle.
#[test]
fn a_selected_sketch_with_one_or_no_profile_is_what_press_pull_takes() {
    for command in ["solid.extrude", "solid.press_pull"] {
        let rectangle = [("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}))];
        let (items, first) = first_input_after_selecting_a_sketch_in_the_browser(command, &rectangle);
        assert_eq!(items, [Sel::Profile { sketch: first, index: 0 }], "{command}: one rectangle");
        let open = [("sketch.line", json!({"points": [[0, 0], [20, 0], [20, 10]]}))];
        let (items, _) = first_input_after_selecting_a_sketch_in_the_browser(command, &open);
        assert_eq!(items, Vec::<Sel>::new(), "{command}: an open line");
    }
}

#[test]
fn loft_and_sweep_do_not_take_a_selected_sketch_as_its_profiles() {
    let mut app = app_with(json!([
        {"command":"sketch.create","params":{"plane":"XY"}},
        {"command":"sketch.circle.center","params":{"center":[0,0],"radius":10}},
        {"command":"sketch.circle.center","params":{"center":[0,0],"radius":5}},
        {"command":"sketch.finish","params":{}}
    ]));
    let sketch = app.session.doc.features[0].id;
    for command in ["solid.loft", "solid.sweep"] {
        let d = start(&mut app, vec![Sel::Feature { id: sketch }], command);
        assert_eq!(d.inputs[0].items, Vec::<Sel>::new(), "{command}");
        app.dialog = None;
    }
}

/// #15521: a sketch on a face has the face's edges projected into it; clicked in the Browser with
/// Extrude open, it gives Profiles what was drawn, as `profiles: "all"` takes it, and not the face
/// around the drawing. The picks are the sketch's own profiles that make up the drawn regions,
/// also where a projected edge cuts a drawn region in two.
#[test]
fn extrude_takes_what_was_drawn_on_a_face_sketch_clicked_in_the_browser() {
    let disc = std::f64::consts::PI * 25.0;
    let cases: [(&str, &[(&str, serde_json::Value)], f64); 4] = [
        ("a circle", &[("sketch.circle.center", json!({"center": [30, 20], "diameter": 10}))], disc),
        (
            "a rectangle around a circle",
            &[
                ("sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [50, 30]})),
                ("sketch.circle.center", json!({"center": [30, 20], "diameter": 10})),
            ],
            800.0 - disc,
        ),
        ("a rectangle across the face's edge", &[("sketch.rectangle.two_point", json!({"p0": [40, 10], "p1": [80, 30]}))], 800.0),
        ("nothing", &[], 2400.0),
    ];
    for (drawn, curves, area) in cases {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 20})).unwrap();
        h.app.run("sketch.create", json!({"plane": {"face": [30, 20, 20]}, "name": "Hole", "project_edges": true})).unwrap();
        for (command, params) in curves {
            h.app.run(command, params.clone()).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.selection.clear();
        h.app.start("solid.extrude");
        h.frames(2);
        h.step(&json!({"click": {"browser": "Hole"}})).unwrap();
        h.frames(2);
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == "Hole").map(|f| f.id).unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let profiles = &world.sketch(sketch).unwrap().profiles;
        let items = &h.app.dialog.as_ref().expect("Extrude stays open").inputs[0].items;
        let picked: Vec<f64> = items
            .iter()
            .map(|item| match item {
                Sel::Profile { sketch: id, index } if *id == sketch => profiles[*index].area,
                other => panic!("{drawn}: {other:?} is not a profile of the clicked sketch"),
            })
            .collect();
        assert!((picked.iter().sum::<f64>() - area).abs() < 1e-6, "{drawn}: picked profiles of areas {picked:?}, {area} drawn");
    }
}

/// A selected sketch point and origin axis, either way round, go to Coincident from the toolbar:
/// the point lands on the axis.
#[test]
fn coincident_takes_a_selected_point_and_origin_axis() {
    for reverse in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.point", json!({"point": [10, 7], "id": "q"})).unwrap();
        let (point, axis) = (Sel::SketchPoint { id: "q".into() }, Sel::Axis { name: "X".into(), feature: None });
        h.app.session.selection = if reverse { vec![axis, point] } else { vec![point, axis] };
        h.app.start("sketch.constraint.coincident");
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let y = sk.point(sk.point_index("q").unwrap()).unwrap().y;
        assert!(y.abs() < 1e-6, "reverse {reverse}: point at y {y} ({:?})", h.app.status);
    }
}

/// #15461: a selected line or circle and an origin axis, either way round, go to Collinear and
/// Tangent from the toolbar: the line lands on the axis, the circle touches it.
#[test]
fn curve_constraints_take_a_selected_origin_axis() {
    for reverse in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[5, 8], [25, 11]], "infer": false, "connect": false})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [-20, 9], "radius": 3})).unwrap();
        for (command, curve) in [("sketch.constraint.collinear", "l1"), ("sketch.constraint.tangent", "c1")] {
            let (picked, axis) = (Sel::SketchCurve { id: curve.into(), sketch: None }, Sel::Axis { name: "X".into(), feature: None });
            h.app.session.selection = if reverse { vec![axis, picked] } else { vec![picked, axis] };
            h.app.start(command);
            assert!(h.app.tool.is_none(), "reverse {reverse}: {command} applied from the selection, no tool left waiting ({:?})", h.app.status);
        }
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let y = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap().y;
        assert!(y("l1.start").abs() < 1e-6 && y("l1.end").abs() < 1e-6, "reverse {reverse}: line at y {} / {}", y("l1.start"), y("l1.end"));
        let r = sk.radius(sk.curve_index("c1").unwrap()).unwrap();
        assert!((y("c1.center").abs() - r).abs() < 1e-6, "reverse {reverse}: circle centre at y {} with radius {r}", y("c1.center"));
    }
}

/// #10311: a selected line midpoint and another line, either way round, go to Coincident from the
/// toolbar and from the context menu: the line's middle lands on the other line.
#[test]
fn coincident_takes_a_selected_line_midpoint() {
    use crate::context_menu::{self, Target};
    let middle_y = |h: &crate::scenario::Harness| {
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let line = sk.curve_index("l1").unwrap();
        crate::selection::line_midpoint(sk, line).unwrap().y
    };
    for menu in [false, true] {
        for reverse in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
            h.app.run("sketch.line", json!({"points": [[10, 10], [30, 20]], "infer": false, "connect": false})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, 40], [60, 40]], "infer": false, "connect": false})).unwrap();
            h.app.run("sketch.constraint.fix", json!({"entities": ["l2"]})).unwrap();
            let (middle, line) = (Sel::SketchMidpoint { id: "l1".into() }, Sel::SketchCurve { id: "l2".into(), sketch: None });
            h.app.session.selection = if reverse { vec![line, middle] } else { vec![middle, line] };
            if menu {
                let items = context_menu::items(&h.app, &Target::Viewport);
                let item = items.iter().find(|i| i.label == "Coincident").expect("the menu offers Coincident");
                context_menu::run_item(&mut h.app, item, egui::Pos2::ZERO);
            } else {
                h.app.start("sketch.constraint.coincident");
            }
            assert!((middle_y(&h) - 40.0).abs() < 1e-6, "menu {menu}, reverse {reverse}: middle at y {} ({:?})", middle_y(&h), h.app.status);
        }
    }
}

/// #3683: a multi-pick field lists its picked items on request, and one of them can be removed
/// from the dialog without clearing the others.
#[test]
fn one_picked_edge_is_removed_from_the_dialog_list() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.frames(2);
    let edge = |h: &crate::scenario::Harness, p: Vec3| {
        let st = h.app.session.world_state().unwrap();
        let m = st.body("Body1").unwrap().mesh();
        let i = m.edges.iter().position(|e| e.windows(2).any(|w| p.dist_to_segment(w[0], w[1]) < 1e-9)).expect("an edge there");
        Sel::Edge { body: "Body1".into(), index: i, point: p }
    };
    let picks = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0), Vec3::new(20.0, 30.0, 20.0)].map(|p| edge(&h, p));
    h.app.session.selection = picks.to_vec();
    h.app.start("solid.fillet");
    h.frames(3);
    let items = |h: &crate::scenario::Harness| h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap_or_default();
    assert_eq!(items(&h).len(), 3);
    let label = h.app.dialog.as_ref().unwrap().inputs[0].label;
    assert!(crate::scenario::handle_at(&format!("dialog:list:{label}:1:remove")).is_none(), "the list starts folded");

    h.step(&json!({"click": {"handle": format!("dialog:list_toggle:{label}")}})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at(&format!("dialog:list:{label}:2:remove")).is_some(), "every pick is listed");
    h.step(&json!({"click": {"handle": format!("dialog:list:{label}:1:remove")}})).unwrap();
    h.frames(2);
    let left = items(&h);
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(
        crate::selection::same_item(&left[0], &picks[0]) && crate::selection::same_item(&left[1], &picks[2]),
        "only the second edge went: {left:?}"
    );

    // The clear button still clears them all, and folds the list.
    h.step(&json!({"click": {"handle": format!("dialog:clear:{label}")}})).unwrap();
    h.frames(2);
    assert!(items(&h).is_empty());
    assert_eq!(h.app.dialog.as_ref().unwrap().listed, None);
}

/// #3683: with Tangent Chain on, removing a row the chain brought takes out the pick that
/// brought it and its whole chain, as picking that edge again would; ticking Tangent Chain off
/// and on does not bring it back.
#[test]
fn removing_a_tangent_chain_row_removes_its_seed() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // Round the four upright edges: the top rim is then one tangent loop of lines and arcs.
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 30, 10], [0, 30, 10]], "radius": 5})).unwrap();
    h.frames(2);
    let rim = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 0.0, 20.0)).unwrap();
    let other = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 0.0, 0.0)).unwrap();
    h.app.session.selection = vec![rim.clone(), other.clone()];
    h.app.start("solid.fillet");
    h.frames(3);
    if let Some(Kind::Fillet { chain, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *chain = true;
    }
    h.frames(2);
    let items = |h: &crate::scenario::Harness| h.app.dialog.as_ref().map(|d| d.inputs[0].items.clone()).unwrap_or_default();
    let has = |h: &crate::scenario::Harness, x: &Sel| items(h).iter().any(|y| crate::selection::same_item(x, y));
    assert!(items(&h).len() > 4 && has(&h, &rim) && has(&h, &other), "the rim's chain and the bottom loop's: {:?}", items(&h));
    // A row of the rim's chain that is not the rim edge picked by hand.
    let row = {
        let d = h.app.dialog.as_ref().unwrap();
        let rows = d.listed_items(&h.app.session, 0);
        rows.iter()
            .position(|x| {
                let Sel::Edge { point, .. } = x else { return false };
                (point.z - 20.0).abs() < 1e-6 && !crate::selection::same_item(x, &rim)
            })
            .expect("a chain row on the rim")
    };
    let label = open_list(&mut h, 0);
    h.step(&json!({"click": {"handle": format!("dialog:list:{label}:{row}:remove")}})).unwrap();
    h.frames(2);
    let on_rim =
        |h: &crate::scenario::Harness| items(h).iter().filter(|x| matches!(x, Sel::Edge { point, .. } if (point.z - 20.0).abs() < 1e-6)).count();
    assert_eq!(on_rim(&h), 0, "the rim's whole chain went: {:?}", items(&h));
    assert!(has(&h, &other), "the other pick's chain stays");
    for on in [false, true] {
        if let Some(Kind::Fillet { chain, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *chain = on;
        }
        h.frames(2);
        assert_eq!(on_rim(&h), 0, "Tangent Chain {on} does not bring the rim back: {:?}", items(&h));
    }
}

/// Open input `i`'s list of picked items in the open dialog (#3683).
fn open_list(h: &mut crate::scenario::Harness, i: usize) -> &'static str {
    let label = h.app.dialog.as_ref().unwrap().inputs[i].label;
    h.step(&json!({"click": {"handle": format!("dialog:list_toggle:{label}")}})).unwrap();
    h.frames(2);
    label
}

/// Move the pointer to a published handle of the dialog.
fn hover_handle(h: &mut crate::scenario::Harness, handle: &str) {
    let p = crate::scenario::handle_at(handle).unwrap_or_else(|| panic!("no {handle}"));
    h.call("ui.move", json!({"x": p.x, "y": p.y}));
    h.frames(2);
}

/// #3683: hovering a picked item's row, or its remove button, lights that item in the view as
/// hovering it there does (and not as picked); leaving the row puts the view back.
#[test]
fn hovering_a_picked_row_lights_that_item_in_the_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.frames(2);
    let picks = [Vec3::new(20.0, 0.0, 20.0), Vec3::new(40.0, 15.0, 20.0)].map(|p| crate::dialogs::edge_sel(&h.app.session, p).unwrap());
    h.app.session.selection = picks.to_vec();
    h.app.start("solid.fillet");
    h.frames(3);
    let label = open_list(&mut h, 0);
    let lit = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().list_hover.clone();
    for handle in [format!("dialog:list:{label}:1"), format!("dialog:list:{label}:1:remove")] {
        let at = crate::scenario::rect_of(&handle).map(|r| r.left_center() + egui::vec2(8.0, 0.0));
        let p = at.or_else(|| crate::scenario::handle_at(&handle)).unwrap();
        h.call("ui.move", json!({"x": p.x, "y": p.y}));
        h.frames(2);
        let Sel::Edge { body, index, point } = &picks[1] else { panic!("{:?}", picks[1]) };
        assert_eq!(lit(&h), Some((0, picks[1].clone())), "{handle}");
        assert_eq!(
            h.app.viewport.hover,
            Some(crate::viewport::Hit::Edge { body: body.clone(), index: *index, mid: *point, point: *point }),
            "{handle}"
        );
        // Lit as a hover: the picked shading gives way to the hover colour on that edge, which a
        // hover in the view leaves as picked.
        let lines = |h: &crate::scenario::Harness| crate::viewport::build_highlight(&h.app).merged().lines;
        let hl = lines(&h);
        h.app.dialog.as_mut().unwrap().list_hover = None;
        let picked = lines(&h);
        h.app.dialog.as_mut().unwrap().list_hover = Some((0, picks[1].clone()));
        assert_ne!(hl, picked, "{handle}: the row's edge is drawn as hovered");
    }
    // Off the rows: nothing in the dialog's list is lit any more.
    let chip = crate::scenario::handle_at(&format!("dialog:clear:{label}")).unwrap();
    h.call("ui.move", json!({"x": chip.x - 60.0, "y": chip.y}));
    h.frames(2);
    assert_eq!(lit(&h), None);
    assert_eq!(h.app.viewport.hover, None);
}

/// Hovering a picked edge keeps it lit - in the pick's own colour, one step thicker and its halo
/// wider - instead of drawing nothing, which left the pointer resting invisibly on the pick.
#[test]
fn hovering_a_picked_edge_keeps_it_lit_in_the_pick_colours() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.frames(2);
    let pick = crate::dialogs::edge_sel(&h.app.session, Vec3::new(20.0, 0.0, 20.0)).unwrap();
    let Sel::Edge { body, index, point } = &pick else { panic!("an edge, not {pick:?}") };
    h.app.session.selection = vec![pick.clone()];
    h.frames(2);
    // Every line the highlight draws, as its palette colour and its width in eighths of a pixel
    // (a lifted line's width slot holds that; a plain line's holds `f32` bits and is not set).
    let mut drawn = |hover: Option<crate::viewport::Hit>| -> Vec<([u8; 4], Option<u32>)> {
        h.app.viewport.hover = hover;
        let scene = crate::viewport::build_highlight(&h.app).merged();
        let palette = scene.palette.entries().to_vec();
        scene
            .lines
            .chunks(crate::gpu::LINE_SIZE)
            .filter(|c| c.len() == crate::gpu::LINE_SIZE)
            .map(|c| {
                let idx = u32::from_le_bytes(c[24..28].try_into().unwrap());
                let word = u32::from_le_bytes(c[28..32].try_into().unwrap());
                let width = (word & 0x8000_0000 != 0).then_some((word >> 24) & 0x7F);
                (palette.get(idx as usize).copied().unwrap_or([0; 4]), width)
            })
            .collect()
    };
    let t = solidcraft_theme::Tokens::get();
    let (core, rim) = (crate::viewport::c4(t.sel_edge), crate::viewport::c4(t.sel_edge_rim));
    let hover = crate::viewport::Hit::Edge { body: body.clone(), index: *index, mid: *point, point: *point };
    let (picked, hovered) = (drawn(None), drawn(Some(hover)));
    assert!(hovered.len() > picked.len(), "hovering the picked edge lights it again");
    // The redraw stays in the pick's own colours, one step wider: core 4 px and halo 7 px,
    // above the picked pass's 3 px and 6 px.
    assert!(hovered.contains(&(core, Some(32))) && hovered.contains(&(rim, Some(56))), "the picked edge is redrawn thicker");
    assert!(!picked.contains(&(core, Some(32))) && !picked.contains(&(rim, Some(56))), "the picked pass alone draws the narrower widths");
    for (colour, _) in &hovered {
        assert!(colour != &crate::viewport::c4(t.hover_edge) && colour != &crate::viewport::c4(t.hover_edge_halo), "no hover colour is swapped in");
    }
}

/// Hovering a picked face redraws its boundary edges in hover colors,
/// instead of drawing nothing, so the pointer resting on a picked face is clearly visible.
#[test]
fn hovering_a_picked_face_draws_hover_edges_and_preserves_selection_fill() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.frames(2);
    let pick = crate::dialogs::face_sel(&h.app.session, Vec3::new(20.0, 15.0, 20.0)).unwrap();
    let Sel::Face { body, index, point } = &pick else { panic!("a face, not {pick:?}") };
    h.app.session.selection = vec![pick.clone()];
    h.frames(2);

    let t = solidcraft_theme::Tokens::get();
    let sel_blue = crate::viewport::c4(t.sel_face);
    let hover_edge = crate::viewport::c4(t.hover_edge);

    let mut drawn = |hover: Option<crate::viewport::Hit>| -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
        h.app.viewport.hover = hover;
        let scene = crate::viewport::build_highlight(&h.app).merged();
        let palette = scene.palette.entries().to_vec();
        let lines: Vec<[u8; 4]> = scene
            .lines
            .chunks(crate::gpu::LINE_SIZE)
            .filter(|c| c.len() == crate::gpu::LINE_SIZE)
            .map(|c| {
                let idx = u32::from_le_bytes(c[24..28].try_into().unwrap());
                palette.get(idx as usize).copied().unwrap_or([0; 4])
            })
            .collect();
        let tris: Vec<[u8; 4]> = scene
            .tris
            .chunks(crate::gpu::TRI_SIZE)
            .filter(|c| c.len() == crate::gpu::TRI_SIZE)
            .map(|c| {
                let idx = u32::from_le_bytes(c[24..28].try_into().unwrap());
                palette.get(idx as usize).copied().unwrap_or([0; 4])
            })
            .collect();
        (lines, tris)
    };

    let hover = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: *point };
    let (picked_lines, picked_tris) = drawn(None);
    let (hovered_lines, hovered_tris) = drawn(Some(hover));

    assert!(hovered_lines.len() > picked_lines.len(), "hovering the picked face lights its perimeter edges");
    assert!(hovered_lines.contains(&hover_edge), "perimeter edges are drawn with hover_edge");
    assert_eq!(hovered_tris.len(), picked_tris.len(), "face fill triangles are not duplicated");
    assert!(hovered_tris.contains(&sel_blue), "face retains its selection blue fill");
}

/// #3683: a body or feature row lights what the Browser and timeline rows light: the body, or
/// the feature's geometry; leaving it puts the view back. A tool a Combine's live preview stands
/// in for (a join's) is lit by its outline, not its faces.
#[test]
fn hovering_a_body_or_feature_row_lights_it_as_the_browser_does() {
    let lit = |h: &crate::scenario::Harness| {
        let m = crate::viewport::build_highlight(&h.app).merged();
        (m.tris, m.lines, m.overlay, m.hidden)
    };
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("Block", 0), ("Cutter", 10), ("Other", 20)] {
        h.app.run("solid.box", json!({"corner": [x, x, x], "length": 20, "width": 20, "height": 20, "body_name": name})).unwrap();
    }
    h.app.session.selection.clear();
    h.app.start("solid.combine");
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
    d.inputs[1].items = vec![Sel::Body { name: "Cutter".into() }, Sel::Body { name: "Other".into() }];
    h.frames(2);
    // The baseline is taken once the preview has come back from its worker: until then the picked
    // bodies are lit as picked, and after it they are stood in for (#17989).
    wait_feature_preview(&mut h);
    let label = open_list(&mut h, 1);
    let unlit = lit(&h);
    hover_handle(&mut h, &format!("dialog:list:{label}:1:remove"));
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, Some((1, Sel::Body { name: "Other".into() })));
    assert_ne!(lit(&h), unlit, "the body lights up");
    hover_handle(&mut h, &format!("dialog:clear:{label}"));
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, None);
    assert_eq!(lit(&h), unlit);

    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("solid.hole", json!({"position": [10, 10, 10], "diameter": 5})).unwrap();
    h.app.run("solid.hole", json!({"position": [30, 10, 10], "diameter": 5})).unwrap();
    let holes: Vec<u64> = h.app.session.doc.features.iter().rev().take(2).map(|f| f.id).collect();
    h.app.session.selection = holes.iter().rev().map(|&id| Sel::Feature { id }).collect();
    h.app.start("solid.pattern.rectangular");
    h.frames(3);
    let label = open_list(&mut h, 0);
    let unlit = lit(&h);
    hover_handle(&mut h, &format!("dialog:list:{label}:1:remove"));
    assert_eq!(h.app.dialog.as_ref().unwrap().list_hover, Some((0, Sel::Feature { id: holes[0] })), "the second hole");
    assert_ne!(lit(&h), unlit, "the hole's faces light up");
}

/// #35555: a row of Move/Copy's Selection list lights its body in the view, as Combine's rows do,
/// though the move's preview stands in for the body.
#[test]
fn hovering_a_move_selection_row_lights_its_body() {
    let lit = |h: &crate::scenario::Harness| {
        let m = crate::viewport::build_highlight(&h.app).merged();
        (m.tris, m.lines, m.overlay, m.hidden)
    };
    let mut h = crate::scenario::Harness::new();
    for (name, x) in [("Block", 0), ("Other", 40)] {
        h.app.run("solid.box", json!({"corner": [x, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": name})).unwrap();
    }
    h.app.session.selection = vec![Sel::Body { name: "Block".into() }, Sel::Body { name: "Other".into() }];
    h.app.start("solid.move");
    h.frames(3);
    h.app.dialog.as_mut().unwrap().list_hover = None;
    let label = open_list(&mut h, 0);
    wait_feature_preview(&mut h);
    let unlit = lit(&h);
    hover_handle(&mut h, &format!("dialog:list:{label}:1:remove"));
    assert!(matches!(h.app.dialog.as_ref().unwrap().list_hover, Some((0, Sel::Body { .. }))));
    let hovered = lit(&h);
    assert_ne!(hovered, unlit, "the body's edges light up");
    assert_eq!(hovered.3, unlit.3, "as a whole body does: the edges behind it stay unseen");
}

/// #3683: removing a row of any multi-pick field changes what the dialog makes, and its
/// preview, exactly as taking that item out of the field does: Combine's tool bodies, a Loft's
/// rails, Sweep's path, Blend Surface's To edges, a rigid group's components and a pattern's
/// features.
#[test]
fn removing_a_row_updates_the_preview_of_every_multi_pick_field() {
    #[allow(clippy::type_complexity)]
    let cases: Vec<(&str, Box<dyn Fn(&mut crate::scenario::Harness)>, usize)> = vec![
        (
            "solid.combine",
            Box::new(|h| {
                for (name, x) in [("Block", 0), ("Cutter", 10), ("Other", 20)] {
                    h.app.run("solid.box", json!({"corner": [x, x, x], "length": 20, "width": 20, "height": 20, "body_name": name})).unwrap();
                }
                h.app.session.selection.clear();
                h.app.start("solid.combine");
                let d = h.app.dialog.as_mut().unwrap();
                d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
                d.inputs[1].items = vec![Sel::Body { name: "Cutter".into() }, Sel::Body { name: "Other".into() }];
            }),
            1,
        ),
        (
            "solid.loft",
            Box::new(|h| {
                for (name, z) in [("Base", 0), ("Top", 40)] {
                    h.app
                        .run("sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}))
                        .unwrap();
                    h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap();
                    h.app.run("sketch.finish", json!({})).unwrap();
                }
                h.app.run("sketch.create", json!({"plane": "XZ", "name": "R"})).unwrap();
                h.app.run("sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [15, -20], "id": "out"})).unwrap();
                h.app.run("sketch.arc.three_point", json!({"start": [-10, 0], "end": [-10, -40], "through": [-15, -20], "id": "back"})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                let id = |h: &crate::scenario::Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
                let (base, top, rails) = (id(h, "Base"), id(h, "Top"), id(h, "R"));
                h.app.start("solid.loft");
                let d = h.app.dialog.as_mut().unwrap();
                d.inputs[0].items = vec![Sel::Profile { sketch: base, index: 0 }, Sel::Profile { sketch: top, index: 0 }];
                d.inputs[1].items = ["out", "back"].map(|c| Sel::SketchCurve { id: c.into(), sketch: Some(rails) }).to_vec();
            }),
            1,
        ),
        (
            "solid.sweep",
            Box::new(|h| {
                h.app.run("sketch.create", json!({"plane": "XY", "name": "P"})).unwrap();
                h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 2})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                h.app.run("sketch.create", json!({"plane": "XZ", "name": "Path"})).unwrap();
                h.app.run("sketch.line", json!({"points": [[0, 0], [0, -20], [10, -30]], "ids": ["up", "over"]})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                let id = |h: &crate::scenario::Harness, n: &str| h.app.session.doc.find_feature(n).unwrap().id;
                let (profile, path) = (id(h, "P"), id(h, "Path"));
                h.app.session.selection.clear();
                h.app.start("solid.sweep");
                let d = h.app.dialog.as_mut().unwrap();
                d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
                d.inputs[1].items = ["up", "over"].map(|c| Sel::SketchCurve { id: c.into(), sketch: Some(path) }).to_vec();
            }),
            1,
        ),
        (
            "surface.blend",
            Box::new(|h| {
                h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "A"})).unwrap();
                h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 20, 5], "body_name": "B"})).unwrap();
                let e = |h: &crate::scenario::Harness, p: Vec3| crate::dialogs::edge_sel(&h.app.session, p).unwrap();
                let (from, to, to2) = (e(h, Vec3::new(20.0, 10.0, 10.0)), e(h, Vec3::new(20.0, 20.0, 15.0)), e(h, Vec3::new(20.0, 20.0, 5.0)));
                h.app.session.selection.clear();
                h.app.start("surface.blend");
                let d = h.app.dialog.as_mut().unwrap();
                d.inputs[0].items = vec![from];
                d.inputs[1].items = vec![to, to2];
            }),
            1,
        ),
        (
            "joint.rigid_group",
            Box::new(|h| {
                let s = &mut h.app.session;
                crate::test_support::grounded_boxes(&[("A", 0), ("B", 30), ("C", 60)], |id, p| s.execute(id, &p).unwrap());
                h.app.session.selection = ["Body1", "Body2", "Body3"].map(|name| Sel::Body { name: name.into() }).to_vec();
                h.app.start("joint.rigid_group");
            }),
            0,
        ),
        (
            "solid.pattern.rectangular",
            Box::new(|h| {
                h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
                h.app.run("solid.hole", json!({"position": [10, 10, 10], "diameter": 5})).unwrap();
                h.app.run("solid.hole", json!({"position": [30, 10, 10], "diameter": 5})).unwrap();
                h.app.session.selection = h.app.session.doc.features.iter().rev().take(2).map(|f| Sel::Feature { id: f.id }).collect();
                h.app.start("solid.pattern.rectangular");
                h.app.dialog.as_mut().unwrap().inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
            }),
            0,
        ),
    ];
    for (command, setup, input) in cases {
        let mut h = crate::scenario::Harness::new();
        setup(&mut h);
        h.frames(3);
        let d = h.app.dialog.clone().unwrap_or_else(|| panic!("{command}: no dialog"));
        let before = crate::dialogs::preview_commands(&h.app, &d);
        assert!(before.as_ref().is_ok_and(|c| !c.is_empty()), "{command}: {before:?} {:?}", d.inputs);
        let mut want = d.clone();
        let gone = want.inputs[input].items.remove(0);
        let want = crate::dialogs::preview_commands(&h.app, &want);
        assert_ne!(before, want, "{command}: the first item counts");

        let label = open_list(&mut h, input);
        h.step(&json!({"click": {"handle": format!("dialog:list:{label}:0:remove")}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(!d.inputs[input].items.iter().any(|x| crate::selection::same_item(x, &gone)), "{command}: {:?}", d.inputs[input].items);
        assert_eq!(crate::dialogs::preview_commands(&h.app, d), want, "{command}");
    }
}

/// #3683: with Tangent Chain on, Shell's list shows every face it opens, as its chip counts
/// them; removing a face the chain brought takes out the pick whose chain holds it.
#[test]
fn shell_lists_the_faces_its_chip_counts() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.fillet", json!({"edges":[[20,0,20]],"radius":4})).unwrap();
    let top = face(&h.app, Vec3::new(20.0, 17.0, 20.0));
    let back = face(&h.app, Vec3::new(20.0, 30.0, 10.0));
    start(&mut h.app, vec![top.clone(), back.clone()], "solid.shell");
    h.frames(3);
    assert!(h.widget("4 selected").is_some(), "the top's chain of three and the back");
    assert!(h.widget("Faces picked: 2. Tangent Chain adds 2.").is_some());
    let label = open_list(&mut h, 0);
    let rows = (0..8).take_while(|i| crate::scenario::handle_at(&format!("dialog:list:{label}:{i}:remove")).is_some()).count();
    assert_eq!(rows, 4, "a row for each face the chip counts");
    let d = h.app.dialog.as_ref().unwrap();
    let listed = d.listed_items(&h.app.session, 0);
    let round = listed.iter().position(|x| !crate::selection::same_item(x, &top) && !crate::selection::same_item(x, &back)).unwrap();
    h.step(&json!({"click": {"handle": format!("dialog:list:{label}:{round}:remove")}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![back]);
    assert!(h.widget("1 selected").is_some());
    assert!(crate::scenario::handle_at("dialog:hint:shell_chain_faces").is_none());
}

/// The list of picked items shows ten rows before it scrolls, in every dialog (it is the one
/// pick list): Fillet's ten edges are all in view, and of twelve the last two are below.
#[test]
fn the_picked_list_shows_ten_rows_before_it_scrolls() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width": 1600, "height": 1400}));
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.frames(2);
    let mids = [
        [20., 0., 0.],
        [20., 30., 0.],
        [20., 0., 20.],
        [20., 30., 20.],
        [0., 15., 0.],
        [40., 15., 0.],
        [0., 15., 20.],
        [40., 15., 20.],
        [0., 0., 10.],
        [40., 0., 10.],
        [0., 30., 10.],
        [40., 30., 10.],
    ];
    let edges: Vec<Sel> = mids.iter().map(|&[x, y, z]| crate::dialogs::edge_sel(&h.app.session, Vec3::new(x, y, z)).unwrap()).collect();
    for n in [10, 12] {
        h.app.dialog = None;
        h.frames(2);
        h.app.session.selection = edges[..n].to_vec();
        h.app.start("solid.fillet");
        h.frames(3);
        let label = open_list(&mut h, 0);
        let view = crate::scenario::rect_of(&format!("dialog:list_view:{label}")).expect("the list's view");
        let shown = (0..n)
            .filter_map(|i| crate::scenario::rect_of(&format!("dialog:list:{label}:{i}")))
            .filter(|r| r.top() >= view.top() - 0.5 && r.bottom() <= view.bottom() + 0.5)
            .count();
        assert_eq!(shown, 10, "{n} picks: rows wholly in view");
    }
}

/// A selected point and circle go to Coincident from the toolbar at once, as before the quick
/// menu (#5501): the point is put on the circle.
#[test]
fn coincident_takes_a_point_with_a_circle() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.point", json!({"point": [30, 0], "id": "q"})).unwrap();
    let c1 = h.app.run("sketch.circle.center", json!({"center": [0, 0], "radius": 10})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.session.selection = vec![Sel::SketchPoint { id: "q".into() }, Sel::SketchCurve { id: c1.clone(), sketch: None }];
    h.app.start("sketch.constraint.coincident");
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let (q, c) = (sk.point_index("q").unwrap(), sk.curve_index(&c1).unwrap());
    assert!(
        sk.constraints.iter().any(|k| matches!(k.kind, solidcraft_engine::sketch::ConstraintKind::PointOnCurve { p, c: on } if p == q && on == c)),
        "the point is put on the circle: {:?} ({:?})",
        sk.constraints,
        h.app.status
    );
    assert!(h.app.tool.is_none(), "no pick tool is left waiting");
}

/// #11663: Fix started with only points selected (no curve to fix them through) gives each of
/// them its own Fix constraint, so a selection of loose points is not silently dropped.
#[test]
fn fix_takes_a_selection_of_only_points() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.point", json!({"point": [10, 10]})).unwrap();
    h.app.run("sketch.point", json!({"point": [30, 20]})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    let ids: Vec<String> = h.app.session.doc.sketch(sid).unwrap().points.iter().skip(1).map(|p| p.id.clone()).collect();
    assert_eq!(ids.len(), 2, "two loose points to select");
    let fixes = |h: &crate::scenario::Harness| h.app.session.doc.sketch(sid).unwrap().constraints.iter().filter(|c| c.kind.name() == "Fix").count();
    let before = fixes(&h);
    h.app.session.selection = ids.iter().map(|id| Sel::SketchPoint { id: id.clone() }).collect();
    h.app.start("sketch.constraint.fix");
    assert_eq!(fixes(&h), before + 2, "each selected point got a Fix constraint ({:?})", h.app.status);
    assert!(h.app.tool.is_none(), "Fix applied at once, no pick tool left running");
}

/// #11663: a curve of another sketch is named by its sketch, and its bare id could be a curve of
/// the active one; Fix leaves such a selection to the pick tool and changes nothing.
#[test]
fn fix_leaves_a_curve_of_another_sketch_to_the_pick_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[0, 0], [20, 2]], "infer": false, "connect": false})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.session.selection = vec![Sel::SketchCurve { id: "l1".into(), sketch: Some(sid + 1000) }];
    h.app.start("sketch.constraint.fix");
    assert!(h.app.tool.is_some(), "the pick tool is left to ask ({:?})", h.app.status);
    let sk = h.app.session.doc.sketch(sid).unwrap();
    assert!(sk.curves.iter().all(|c| !c.fixed), "the active sketch's l1 was not fixed by a bare id");
}

/// #11663: a box drawn over a sketch takes its dimensions and constraint icons along with its
/// lines and points. Fix started with that selection fixes the lines and points; it does not fall
/// back to the pick tool. Hundreds of entities (more than the 200 a constraint pick takes) too.
#[test]
fn fix_takes_a_boxed_selection_with_its_dimensions_and_hundreds_of_entities() {
    for lines in [3, 110] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        for i in 0..lines {
            let y = 5 * i;
            h.app.run("sketch.line", json!({"points": [[0, y], [20, y + 2]], "infer": false, "connect": false})).unwrap();
        }
        h.app.run("sketch.dimension", json!({"entities": ["l1"], "value": "21 mm"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let mut selection: Vec<Sel> = sk.curves.iter().map(|c| Sel::SketchCurve { id: c.id.clone(), sketch: None }).collect();
        selection.extend(sk.points.iter().skip(1).map(|p| Sel::SketchPoint { id: p.id.clone() }));
        selection.extend(sk.constraints.iter().map(|c| Sel::SketchConstraint { id: c.id.clone() }));
        assert!(selection.iter().any(|s| matches!(s, Sel::SketchConstraint { .. })), "the box holds the dimension");
        h.app.session.selection = selection;
        h.app.start("sketch.constraint.fix");
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let loose: Vec<&str> = sk.curves.iter().filter(|c| !c.fixed).map(|c| c.id.as_str()).collect();
        assert!(loose.is_empty(), "{lines} lines: not fixed {loose:?} ({:?})", h.app.status);
        assert!(h.app.tool.is_none(), "{lines} lines: Fix applied at once, no pick tool left running");
        assert!(h.app.session.selection.is_empty(), "{lines} lines: the selection is used up");
    }
}

/// Editing a Split Face made with sketch curves keeps its sketch and `loops`: the dialog has
/// no box for a sketch, so OK must not turn it into a split by the plane shown in its tool box.
#[test]
fn split_face_dialog_keeps_a_sketch_split_and_its_loops() {
    let app = app_with(json!([
        {"command":"solid.box", "params":{"length":40,"width":30,"height":20,"body_name":"B"}},
        {"command":"sketch.create", "params":{"plane":"XY","name":"Loop"}},
        {"command":"sketch.line", "params":{"points":[[10,5],[30,5],[20,25]],"closed":true}},
        {"command":"sketch.finish", "params":{}},
        {"command":"solid.split_face", "params":{"faces":[[20,12,20]],"body":"B","sketch":"Loop","loops":true,"name":"ByLoop"}},
        {"command":"solid.split_face", "params":{"faces":[[2,2,0]],"body":"B","plane":{"origin":[0,15,0],"normal":[0,1,0]},"name":"ByPlane"}}
    ]));
    let commands_for = |name: &str| {
        let feature = app.session.doc.find_feature(name).unwrap().kind.clone();
        let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature, 0, &solidcraft_engine::doc::IDENTITY, &[]).unwrap();
        let Kind::Surface(k) = kind else { panic!("expected a surface dialog") };
        crate::dialogs_surface::commands(&app, &k, &inputs, &extra).unwrap().remove(0)
    };
    let sketch = app.session.doc.find_feature("Loop").unwrap().id;
    let (cmd, p) = commands_for("ByLoop");
    assert_eq!(cmd, "solid.split_face");
    assert_eq!(p["sketch"], json!(sketch));
    assert_eq!(p["loops"], json!(true));
    let (_, p) = commands_for("ByPlane");
    assert!(p.get("sketch").is_none() && p.get("loops").is_none(), "{p}");
}

/// #17555: Split Face takes a sketch as its splitting tool, so a sketch's curves divide a face,
/// the way the command does from the command line.
#[test]
fn split_face_dialog_takes_a_sketch_as_its_splitting_tool() {
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":40,"width":30,"height":20,"body_name":"B"}},
        {"command":"sketch.create", "params":{"plane":"XY","name":"Loop"}},
        {"command":"sketch.line", "params":{"points":[[10,5],[30,5],[20,25]],"closed":true}},
        {"command":"sketch.finish", "params":{}}
    ]));
    let sketch = app.session.doc.find_feature("Loop").unwrap().id;
    let mut d = crate::dialogs::Dialog::for_command(&app, "solid.split_face").unwrap();
    // The splitting tool takes a sketch: a curve of it, picked in the viewport.
    assert!(
        crate::dialogs::fits(d.inputs[1].accept, &Sel::ExternalSketchCurve { sketch, id: "l1".into() }),
        "the splitting tool does not take a sketch"
    );
    // The face to split, and the sketch that divides it.
    let face = crate::dialogs::face_sel(&app.session, Vec3::new(20.0, 12.0, 20.0)).expect("the top face");
    d.pick(&app.session, face);
    d.active = 1;
    d.pick(&app.session, Sel::ExternalSketchCurve { sketch, id: "l1".into() });
    let (command, params) = crate::dialogs::apply_commands(&app, &d).unwrap().remove(0);
    assert_eq!(command, "solid.split_face");
    assert_eq!(params["sketch"], json!(sketch), "{params}");
    // The face is divided: the triangle is cut out of the top of the box.
    app.session.execute(&command, &params).unwrap();
    let measured = app.run("inspect.measure", json!({"bodies": ["B"]})).unwrap();
    assert_eq!(measured["bodies"][0]["kernel"]["faces"], json!(7), "{measured}");
}

#[test]
fn split_face_dialog_splits_multiple_bodies_as_one_undo_step() {
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[0,-5,0],"body_name":"A"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[20,-5,0],"body_name":"B"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[40,20,0],"body_name":"Missed"}}
    ]));
    let faces = |app: &crate::SolveApp, body: &str| app.session.model.state().body(body).unwrap().body.face_count();
    let mut dialog = crate::dialogs::Dialog::for_command(&app, "solid.split_face").unwrap();
    let a = crate::dialogs::face_sel_on(&app.session, Some("A"), Vec3::new(4.0, -1.0, 10.0)).unwrap();
    let b = crate::dialogs::face_sel_on(&app.session, Some("B"), Vec3::new(24.0, 1.0, 10.0)).unwrap();
    let missed = crate::dialogs::face_sel_on(&app.session, Some("Missed"), Vec3::new(44.0, 24.0, 10.0)).unwrap();
    dialog.inputs[0].items = vec![a.clone(), missed];
    dialog.inputs[1].items = vec![Sel::Plane { name: "XZ".into(), feature: None }];
    assert!(crate::dialogs::run_dialog(&mut app, &dialog).is_err());
    assert_eq!(faces(&app, "A"), 6, "a failed second split must not commit the first");

    dialog.inputs[0].items = vec![a, b];
    let commands = crate::dialogs::apply_commands(&app, &dialog).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "solid.split_face");
    assert_eq!(commands[0].1["face_bodies"], json!(["A", "B"]));
    assert_eq!(commands[0].1["faces"], json!([[4.0, -1.0, 10.0], [24.0, 1.0, 10.0]]));
    assert_eq!(commands[0].1["plane"], "XZ");

    app.session.preview(&commands).unwrap();
    assert_eq!(faces(&app, "A"), 6, "preview must not edit the document");
    crate::dialogs::run_dialog(&mut app, &dialog).unwrap();
    assert_eq!(faces(&app, "A"), 7);
    assert_eq!(faces(&app, "B"), 7);
    assert_eq!(app.session.doc.features.len(), 4, "one split feature for both bodies");
    app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(faces(&app, "A"), 6);
    assert_eq!(faces(&app, "B"), 6);
}

#[test]
fn split_face_edit_adds_a_face_from_another_body_to_the_existing_feature() {
    let mut app = app_with(json!([
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[0,-5,0],"body_name":"A"}},
        {"command":"solid.box", "params":{"length":10,"width":10,"height":10,"corner":[20,-5,0],"body_name":"B"}},
        {"command":"solid.split_face", "params":{"faces":[[4,-1,10]],"body":"A","plane":"XZ","name":"Cut"}}
    ]));
    let id = app.session.doc.find_feature("Cut").unwrap().id;
    let marker = app.session.doc.marker;
    let before = app.session.doc.feature_index(id).unwrap();
    let mut dialog = crate::dialogs::for_feature(&app, id, marker).unwrap();
    app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
    dialog.inputs[0].items = [("A", 4.0), ("B", 24.0)]
        .into_iter()
        .map(|(body, x)| crate::dialogs::face_sel_on(&app.session, Some(body), Vec3::new(x, -1.0, 10.0)).unwrap())
        .collect();
    let commands = apply_commands(&app, &dialog).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "timeline.redefine");
    assert_eq!(commands[0].1["params"]["face_bodies"], json!(["A", "B"]));
    app.session.execute("timeline.roll_to", &json!({"position":marker})).unwrap();
    app.session.execute(&commands[0].0, &commands[0].1).unwrap();
    assert_eq!(app.session.doc.find_feature("Cut").unwrap().id, id);
    assert_eq!(app.session.doc.features.len(), 3);
    for body in ["A", "B"] {
        assert_eq!(app.session.model.state().body(body).unwrap().body.face_count(), 7);
    }
}

#[test]
fn split_face_edit_restores_named_targets_and_refuses_a_missing_face() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":10,"width":10,"height":10,"corner":[0,-5,0],"body_name":"A","name":"First"}},
        {"command":"solid.box","params":{"length":10,"width":10,"height":10,"corner":[20,-5,0],"body_name":"B"}},
        {"command":"solid.split_face","params":{"faces":[[4,-1,10],[24,-1,10]],"face_bodies":["A","B"],"plane":"XZ","name":"Cut"}}
    ]));
    let cut = app.session.doc.find_feature("Cut").unwrap().id;
    app.session.execute("timeline.edit", &json!({"feature":"First","set":{"height":"20"}})).unwrap();
    let before = app.session.doc.feature_index(cut).unwrap();
    app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
    let dialog = crate::dialogs::for_feature(&app, cut, Some(before)).unwrap();
    assert_eq!(dialog.inputs[0].items.len(), 2);
    assert!(matches!(&dialog.inputs[0].items[0], Sel::Face { body, point, .. } if body == "A" && (point.z - 20.0).abs() < 1e-6));
    let feature = app.session.doc.feature(cut).unwrap();
    let mut names = feature.face_names.clone();
    names[0] = "missing face".into();
    let (kind, inputs, extra) = crate::dialogs_surface::for_feature(&app, &feature.kind, 0, &solidcraft_engine::doc::IDENTITY, &names).unwrap();
    let Kind::Surface(kind) = kind else { panic!("expected a surface dialog") };
    assert_eq!(inputs[0].items.len(), 1);
    assert!(crate::dialogs_surface::commands(&app, &kind, &inputs, &extra).is_err());
}

/// The dialogs of Trim, Split Face and Extend open with the tool face the feature follows, where a
/// parameter took it, not with the face that lies at the saved point now (#38548).
#[test]
fn surface_tool_dialogs_reopen_on_the_face_that_moved() {
    for (command, params) in [
        ("surface.trim", json!({"body":"Sheet","tool":{"body":"Tool","point":[40,30,20]},"keep":[10,30,2],"name":"Cut"})),
        ("solid.split_face", json!({"body":"Sheet","faces":[[10,30,2]],"tool":{"body":"Tool","point":[40,30,20]},"name":"Cut"})),
        ("surface.extend", json!({"body":"Sheet","edges":[[20,30,2]],"up_to":{"body":"Tool","point":[40,30,20]},"name":"Cut"})),
    ] {
        let long = if command == "surface.extend" { 20 } else { 100 };
        let mut app = app_with(json!([
            {"command":"parameters.add","params":{"name":"X","expression":"40 mm"}},
            {"command":"solid.box","params":{"corner":["X",-5,-10],"length":10,"width":70,"height":40,"operation":"new","body_name":"Tool"}},
            {"command":"sketch.create","params":{"plane":"XY","offset":2,"name":"K"}},
            {"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[long,60]}},
            {"command":"sketch.finish","params":{}},
            {"command":"surface.patch","params":{"sketch":"K","body_name":"Sheet"}},
            {"command":command,"params":params}
        ]));
        app.session.execute("parameters.change", &json!({"name":"X","expression":"30 mm"})).unwrap();
        let cut = app.session.doc.find_feature("Cut").unwrap().id;
        let before = app.session.doc.feature_index(cut).unwrap();
        app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
        let dialog = crate::dialogs::for_feature(&app, cut, Some(before)).unwrap();
        let tools: Vec<f64> = dialog
            .inputs
            .iter()
            .flat_map(|input| &input.items)
            .filter_map(|item| match item {
                Sel::Face { body, point, .. } if body == "Tool" => Some(point.x),
                _ => None,
            })
            .collect();
        assert!(tools.len() == 1 && (tools[0] - 30.0).abs() < 1e-6, "{command}: {tools:?}");
    }
}

/// Edit Feature and OK without a change keeps the flat tool face of a Trim or a Split Face a face,
/// with its name, so the feature goes on following it (#38548). The sheet is 60 wide: cut at x = 40,
/// 30 and 50, its piece from x = 0 is 2400, 1800 and 3000. `W` at 20 mm leaves the tool y -5 to 15,
/// off the point picked at y = 30, and the face is still sent at a point inside its own edges. The
/// tool is also in a part shown 7 mm along x, and a design saved without the name gets one on OK. A
/// face the user picks in the window is a plane, as in a new Trim.
#[test]
fn an_unchanged_ok_keeps_the_flat_tool_face_of_a_trim_or_a_split_face() {
    for (command, params) in [
        ("surface.trim", json!({"body":"Sheet","tool":{"body":"Tool","point":[40,30,20]},"keep":[10,30,2],"name":"Cut"})),
        ("solid.split_face", json!({"body":"Sheet","faces":[[10,30,2]],"tool":{"body":"Tool","point":[40,30,20]},"name":"Cut"})),
    ] {
        for (shift, named) in [(0.0, true), (7.0, true), (0.0, false)] {
            let case = format!("{command}, shifted {shift}, named {named}");
            let at = |x: f64| format!("{} mm", x - shift);
            let mut steps = vec![
                json!({"command":"parameters.add","params":{"name":"X","expression":at(40.0)}}),
                json!({"command":"parameters.add","params":{"name":"W","expression":"70 mm"}}),
            ];
            if shift != 0.0 {
                steps.push(json!({"command":"component.create","params":{"name":"ToolPart","grounded":false}}));
            }
            let tool = json!({"corner":["X",-5,-10],"length":10,"width":"W","height":40,"operation":"new","body_name":"Tool"});
            steps.push(json!({"command":"solid.box","params":tool}));
            if shift != 0.0 {
                steps.push(json!({"command":"component.activate","params":{"component":"root"}}));
                let by = json!({"occurrence":"ToolPart:1","space":"world","translate":[shift,0,0],"capture":true});
                steps.push(json!({"command":"occurrence.move","params":by}));
            }
            steps.extend([
                json!({"command":"sketch.create","params":{"plane":"XY","offset":2,"name":"K"}}),
                json!({"command":"sketch.rectangle.two_point","params":{"p0":[0,0],"p1":[100,60]}}),
                json!({"command":"sketch.finish","params":{}}),
                json!({"command":"surface.patch","params":{"sketch":"K","body_name":"Sheet"}}),
                json!({"command":command,"params":params.clone()}),
            ]);
            let mut app = app_with(serde_json::Value::Array(steps));
            if !named {
                let mut saved: serde_json::Value = serde_json::from_str(&app.session.doc.to_json()).unwrap();
                for feature in saved["features"].as_array_mut().unwrap() {
                    feature.as_object_mut().unwrap().remove("face_names");
                }
                app.session = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&saved.to_string()).unwrap());
            }
            let cut = app.session.doc.find_feature("Cut").unwrap().id;
            let marker = app.session.doc.marker;
            let before = app.session.doc.feature_index(cut).unwrap();
            // Trim leaves the piece from x = 0; Split Face leaves it beside the rest of the 100 mm.
            let cut_at = |app: &mut crate::SolveApp, x: f64| {
                let faces = app.session.execute("model.faces", &json!({"body":"Sheet"})).unwrap();
                let areas: Vec<f64> = faces["faces"].as_array().unwrap().iter().map(|f| f["area"].as_f64().unwrap()).collect();
                let pieces = if command == "surface.trim" { 1 } else { 2 };
                let piece = areas.iter().copied().fold(f64::INFINITY, f64::min);
                assert!(areas.len() == pieces && (piece - 60.0 * x).abs() < 1e-6, "{case}, x = {x}: {areas:?}");
            };
            cut_at(&mut app, 40.0);
            for (narrow, x) in [(false, 40.0), (true, 30.0)] {
                if narrow {
                    app.session.execute("parameters.change", &json!({"name":"W","expression":"20 mm"})).unwrap();
                    app.session.execute("parameters.change", &json!({"name":"X","expression":at(x)})).unwrap();
                }
                app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
                let mut dialog = crate::dialogs::for_feature(&app, cut, marker).unwrap();
                let sent = apply_commands(&app, &dialog).unwrap().remove(0);
                assert_eq!(sent.0, "timeline.redefine", "{case}");
                let made = &sent.1["params"];
                assert!(made.get("plane").is_none() && made.get("_kept_tool").is_none(), "{case}: {made}");
                assert_eq!(made["tool"]["body"], "Tool", "{case}: {made}");
                let y = made["tool"]["point"][1].as_f64().unwrap();
                assert!(!narrow || (y > -5.0 && y < 15.0), "{case}: {made}");
                dialog.inputs[1].items = vec![crate::dialogs::face_sel_on(&app.session, Some("Tool"), Vec3::new(x, 5.0, 10.0)).unwrap()];
                let picked = apply_commands(&app, &dialog).unwrap().remove(0).1["params"].clone();
                assert!(picked.get("tool").is_none() && picked["plane"]["normal"].is_array(), "{case}: {picked}");
                app.session.execute("timeline.roll_to", &json!({"position":marker})).unwrap();
                app.session.execute(&sent.0, &sent.1).unwrap();
                let feature = app.session.doc.feature(cut).unwrap();
                assert!(feature.face_names.last().is_some_and(|name| !name.is_empty()), "{case}: {:?}", feature.face_names);
                cut_at(&mut app, x);
                if !named {
                    break;
                }
            }
            let r = app.session.execute("parameters.change", &json!({"name":"X","expression":at(50.0)})).unwrap();
            assert_eq!(r["errors"], json!([]), "{case}: {r}");
            cut_at(&mut app, 50.0);
        }
    }
}

/// Edit Feature of a Morph opens with the base and target faces it follows, where parameters took them,
/// and OK without a change keeps them and their names (#38548). `Stand` moved from z = 20 to 23, so its
/// bottom lies where its top, now at 26, was picked; `Under` moved from 10 to 13, its top from 13 to 16.
/// The block, from z = 13, is lifted by 26 - 16 = 10, to 23. A target face that is gone leaves its input
/// empty, so OK asks for it.
#[test]
fn morph_dialog_reopens_on_the_reference_faces_that_moved() {
    let reference = |z: &str, name: &str| json!({"corner":[0,0,z],"length":10,"width":10,"height":3,"operation":"new","body_name":name});
    let picks = json!({"body":"Block","base":"Under","base_face":[5,5,13],"control":"Stand","control_face":[5,5,23],"name":"Lift"});
    let mut app = app_with(json!([
        {"command":"parameters.add","params":{"name":"Low","expression":"10 mm"}},
        {"command":"parameters.add","params":{"name":"High","expression":"20 mm"}},
        {"command":"solid.box","params":reference("Low", "Under")},
        {"command":"solid.box","params":reference("High", "Stand")},
        {"command":"solid.box","params":{"corner":[2,2,13],"length":6,"width":6,"height":2,"operation":"new","body_name":"Block"}},
        {"command":"surface.morph","params":picks}
    ]));
    for (name, at) in [("High", "23 mm"), ("Low", "13 mm")] {
        app.session.execute("parameters.change", &json!({"name":name,"expression":at})).unwrap();
    }
    let lift = app.session.doc.find_feature("Lift").unwrap().id;
    let names = app.session.doc.feature(lift).unwrap().face_names.clone();
    let marker = app.session.doc.marker;
    let before = app.session.doc.feature_index(lift).unwrap();
    app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
    let dialog = crate::dialogs::for_feature(&app, lift, marker).unwrap();
    for (input, body, z) in [(1, "Under", 16.0), (2, "Stand", 26.0)] {
        let items = &dialog.inputs[input].items;
        assert!(matches!(items.as_slice(), [Sel::Face { body: on, point, .. }] if on == body && (point.z - z).abs() < 1e-6), "{body}: {items:?}");
    }
    let sent = apply_commands(&app, &dialog).unwrap().remove(0);
    assert_eq!(sent.0, "timeline.redefine");
    app.session.execute("timeline.roll_to", &json!({"position":marker})).unwrap();
    app.session.execute(&sent.0, &sent.1).unwrap();
    let feature = app.session.doc.feature(lift).unwrap();
    assert!(names.len() == 2 && names.iter().all(|name| !name.is_empty()) && feature.face_names == names, "{names:?}, then {:?}", feature.face_names);
    let shown = app.session.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
    assert!((shown.min.z - 23.0).abs() < 1e-3 && (shown.max.z - 25.0).abs() < 1e-3, "{shown:?}");

    let mut gone = (*app.session.doc).clone();
    for feature in gone.features.iter_mut().filter(|feature| feature.id == lift) {
        if let Some(name) = feature.face_names.last_mut() {
            *name = "no such face".into();
        }
    }
    app.session = solidcraft_engine::Session::new(gone);
    app.session.execute("timeline.roll_to", &json!({"position":before})).unwrap();
    let dialog = crate::dialogs::for_feature(&app, lift, marker).unwrap();
    assert!(dialog.inputs[1].items.len() == 1 && dialog.inputs[2].items.is_empty());
    assert!(apply_commands(&app, &dialog).is_err());
}

/// #16400: Plane Through Three Points takes a point on a mesh body's surface, the exact point of
/// the triangle under the pointer.
#[test]
fn three_point_plane_dialog_takes_points_on_a_mesh_body() {
    let _turn = crate::dialogs_save_mesh::tests::SlicerTurn::take();
    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("box.stl");
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0]})).unwrap();
    h.app.run("file.save_mesh", json!({"path": path})).unwrap();
    h.app.run("file.new", json!({})).unwrap();
    h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
    h.app.fit_view();
    h.app.start("construct.plane.three_points");
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let proj = crate::viewport::projection(&h.app, rect);
    for point in [[20.0, 15.0, 20.0], [10.0, 5.0, 20.0], [30.0, 5.0, 20.0]] {
        let pos = proj.to_screen(Vec3::new(point[0], point[1], point[2])).unwrap();
        let hits = crate::viewport::pick(&h.app, &proj, pos);
        let mut d = h.app.dialog.take().unwrap();
        let sel = hits.iter().find_map(|hit| d.candidate(&h.app.session, hit)).expect("a point on the mesh is accepted");
        d.pick(&h.app.session, sel);
        h.app.dialog = Some(d);
    }
    let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    for key in ["a", "b", "c"] {
        let p = commands[0].1[key]["point"].as_array().unwrap_or_else(|| panic!("{key} is a free point: {:?}", commands[0].1[key]));
        assert!((p[2].as_f64().unwrap() - 20.0).abs() < 1e-6, "{key} lies on the top triangles: {p:?}");
    }
    for (cmd, params) in commands {
        h.app.run(&cmd, params).unwrap();
    }
    assert_eq!(solidcraft_engine::view::construction_planes(&h.app.session).len(), 1);
}

/// A mesh corner on no outline is found by whether it is in view itself, not by the face under the
/// pointer: on a steep sheet the pointer beside it meets the sheet far in front of it, and an inactive
/// part drawn over the mesh lets the pick through. A corner that an active part covers is not taken, also
/// with the pointer on the mesh beside that part.
#[test]
fn a_mesh_corner_in_view_is_snapped_to_whatever_lies_beside_it() {
    let sheet = |h: &mut crate::scenario::Harness, slope: f64| {
        let path = h.dir.join("sheet.stl");
        let at = |x: f64, y: f64| [x, y, slope * x];
        let (rim, middle) = ([at(0., 0.), at(40., 0.), at(40., 30.), at(0., 30.)], at(20., 15.));
        let mut stl = String::from("solid sheet\n");
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            stl += "facet normal 0 0 1\nouter loop\n";
            for [x, y, z] in [rim[a], rim[b], middle] {
                stl += &format!("vertex {x} {y} {z}\n");
            }
            stl += "endloop\nendfacet\n";
        }
        std::fs::write(&path, stl + "endsolid sheet\n").unwrap();
        h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
        Vec3::from(middle)
    };
    // Where Point at Vertex goes for a click `by` pixels from `corner` towards +X, seen from above.
    let picked = |h: &mut crate::scenario::Harness, corner: Vec3, by: f32| {
        h.app.cam = h.app.cam.looking_from(Vec3::Z);
        h.app.cam.fov = 0.0;
        h.app.fit_view();
        // A small window, so a few pixels are some millimetres.
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(250.0, 200.0));
        let proj = crate::viewport::projection(&h.app, rect);
        h.app.start("construct.point.vertex");
        let d = h.app.dialog.as_ref().unwrap();
        let (at, along) = (proj.to_screen(corner).unwrap(), proj.to_screen(corner + Vec3::X).unwrap());
        let hits = crate::viewport::pick(&h.app, &proj, at + (along - at).normalized() * by);
        hits.iter()
            .find_map(|hit| d.candidate(&h.app.session, hit))
            .and_then(|sel| if let Sel::Vertex { point, .. } = sel { Some(point) } else { None })
    };
    let near = |p: Option<Vec3>, corner: Vec3| p.is_some_and(|p| p.dist(corner) < 1e-6);
    let mut wrong = Vec::new();

    let mut h = crate::scenario::Harness::new();
    let middle = sheet(&mut h, -4.);
    for by in [-6., 6.] {
        let p = picked(&mut h, middle, by);
        if !near(p, middle) {
            wrong.push(format!("steep, {by}: {p:?}"));
        }
    }

    let mut h = crate::scenario::Harness::new();
    let middle = sheet(&mut h, 0.);
    let made = h.app.run("component.create", json!({"name": "Plate", "grounded": false})).unwrap();
    // Over the corner, with its side 0.2 mm past it.
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [10.2, 10, 5]})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let p = picked(&mut h, middle, 5.);
    if near(p, middle) {
        wrong.push("taken under an active part".into());
    }
    h.app.run("occurrence.enable", json!({"paths": [[made["occurrence"]]], "enabled": false})).unwrap();
    for by in [-4., 4.] {
        let p = picked(&mut h, middle, by);
        if !near(p, middle) {
            wrong.push(format!("under an inactive part, {by}: {p:?}"));
        }
    }
    // Cut through the inactive part, with the pointer beside it: its cut hides the corner no more than
    // its faces do.
    h.app.run("inspect.section", json!({"plane": "XY", "at": 6})).unwrap();
    let p = picked(&mut h, middle, 4.);
    if !near(p, middle) {
        wrong.push(format!("under the cut of an inactive part: {p:?}"));
    }

    // A part drawn as its edges alone, among shaded ones, has no face to hide the corner.
    let mut h = crate::scenario::Harness::new();
    let middle = sheet(&mut h, 0.);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [10.2, 10, 5]})).unwrap();
    let plate = h.app.session.model.state().bodies.last().unwrap().name.clone();
    if near(picked(&mut h, middle, 5.), middle) {
        wrong.push("taken under a shaded body".into());
    }
    h.app.ui.use_body_styles = true;
    h.app.session.doc_mut().body_visual_styles.insert(plate, solidcraft_engine::doc::BodyVisualStyle::Wireframe);
    for by in [-4., 4.] {
        let p = picked(&mut h, middle, by);
        if !near(p, middle) {
            wrong.push(format!("under a wireframe body, {by}: {p:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The point inputs of Point At Vertex, Axis Through Two Points and Plane Through Three Points snap
/// to a mesh body's corner within 7 pixels of the pointer: a corner of its outline, with the pointer
/// on the mesh or beside it, and one inside a smooth surface, on no outline. Further away they take
/// the point of the surface under the pointer (#16400).
#[test]
fn construction_point_inputs_snap_to_the_corners_of_a_mesh_body() {
    let mut h = crate::scenario::Harness::new();
    let path = h.dir.join("roof.stl");
    // A 40 x 30 mm sheet of four triangles, its middle raised by 0.01 mm: too flat for an outline there.
    let (rim, middle) = ([[0., 0., 0.], [40., 0., 0.], [40., 30., 0.], [0., 30., 0.]], [20., 15., 0.01]);
    let mut stl = String::from("solid roof\n");
    for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
        stl += "facet normal 0 0 1\nouter loop\n";
        for [x, y, z] in [rim[a], rim[b], middle] {
            stl += &format!("vertex {x} {y} {z}\n");
        }
        stl += "endloop\nendfacet\n";
    }
    std::fs::write(&path, stl + "endsolid roof\n").unwrap();
    h.app.run("file.insert_mesh", json!({"path": path})).unwrap();
    h.app.fit_view();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 800.0));
    let proj = crate::viewport::projection(&h.app, rect);
    let screen = |p: [f64; 3]| proj.to_screen(Vec3::from(p)).unwrap();
    let inward = (screen(middle) - screen(rim[1])).normalized();
    for command in ["construct.point.vertex", "construct.axis.two_points", "construct.plane.three_points"] {
        h.app.start(command);
        let picked = |at: egui::Pos2| {
            let d = h.app.dialog.as_ref().unwrap();
            let sel = crate::viewport::pick(&h.app, &proj, at).iter().find_map(|hit| d.candidate(&h.app.session, hit));
            sel.map(|sel| match sel {
                Sel::Vertex { point, .. } => point,
                other => panic!("{command}: {other:?}"),
            })
        };
        let near = |p: [f64; 3], by: egui::Vec2| picked(screen(p) + by).unwrap_or_else(|| panic!("{command}: nothing at {p:?} + {by:?}"));
        for (corner, by) in [(rim[1], inward * 4.), (rim[1], inward * -4.), (middle, egui::vec2(3., 2.))] {
            assert!(near(corner, by).dist(Vec3::from(corner)) < 1e-9, "{command}: {corner:?} + {by:?}");
        }
        let beside = near(rim[1], inward * 20.);
        assert!(beside.dist(Vec3::from(rim[1])) > 0.1, "{command}: 20 pixels off is a point of the surface: {beside}");
    }
}

/// Move Features to Component started from the command search takes the features selected in
/// the Browser or the History into the active component (#18702); with none selected it asks for
/// them instead of failing with the command's "`features` must list 1...1000 features".
#[test]
fn move_features_to_component_takes_the_selected_features() {
    let mut app = app_with(json!([
        {"command":"solid.box","params":{"length":10,"width":10,"height":10}},
        {"command":"solid.cylinder","params":{"radius":2,"height":5,"base":[30,0,0],"operation":"new_body"}},
        {"command":"component.create","params":{"name":"Part"}}
    ]));
    let part = app.session.doc.find_component("Part").unwrap();
    let (boxed, cylinder) = (app.session.doc.features[0].id, app.session.doc.features[1].id);
    let component_of = |app: &crate::SolveApp, id: u64| app.session.doc.feature(id).unwrap().component;

    app.session.selection.clear();
    app.start("component.move_features");
    let (status, error) = app.status.clone().map(|(s, _, e)| (s, e)).unwrap();
    assert!(error && status.contains("Select the features"), "{status}");
    assert!(!status.contains("must list"), "{status}");
    assert_ne!(component_of(&app, boxed), part);

    app.session.selection = vec![Sel::Feature { id: boxed }];
    app.start("component.move_features");
    assert_eq!(component_of(&app, boxed), part, "the selected feature moves");
    assert_ne!(component_of(&app, cylinder), part, "an unselected one stays");
}

/// Multi-body dialogs (`Combine`, `Move`, `Scale`, `Remove`, `BoundingSolid`, `Extrude` Target
/// Bodies) accept mixed `Sel::Body` and `Sel::Feature` picks in the same input, emit the
/// corresponding `*_features` parameters, and restore them intact when reopened for edit.
#[test]
fn feature_body_selection_dialogs_emit_and_restore_mixed_picks() {
    let mut app = app_with(json!([
        {"command": "parameters.add", "params": {"name": "n", "expression": "3", "unit": ""}},
        {"command": "solid.box", "params": {"length": 100, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [5, 5, 10], "operation": "new", "body_name": "Boss"}},
        {"command": "solid.pattern.rectangular", "params": {"bodies": ["Boss"], "dir1": [1, 0, 0], "count1": "n", "spacing1": 20, "name": "BossPat"}}
    ]));
    let pat_id = app.session.doc.find_feature("BossPat").unwrap().id;

    // Combine dialog: target body + mixed body & pattern feature tools.
    app.session.selection.clear();
    app.start("solid.combine");
    {
        let d = app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[1].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[0].items = vec![Sel::Body { name: "Base".into() }];
        d.inputs[1].items = vec![Sel::Body { name: "Boss".into() }, Sel::Feature { id: pat_id }];
    }
    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "solid.combine");
    assert_eq!(cmds[0].1["tools"], json!(["Boss"]));
    assert_eq!(cmds[0].1["tool_features"], json!([pat_id]));
    let reply = app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
    let combine_id = reply["feature"].as_u64().unwrap();
    app.dialog = None;

    // Reopening Combine restores both Sel::Body and Sel::Feature.
    let reopened = crate::dialogs::for_feature(&app, combine_id, None).unwrap();
    assert_eq!(reopened.inputs[1].items, vec![Sel::Body { name: "Boss".into() }, Sel::Feature { id: pat_id }]);

    // Remove dialog accepts Sel::Feature alone (no static bodies needed).
    app.session.selection.clear();
    app.start("solid.remove");
    app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Feature { id: pat_id }];
    let rem_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(rem_cmds[0].0, "solid.remove");
    assert!(rem_cmds[0].1.get("bodies").is_none());
    assert_eq!(rem_cmds[0].1["body_features"], json!([pat_id]));
    app.dialog = None;

    // Scale dialog accepts Sel::Feature alone.
    app.start("solid.scale");
    app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Feature { id: pat_id }];
    let scale_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(scale_cmds[0].0, "solid.scale");
    assert_eq!(scale_cmds[0].1["body_features"], json!([pat_id]));
    app.dialog = None;

    // Move dialog accepts Sel::Feature (including a modifying feature like Combine) and does NOT
    // expand it into static `bodies` when reopened for edit!
    app.start("solid.move");
    {
        let d = app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[0].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[0].items = vec![Sel::Feature { id: combine_id }];
        if let crate::dialogs::Kind::Move { x, .. } = &mut d.kind {
            *x = "5 mm".into();
        }
    }
    let move_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(move_cmds[0].0, "solid.move");
    assert_eq!(move_cmds[0].1["body_features"], json!([combine_id]));
    let move_reply = app.run(&move_cmds[0].0, move_cmds[0].1.clone()).unwrap();
    let move_id = move_reply["feature"].as_u64().unwrap();
    app.dialog = None;

    // Editing Move must keep only Sel::Feature and NOT expand it into static `bodies`!
    let mut edit_move = crate::dialogs::for_feature(&app, move_id, None).unwrap();
    edit_move.editing = Some((move_id, None));
    assert_eq!(edit_move.inputs[0].items, vec![Sel::Feature { id: combine_id }]);
    let edit_move_cmds = apply_commands(&app, &edit_move).unwrap();
    let edit_params = edit_move_cmds[0].1.get("params").unwrap_or(&edit_move_cmds[0].1);
    assert_eq!(edit_params["bodies"], json!([]));
    assert_eq!(edit_params["body_features"], json!([combine_id]));
}

/// Multi-body feature-selection guards and Align feature resolution:
/// - Non-body features (such as Sketch) are skipped by preselection and refused on `Dialog::pick`.
/// - Editing a feature refuses picking itself or a downstream timeline feature.
/// - `dialogs_align::command` resolves picked features into `moved` (enabling `from_frame` and
///   refusing a `To` pick on a body owned by the picked feature), and `dialogs_align::world_motion`
///   returns the eased preview transform for `body_features`-only Align commands.
#[test]
fn feature_body_selection_guards_and_align_feature_picks() {
    let mut app = app_with(json!([
        {"command": "sketch.create", "params": {"plane": "XY", "name": "BaseSketch"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [10, 10]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Mover", "name": "MoverBox"}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "Target", "name": "TargetBox"}},
        {"command": "solid.move", "params": {"body_features": ["MoverBox"], "translate": [0, 5, 0], "name": "EarlyMove"}},
        {"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "body_name": "Later", "name": "LaterBox"}}
    ]));
    let sketch_id = app.session.doc.find_feature("BaseSketch").unwrap().id;
    let mover_id = app.session.doc.find_feature("MoverBox").unwrap().id;
    let move_id = app.session.doc.find_feature("EarlyMove").unwrap().id;
    let later_id = app.session.doc.find_feature("LaterBox").unwrap().id;

    // 1. Preselecting a Sketch feature does not populate Move's body-or-feature input.
    app.session.selection = vec![Sel::Feature { id: sketch_id }];
    app.start("solid.move");
    assert!(app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "Sketch must not preselect into Move");

    // 2. Picking a Sketch feature interactively into Move is refused with a clear message.
    {
        let s = &app.session;
        let d = app.dialog.as_mut().unwrap();
        d.active = 0;
        d.pick(s, Sel::Feature { id: sketch_id });
        assert!(d.inputs[0].items.is_empty(), "Sketch must not be added to Move");
        assert!(d.error.as_deref().is_some_and(|e| e.contains("produces no bodies")), "unexpected error: {:?}", d.error);
    }
    app.dialog = None;

    // 3. Editing EarlyMove refuses picking itself or LaterBox (downstream in the timeline).
    let mut edit_move = crate::dialogs::for_feature(&app, move_id, None).unwrap();
    edit_move.editing = Some((move_id, None));
    edit_move.active = 0;
    edit_move.pick(&app.session, Sel::Feature { id: move_id });
    assert!(edit_move.error.as_deref().is_some_and(|e| e.contains("must come before")), "self-pick error: {:?}", edit_move.error);
    edit_move.error = None;
    edit_move.pick(&app.session, Sel::Feature { id: later_id });
    assert!(edit_move.error.as_deref().is_some_and(|e| e.contains("must come before")), "downstream-pick error: {:?}", edit_move.error);
    assert_eq!(edit_move.inputs[0].items, vec![Sel::Feature { id: mover_id }]);

    // 4. Align with `Sel::Feature { id: mover_id }`:
    //    (a) a To pick on Mover's own face is refused because Mover is owned by MoverBox;
    //    (b) a To pick on Target emits `from_frame` + `body_features` and `world_motion` returns Some.
    app.session.selection.clear();
    app.start("solid.align");
    {
        let d = app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Feature { id: mover_id }];
        d.inputs[1].items = vec![Sel::Face { body: "Mover".into(), index: 0, point: Vec3::new(10.0, 10.0, 5.0) }];
        d.inputs[2].items = vec![Sel::Face { body: "Mover".into(), index: 1, point: Vec3::new(0.0, 10.0, 5.0) }];
        d.extra.insert("to_snap".into(), json!("origin"));
    }
    let self_to_err = crate::dialogs_align::command(&app, app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(self_to_err.contains("body that moves"), "expected self-target refusal, got: {self_to_err}");

    {
        let d = app.dialog.as_mut().unwrap();
        d.extra.remove("to_snap");
        // Align Mover's +X face (x=10, y=5..15, z=0..10 after EarlyMove +5 Y) to Target's -X face (x=40, y=0..10, z=0..10).
        let from_face = crate::dialogs::face_sel(&app.session, Vec3::new(10.0, 10.0, 5.0)).expect("Mover +X face");
        let to_face = crate::dialogs::face_sel(&app.session, Vec3::new(40.0, 5.0, 5.0)).expect("Target -X face");
        d.inputs[1].items = vec![from_face];
        d.inputs[2].items = vec![to_face];
    }
    let cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "solid.align");
    assert!(cmds[0].1.get("bodies").is_none(), "feature-only align omits bodies: {}", cmds[0].1);
    assert_eq!(cmds[0].1["body_features"], json!([mover_id]));
    assert!(cmds[0].1.get("from_frame").is_some(), "resolved feature body must still emit from_frame: {}", cmds[0].1);
    let preview = app.session.preview(&cmds).unwrap();
    assert!(
        crate::dialogs_align::world_motion(&app.session, &preview, &cmds).is_some(),
        "Align preview world_motion must work for body_features-only picks"
    );
}

/// Cell Grid UI wires mixed body and upstream feature target picks (`targets` + `target_features`),
/// `dialogs_targets::sync` preserves feature-only Target Bodies picks across frames, and Coil
/// offers feature picks in Target Bodies.
#[test]
fn feature_body_selection_cell_grid_and_target_bodies_sync() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"}},
        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "operation": "new", "body_name": "Pad", "name": "PadBox"}},
        {"command": "solid.pattern.rectangular", "params": {"bodies": ["Pad"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 15, "name": "PadPat"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "GridSk"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [4, 4], "p1": [36, 36]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let pat_id = app.session.doc.find_feature("PadPat").unwrap().id;
    let sketch_id = app.session.doc.find_feature("GridSk").unwrap().id;

    // 1. Cell Grid accepts mixed Sel::Body + Sel::Feature, emits both, and restores both on Edit.
    app.session.selection.clear();
    app.start("solid.cell_grid");
    {
        let d = app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[1].accept, crate::selection::BODY_OR_FEATURE, "Cell Grid Bodies must accept features");
        d.inputs[0].items = vec![Sel::Profile { sketch: sketch_id, index: 0 }];
        d.inputs[1].items = vec![Sel::Body { name: "Plate".into() }, Sel::Feature { id: pat_id }];
    }
    let cg_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cg_cmds[0].0, "solid.cell_grid");
    assert_eq!(cg_cmds[0].1["targets"], json!(["Plate"]));
    assert_eq!(cg_cmds[0].1["target_features"], json!([pat_id]));
    let cg_reply = app.run(&cg_cmds[0].0, cg_cmds[0].1.clone()).unwrap();
    let cg_id = cg_reply["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_cg = crate::dialogs::for_feature(&app, cg_id, None).unwrap();
    assert_eq!(
        reopened_cg.inputs[1].items,
        vec![Sel::Body { name: "Plate".into() }, Sel::Feature { id: pat_id }],
        "Editing Cell Grid must restore both static targets and target_features"
    );

    // 2. Extrude Cut with a feature-only Target Bodies pick must keep the pick across `targets::sync`
    //    and mark `picked_by_hand` true (never wiping `Sel::Feature` as if Target Bodies were empty).
    app.session.selection.clear();
    app.start("solid.extrude");
    {
        let s = &app.session;
        let d = app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch: sketch_id, index: 0 }];
        if let crate::dialogs::Kind::Extrude { operation, auto_op, .. } = &mut d.kind {
            *operation = crate::op_auto::CUT;
            *auto_op = false;
        }
        crate::dialogs::targets::sync(s, d);
        let t_idx = d.inputs.iter().position(|i| i.label == crate::dialogs::targets::TARGETS).expect("Target Bodies input");
        assert_eq!(d.inputs[t_idx].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[t_idx].items = vec![Sel::Feature { id: pat_id }];
        // Sync multiple times (including after a profile/key change) and confirm the feature stays.
        crate::dialogs::targets::sync(s, d);
        assert_eq!(d.inputs[t_idx].items, vec![Sel::Feature { id: pat_id }]);
        assert!(crate::dialogs::targets::picked_by_hand(&d.inputs, &d.auto_targets));
    }
    let ex_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(ex_cmds[0].0, "solid.extrude");
    assert!(ex_cmds[0].1.get("targets").is_none());
    assert_eq!(ex_cmds[0].1["target_features"], json!([pat_id]));
    app.dialog = None;

    // 3. Coil offers feature picks too; the other primitives are below.
    app.start("solid.coil");
    {
        let s = &app.session;
        let d = app.dialog.as_mut().unwrap();
        if let crate::dialogs::Kind::Primitive { operation, .. } = &mut d.kind {
            *operation = crate::op_auto::CUT;
        }
        crate::dialogs::targets::sync(s, d);
        let t_idx = d.inputs.iter().position(|i| i.label == crate::dialogs::targets::TARGETS).expect("Coil Target Bodies");
        assert_eq!(d.inputs[t_idx].accept, crate::selection::BODY_OR_FEATURE, "Coil accepts target_features");
    }
    app.dialog = None;
}

/// Primitive boolean dialogs (`solid.box`) and `solid.hole` accept mixed `Sel::Body` and
/// `Sel::Feature` picks in Target Bodies, emit `targets` + `target_features`, execute cleanly,
/// and restore mixed picks intact when reopened for edit.
#[test]
fn feature_body_selection_primitives_and_hole_dialogs() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 4, "width": 20, "height": 20, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"}},
        {"command": "solid.pattern.rectangular", "params": {"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10, "name": "PlatePat"}},
        {"command": "solid.box", "params": {"length": 4, "width": 20, "height": 20, "corner": [25, 0, 0], "operation": "new", "body_name": "Extra", "name": "ExtraBox"}}
    ]));
    let pat_id = app.session.doc.find_feature("PlatePat").unwrap().id;

    // 1. Box Cut Target Bodies accepts feature-only and mixed picks, preserves across sync,
    //    executes cleanly, and restores on Edit.
    app.session.selection.clear();
    app.start("solid.box");
    {
        let s = &app.session;
        let d = app.dialog.as_mut().unwrap();
        if let crate::dialogs::Kind::Primitive { operation, fields, .. } = &mut d.kind {
            *operation = crate::op_auto::CUT;
            for (k, v) in fields.iter_mut() {
                match *k {
                    "length" => *v = "35 mm".into(),
                    "width" => *v = "6 mm".into(),
                    "height" => *v = "6 mm".into(),
                    _ => {}
                }
            }
        }
        crate::dialogs::targets::sync(s, d);
        let t_idx = d.inputs.iter().position(|i| i.label == crate::dialogs::targets::TARGETS).expect("Box Target Bodies");
        assert_eq!(d.inputs[t_idx].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[t_idx].items = vec![Sel::Feature { id: pat_id }];
        crate::dialogs::targets::sync(s, d);
        assert_eq!(d.inputs[t_idx].items, vec![Sel::Feature { id: pat_id }], "feature-only pick must survive sync");
        d.inputs[t_idx].items.push(Sel::Body { name: "Extra".into() });
    }
    let box_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(box_cmds[0].0, "solid.box");
    assert_eq!(box_cmds[0].1["targets"], json!(["Extra"]));
    assert_eq!(box_cmds[0].1["target_features"], json!([pat_id]));
    let box_id = app.run(&box_cmds[0].0, box_cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_box = crate::dialogs::for_feature(&app, box_id, None).unwrap();
    let box_targets = reopened_box.inputs.iter().find(|i| i.label == crate::dialogs::targets::TARGETS).expect("Box Target Bodies on edit");
    assert_eq!(box_targets.items, vec![Sel::Body { name: "Extra".into() }, Sel::Feature { id: pat_id }]);

    // 2. Hole Target Bodies accepts mixed Sel::Body + Sel::Feature, emits both, executes, and restores on Edit.
    app.session.selection.clear();
    app.start("solid.hole");
    {
        let s = &app.session;
        let d = app.dialog.as_mut().unwrap();
        let face = crate::dialogs::face_sel(s, Vec3::new(0.0, 10.0, 10.0)).expect("Plate -X face");
        d.inputs[0].items = vec![face];
        let t_idx = d.inputs.iter().position(|i| i.label == crate::dialogs::targets::TARGETS).expect("Hole Target Bodies");
        assert_eq!(d.inputs[t_idx].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[t_idx].items = vec![Sel::Body { name: "Extra".into() }, Sel::Feature { id: pat_id }];
    }
    let hole_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(hole_cmds[0].0, "solid.hole");
    assert_eq!(hole_cmds[0].1["targets"], json!(["Extra"]));
    assert_eq!(hole_cmds[0].1["target_features"], json!([pat_id]));
    let hole_id = app.run(&hole_cmds[0].0, hole_cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_hole = crate::dialogs::for_feature(&app, hole_id, None).unwrap();
    let hole_targets = reopened_hole.inputs.iter().find(|i| i.label == crate::dialogs::targets::TARGETS).expect("Hole Target Bodies on edit");
    assert_eq!(hole_targets.items, vec![Sel::Body { name: "Extra".into() }, Sel::Feature { id: pat_id }]);
}

/// Living Hinge and Split Body dialogs accept `Sel::Feature` picks in their dynamic body inputs,
/// emit `target_features` / `tool_body_features`, and restore them losslessly on Edit Feature.
#[test]
fn feature_body_selection_living_hinge_and_split_dialogs() {
    use crate::dialogs::{Kind, SPLIT_TOOL_BODIES};

    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 30, "width": 30, "height": 3, "corner": [0, 0, 0], "body_name": "Plate", "name": "PlateBox"}},
        {"command": "solid.pattern.rectangular", "params": {"bodies": ["Plate"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 40, "name": "PlatePat"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "HingeSk"}},
        {"command": "sketch.rectangle.two_point", "params": {"p0": [45, 5], "p1": [65, 25]}},
        {"command": "sketch.finish", "params": {}},
        {"command": "solid.box", "params": {"length": 100, "width": 20, "height": 20, "corner": [0, 50, 0], "body_name": "Block"}},
        {"command": "sketch.create", "params": {"plane": "XY", "name": "SheetSk"}},
        {"command": "sketch.line", "params": {"points": [[25, 45], [25, 75]]}},
        {"command": "sketch.finish", "params": {}}
    ]));
    let plate_pat = app.session.doc.find_feature("PlatePat").unwrap().id;
    let hinge_sk = app.session.doc.find_feature("HingeSk").unwrap().id;
    let sheet_sk = app.session.doc.find_feature("SheetSk").unwrap().id;
    let line_id = app.session.model.state().sketch(sheet_sk).unwrap().sketch.curves[0].id.clone();
    app.run("surface.extrude", json!({"sketch": sheet_sk, "curves": [line_id], "distance": 30, "start_offset": -5, "body_name": "Sheet"})).unwrap();
    let sheet_pat = app
        .run("solid.pattern.rectangular", json!({"bodies": ["Sheet"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 25, "name": "SheetPat"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();

    // 1. Living Hinge dialog accepts BODY_OR_FEATURE on Plate, emits target_features, and restores on Edit.
    app.session.selection.clear();
    app.start("solid.living_hinge");
    {
        let d = app.dialog.as_mut().unwrap();
        assert_eq!(d.inputs[1].accept, crate::selection::BODY_OR_FEATURE);
        d.inputs[0].items = vec![Sel::Profile { sketch: hinge_sk, index: 0 }];
        d.inputs[1].items = vec![Sel::Feature { id: plate_pat }];
        if let Kind::LivingHinge(h) = &mut d.kind {
            h.slot_length = "10 mm".into();
            h.bridge = "3 mm".into();
            h.row_spacing = "4 mm".into();
            h.slot_width = "0.5 mm".into();
            h.axis = 1;
            h.axis_set = true;
            h.plate_filled = true;
        }
    }
    let hinge_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(hinge_cmds[0].0, "solid.living_hinge");
    assert!(hinge_cmds[0].1.get("targets").is_none());
    assert_eq!(hinge_cmds[0].1["target_features"], json!([plate_pat]));
    let hinge_id = app.run(&hinge_cmds[0].0, hinge_cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_hinge = crate::dialogs::for_feature(&app, hinge_id, None).unwrap();
    assert_eq!(reopened_hinge.inputs[1].items, vec![Sel::Feature { id: plate_pat }]);

    // 2. Split Body dialog: mixed primary Sheet + feature in SPLIT_TOOL_BODIES emits tool_body_features and restores.
    app.session.selection.clear();
    app.start("solid.split_body");
    {
        let d = app.dialog.as_mut().unwrap();
        assert_ne!(d.inputs[1].accept & crate::selection::FEATURES, 0);
        d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
        d.inputs[1].items = vec![Sel::Body { name: "Sheet".into() }];
        let mut more = crate::selection::SelInput::new(SPLIT_TOOL_BODIES, crate::selection::BODY_OR_FEATURE, true);
        more.items = vec![Sel::Feature { id: sheet_pat }];
        d.inputs.push(more);
    }
    let split_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(split_cmds[0].0, "solid.split_body");
    assert_eq!(split_cmds[0].1["tool_sheet"], json!("body"));
    assert_eq!(split_cmds[0].1["tool_body_features"], json!([sheet_pat]));
    let split_id = app.run(&split_cmds[0].0, split_cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_split = crate::dialogs::for_feature(&app, split_id, None).unwrap();
    let restored_more = reopened_split.inputs.iter().find(|inp| inp.label == SPLIT_TOOL_BODIES).unwrap();
    assert_eq!(restored_more.accept, crate::selection::BODY_OR_FEATURE);
    assert_eq!(restored_more.items, vec![Sel::Feature { id: sheet_pat }]);

    // 3. Split Body dialog: standalone feature in Splitting tool emits feature-only tool_body_features and restores.
    app.run("timeline.delete", json!({"feature": split_id})).unwrap();
    app.start("solid.split_body");
    {
        let d = app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Block".into() }];
        d.inputs[1].items = vec![Sel::Feature { id: sheet_pat }];
    }
    let feat_split_cmds = apply_commands(&app, app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(feat_split_cmds[0].0, "solid.split_body");
    assert!(feat_split_cmds[0].1.get("tool").is_none());
    assert_eq!(feat_split_cmds[0].1["tool_sheet"], json!("body"));
    assert_eq!(feat_split_cmds[0].1["tool_body_features"], json!([sheet_pat]));
    let feat_split_id = app.run(&feat_split_cmds[0].0, feat_split_cmds[0].1.clone()).unwrap()["feature"].as_u64().unwrap();
    app.dialog = None;

    let reopened_feat_split = crate::dialogs::for_feature(&app, feat_split_id, None).unwrap();
    assert_eq!(reopened_feat_split.inputs[1].items, vec![Sel::Feature { id: sheet_pat }]);
}

/// #25827: Vertex Chamfer opens its panel with the selected corners and cuts nothing until OK,
/// by the distance typed there; the finished feature opens in the same panel.
#[test]
fn vertex_chamfer_asks_for_its_distance_before_cutting() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "V"})).unwrap();
    let count = |h: &crate::scenario::Harness| h.app.session.doc.features.len();
    let features = count(&h);
    h.app.session.selection = vec![Sel::Vertex { body: "V".into(), point: Vec3::new(10.0, 10.0, 10.0) }];
    h.app.start("solid.vertex_chamfer");
    h.frames(3);
    assert_eq!(count(&h), features, "nothing is cut yet: {:?}", h.app.status);
    let d = h.app.dialog.as_mut().expect("the panel is open");
    assert_eq!(d.inputs[0].items.len(), 1, "with the selected corner");
    let crate::dialogs::Kind::VertexChamfer { distance, .. } = &mut d.kind else { panic!("not its panel") };
    *distance = "3 mm".into();
    h.frames(2);
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    assert_eq!(count(&h), features + 1, "OK cuts the corner: {:?} {:?}", h.app.status, h.app.dialog.as_ref().map(|d| &d.error));
    let feature = h.app.session.doc.features.last().unwrap();
    let solidcraft_engine::doc::FeatureKind::VertexChamfer { distance, .. } = &feature.kind else { panic!("{:?}", feature.kind) };
    assert_eq!(distance.to_string(), "3 mm");

    // Editing opens the same panel with the corner and the distance.
    let (id, features) = (feature.id, count(&h));
    h.app.edit_feature(id);
    h.settle();
    let d = h.app.dialog.as_ref().expect("the feature's panel");
    let crate::dialogs::Kind::VertexChamfer { distance, distance2, .. } = &d.kind else { panic!("not its panel") };
    assert_eq!((distance.as_str(), distance2.as_str(), d.inputs[0].items.len()), ("3 mm", "", 1));
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    assert_eq!(count(&h), features, "the edit adds no feature: {:?}", h.app.status);
}

/// #25827: a bare number typed in an inch design is inches in all three distances.
/// #28148: a Vertex Chamfer in a component that has moved opens on the corner it cut, where
/// the body is now, and OK keeps that corner. The corner is kept in the body's own frame; sent
/// back as it is kept, it was read as a place in the design and another corner was cut.
#[test]
fn vertex_chamfer_in_a_moved_component_keeps_its_corner_through_an_edit() {
    let mut app = app_with(json!([
        {"command":"component.create","params":{"name":"Part","grounded":false}},
        {"command":"solid.box","params":{"length":40,"width":30,"height":10,"body_name":"Block"}},
        {"command":"occurrence.move","params":{"occurrence":"Part:1","translate":[40,0,0]}},
        {"command":"solid.vertex_chamfer","params":{"vertices":[[80,30,10]],"distance":3,"name":"Corner"}}
    ]));
    let kept = |app: &crate::SolveApp| {
        let feature = app.session.doc.find_feature("Corner").unwrap();
        let solidcraft_engine::doc::FeatureKind::VertexChamfer { vertices, .. } = &feature.kind else { panic!("{:?}", feature.kind) };
        vertices.iter().map(|p| p.0).collect::<Vec<_>>()
    };
    let (before, features) = (kept(&app), app.session.doc.features.len());
    assert!(before[0].dist(Vec3::new(40.0, 30.0, 10.0)) < 1e-9, "kept in the body's frame: {before:?}");
    let id = app.session.doc.find_feature("Corner").unwrap().id;
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    let Some(Sel::Vertex { point, .. }) = d.inputs[0].items.first() else { panic!("{:?}", d.inputs[0].items) };
    assert!(point.dist(Vec3::new(80.0, 30.0, 10.0)) < 1e-9, "shown where the body is: {point:?}");
    for (command, params) in apply_commands(&app, &d).unwrap() {
        app.session.execute(&command, &params).unwrap();
    }
    assert_eq!(app.session.doc.features.len(), features, "the edit adds no feature");
    assert!(kept(&app)[0].dist(before[0]) < 1e-9, "the same corner: {:?}", kept(&app));
}

#[test]
fn vertex_chamfer_distances_are_read_in_the_design_unit() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("solid.box", json!({"length": "1 in", "width": "1 in", "height": "1 in", "body_name": "V"})).unwrap();
    h.app.session.selection = vec![Sel::Vertex { body: "V".into(), point: Vec3::new(25.4, 25.4, 25.4) }];
    h.app.start("solid.vertex_chamfer");
    h.frames(3);
    let d = h.app.dialog.as_mut().expect("the panel is open");
    let crate::dialogs::Kind::VertexChamfer { distance, distance2, distance3 } = &mut d.kind else { panic!("not its panel") };
    (*distance, *distance2, *distance3) = ("0.1".into(), "0.2".into(), "0.3".into());
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    let feature = h.app.session.doc.features.last().unwrap();
    let solidcraft_engine::doc::FeatureKind::VertexChamfer { distance, distance2, distance3, .. } = &feature.kind else {
        panic!("{:?} {:?}", feature.kind, h.app.status)
    };
    let typed = [Some(distance), distance2.as_ref(), distance3.as_ref()].map(|e| e.map(ToString::to_string));
    assert_eq!(typed, ["0.1 in", "0.2 in", "0.3 in"].map(|s| Some(s.to_string())));
}

/// A finished sketch is drawn depth-tested, so a point or curve of one that a body hides is not
/// picked there: the face in front is. Drawn through the bodies (Preferences) or while the sketch
/// is edited (drawn over everything), it is picked as it shows.
#[test]
fn a_sketch_hidden_behind_a_face_is_not_picked_but_the_face_is() {
    use crate::viewport::Hit;

    let mut h = crate::scenario::Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 20, "corner": [-20, -20, 0]})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Under"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [15, 15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Under").unwrap().id;
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.frames(3);
    // The corner lies under the box's top face, which is the face there.
    let at = {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        proj.to_screen(Vec3::new(15.0, 15.0, 0.0)).unwrap()
    };
    let hidden =
        |hits: &[Hit]| hits.iter().any(|hit| matches!(hit, Hit::SketchPoint { sketch: s, .. } | Hit::SketchCurve { sketch: s, .. } if *s == sketch));
    let point = |hits: &[Hit]| hits.iter().any(|hit| matches!(hit, Hit::SketchPoint { sketch: s, .. } if *s == sketch));
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let hits = crate::viewport::pick(&h.app, &proj, at);
    assert!(hits.iter().any(|hit| matches!(hit, Hit::Face { .. })), "the box is under the pointer: {hits:?}");
    assert!(!hidden(&hits), "a sketch point behind the top face must not be picked: {hits:?}");
    assert!(matches!(hits.first(), Some(Hit::Face { .. })), "the face in front is the pick: {hits:?}");
    h.call("ui.move", json!({"x": at.x, "y": at.y}));
    h.frames(2);
    assert!(matches!(h.app.viewport.hover, Some(Hit::Face { .. })), "preselection takes the face: {:?}", h.app.viewport.hover);

    // Drawn through the bodies, the finished sketch is picked where it shows.
    h.app.preferences.reference_geometry_through_bodies = true;
    h.frames(2);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = proj.to_screen(Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let through = crate::viewport::pick(&h.app, &proj, at);
    assert!(point(&through), "drawn through the body, the sketch point is picked: {through:?}");
    h.app.preferences.reference_geometry_through_bodies = false;

    // While the sketch is edited it is drawn over everything, so its own point is picked there.
    h.app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
    h.settle();
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let at = proj.to_screen(Vec3::new(15.0, 15.0, 0.0)).unwrap();
    let editing = crate::viewport::pick(&h.app, &proj, at);
    assert!(point(&editing), "the edited sketch's own point stays pickable: {editing:?}");
}

#[test]
fn fillet_dialog_keeps_face_intent_in_command() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.session.selection = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(5.0, 5.0, 20.0)).unwrap()];
    h.app.start("solid.fillet");
    h.frames(2);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].0, "solid.fillet");
    assert_eq!(commands[0].1["faces"].as_array().unwrap().len(), 1);
    assert!(commands[0].1.get("edges").is_none(), "face edges are resolved by the engine");
}

#[test]
fn restored_face_fillet_keeps_faces_when_tangent_chain_changes() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.fillet", json!({"faces":[[5,5,20]],"radius":1,"name":"Round"})).unwrap();
    let id = h.app.session.doc.find_feature("Round").unwrap().id;
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(d.inputs[0].items.iter().any(|s| matches!(s, Sel::Face { .. })));
    for enabled in [true, false] {
        if let crate::dialogs::Kind::Fillet { chain, .. } = &mut d.kind {
            *chain = enabled;
        }
        d.sync_fillet_chain(&h.app.session);
        assert!(d.inputs[0].items.iter().any(|s| matches!(s, Sel::Face { .. })));
    }
}

/// Every cell unticked, then the tools change: the cells found again stay unticked.
#[test]
fn boundary_fill_keeps_every_cell_unticked_when_the_tools_change() {
    let mut app = app_with(json!([
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20}},
        {"command": "solid.box", "params": {"length": 20, "width": 20, "height": 20, "corner": [10, 10, 0], "operation": "new"}}
    ]));
    let mut d = start(&mut app, vec![], "solid.boundary_fill");
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
    app.dialog = Some(d);
    let ctx = crate::fonts::test_context();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
    if let Some(Kind::BoundaryFill { cells, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) {
        cells.iter_mut().for_each(|c| c.2 = false);
    }
    app.run("solid.move", json!({"bodies": ["Body2"], "translate": [1, 0, 0]})).unwrap();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut app, ui.ctx())).textures_delta.clear();
    let ticks: Vec<bool> = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::BoundaryFill { cells, .. }) => cells.iter().map(|c| c.2).collect(),
        _ => panic!("open"),
    };
    assert_eq!(ticks, [false; 3]);
}
