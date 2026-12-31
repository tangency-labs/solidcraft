//! The Sweep and Surface Sweep dialogs' options (#771): orientation, twist and end scale reach
//! the commands, and editing a sweep keeps them.
use crate::dialogs::Kind;
use crate::dialogs_surface::Surf;
use crate::scenario::Harness;
use crate::viewport::Hit;
use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{FeatureKind, PathEntry, SweepOrientation};

/// A square `Q` on XY and a path `P` 40 up the Z axis; the square's sketch id.
fn setup(h: &mut Harness) -> u64 {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Q"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"P"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,-40]],"ids":["up"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.doc.find_feature("Q").unwrap().id
}

#[test]
fn a_browser_sketch_fills_a_sweep_or_pipe_path_with_its_curves() {
    for command in ["solid.sweep", "surface.sweep", "solid.pipe"] {
        let mut h = Harness::new();
        let profile = setup(&mut h);
        let path = h.app.run("sketch.create3d", json!({"name":"Route"})).unwrap()["sketch"].as_u64().unwrap();
        let lines = h.app.run("sketch.line3d", json!({"points":[[0,0,0],[0,0,15],[0,0,40]]})).unwrap();
        h.app.run("sketch.point3d", json!({"point":[10,20,30]})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,0],[20,0]],"construction":true})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.session.selection.clear();
        h.app.start(command);
        h.frames(2);
        if command != "solid.pipe" {
            let d = h.app.dialog.as_mut().unwrap();
            d.active = 0;
            assert!(d.pick_sketch(&h.app.session, profile));
            d.active = 1;
            assert!(!d.pick_sketch(&h.app.session, profile), "the profile cannot also be the path");
        }
        h.step(&json!({"click":{"browser":"Route"}})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
        assert_eq!(commands[0].1["path_sketch"], path, "{command}");
        assert_eq!(commands[0].1["path"], lines["curves"], "{command}");
        if command != "solid.pipe" {
            let d = h.app.dialog.as_mut().unwrap();
            d.active = 2;
            assert!(!d.pick_sketch(&h.app.session, path), "Direction still takes just one line");
            d.active = 3;
            let rail = h.app.session.doc.find_feature("P").unwrap().id;
            assert!(d.pick_sketch(&h.app.session, rail));
            assert_eq!(d.inputs[3].items, [Sel::SketchCurve { id: "up".into(), sketch: Some(rail) }]);
        }
    }
}

#[test]
fn replacing_a_path_with_a_planar_sketch_sends_all_drawn_segments_in_one_command() {
    let mut h = Harness::new();
    let profile = setup(&mut h);
    let route = h.app.run("sketch.create", json!({"plane":"XZ"})).unwrap()["sketch"].as_u64().unwrap();
    // Draw the middle last. The evaluator orders the picks by connectivity.
    for (id, a, b) in [("first", 0, -10), ("last", -30, -40), ("middle", -30, -10)] {
        h.app.run("sketch.line", json!({"points":[[0,a],[0,b]],"ids":[id]})).unwrap();
    }
    h.app.run("sketch.line", json!({"points":[[0,0],[10,0]],"construction":true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.sweep").unwrap();
    d.active = 0;
    assert!(d.pick_sketch(&h.app.session, profile));
    d.active = 1;
    assert!(d.pick_sketch(&h.app.session, h.app.session.doc.find_feature("P").unwrap().id));
    assert!(d.pick_sketch(&h.app.session, route));
    let (command, params) = crate::dialogs::apply_commands(&h.app, &d).unwrap().remove(0);
    assert_eq!(params["path_sketch"], route);
    assert_eq!(params["path"], json!(["first", "last", "middle"]));
    h.app.session.execute(&command, &params).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 1);
}

#[test]
fn a_new_sweep_takes_its_options_from_the_dialog() {
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    assert!(h.widget("Twist").is_some() && h.widget("End Scale").is_some() && h.widget("Orientation").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    d.inputs[2].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    let Kind::Sweep { opts, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    opts.orientation = 2;
    opts.twist = "90 deg".into();
    opts.scale = "0.5".into();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::Sweep { orientation, twist, scale, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(*orientation, SweepOrientation::Direction(solidcraft_engine::doc::Dir(Vec3::X)));
    assert_eq!(twist.as_ref().map(|t| t.as_str()), Some("90 deg"));
    assert_eq!(scale.as_ref().map(|k| k.as_str()), Some("0.5"));
}

/// #40204: Square to Faces shows a Faces row and an angle under Orientation, both sweeps take the
/// picked faces and the angle from there, and an edit fills them in again. Another choice hides
/// the row and leaves its pick out.
#[test]
fn square_to_faces_picks_the_faces_of_the_path_and_keeps_them_in_an_edit() {
    for command in ["solid.sweep", "surface.sweep"] {
        let mut h = Harness::new();
        let sketch = setup(&mut h);
        // The path runs up the block's side at y = 0.
        h.app.run("solid.box", json!({"corner":[-20,0,0],"length":40,"width":10,"height":40,"body_name":"Block"})).unwrap();
        h.app.session.selection.clear();
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(3);
        assert!(h.widget("Angle to Faces").is_none(), "{command}");
        let set = |h: &mut Harness, choice: usize| {
            match &mut h.app.dialog.as_mut().unwrap().kind {
                Kind::Sweep { opts, operation } => (opts.orientation, *operation) = (choice, 0),
                Kind::Surface(Surf::Sweep(opts)) => opts.orientation = choice,
                other => panic!("{other:?}"),
            }
            h.frames(3);
        };
        set(&mut h, 3);
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.active, 0, "{command}: the profile is still the first pick");
        d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
        let refused = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
        assert!(refused.contains("select the faces the path lies on"), "{command}: {refused}");
        let side = crate::dialogs::face_sel_shown_on(&h.app.session, "Block", Vec3::new(5.0, 0.0, 20.0)).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        let faces = d.inputs.iter().position(|i| i.label == "Faces").unwrap();
        d.inputs[faces].items = vec![side.clone()];
        match &mut d.kind {
            Kind::Sweep { opts, .. } | Kind::Surface(Surf::Sweep(opts)) => opts.angle_to_faces = "15 deg".into(),
            other => panic!("{other:?}"),
        }
        h.frames(2);
        assert!(h.widget("Angle to Faces").is_some(), "{command}");
        // Another choice leaves them out, and coming back brings the pick again.
        set(&mut h, 0);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs.iter().all(|i| i.label != "Faces"), "{command}");
        assert!(crate::dialogs::apply_commands(&h.app, d).unwrap()[0].1.get("orientation").is_none(), "{command}");
        set(&mut h, 3);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        let f = h.app.session.doc.features.last().unwrap().clone();
        let on = f.kind.sweep_faces().unwrap_or_else(|| panic!("{:?}", f.kind));
        assert_eq!((on.body.0.as_str(), on.faces.len(), on.angle.as_ref().map(|a| a.as_str())), ("Block", 1, Some("15 deg")), "{command}");
        assert!(on.faces[0].0.y.abs() < 1e-9, "{command}: {:?}", on.faces);
        // The edit shows what is stored, and OK without a change keeps the feature.
        h.app.edit_feature(f.id);
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(d.inputs.iter().any(|i| i.label == "Faces" && i.items.len() == 1), "{command}: {:?}", d.inputs);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        assert_eq!(h.app.session.doc.feature(f.id).unwrap().kind.sweep_faces(), Some(on), "{command}");
    }
}

/// A drum of radius `r` (a parameter, 10), one turn of a helix on it (sketch `Helix`), and a 1 mm
/// square on it where the helix starts (sketch `Lip`); the helix's curve id.
fn drum(h: &mut Harness) -> String {
    h.app.run("parameters.add", json!({"name": "r", "expression": "10"})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": "r", "height": 40, "body_name": "Drum"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Helix"})).unwrap();
    let turn =
        json!({"face": [10, 0, 20], "input": "turns_and_pitch", "turns": 1, "pitch": 10, "start": {"point": [10, 0, 10]}, "end": {"angle": 0}});
    let made = h.app.run("sketch.helix", turn).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // The XZ sketch's y runs down world Z.
    h.app.run("sketch.create", json!({"plane": "XZ", "name": "Lip"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [10, -10], "p1": [11, -11]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    made["wires"][0].as_str().unwrap().to_string()
}

/// A sweep square to a drum, whose radius then grows from 10 to 12: the point the face was picked
/// at is inside the drum now. The dialog opens on the face it is, found by its name, and OK keeps
/// the sweep on it.
#[test]
fn editing_a_sweep_square_to_a_face_an_earlier_change_moved_keeps_the_face() {
    for (command, operation) in [("solid.sweep", Some("new")), ("solid.sweep", Some("join")), ("surface.sweep", None)] {
        let mut h = Harness::new();
        let wire = drum(&mut h);
        let mut params = json!({"sketch": "Lip", "path_sketch": "Helix", "path": [wire], "name": "Swept",
                                "orientation": {"faces": [[-10, 0, 15]], "body": "Drum", "angle": "5 deg"}});
        if let Some(operation) = operation {
            params["operation"] = json!(operation);
        }
        h.app.run(command, params).unwrap();
        h.app.run("parameters.change", json!({"name": "r", "expression": "12"})).unwrap();
        h.frames(4);
        let f = h.app.session.doc.find_feature("Swept").unwrap().clone();
        assert!(h.app.session.model.result(f.id).unwrap().error.is_none(), "{command} {operation:?}");
        h.app.edit_feature(f.id);
        h.frames(4);
        let d = h.app.dialog.as_ref().unwrap();
        let faces = d.inputs.iter().find(|i| i.label == "Faces").map(|i| i.items.clone()).unwrap_or_default();
        let [Sel::Face { body, point, .. }] = faces.as_slice() else { panic!("{command} {operation:?}: {faces:?}") };
        assert_eq!(body, "Drum", "{command} {operation:?}");
        assert!((cad_geom::det::DetMath::det_hypot(point.x, point.y) - 12.0).abs() < 1e-6, "{command} {operation:?}: {point:?}");
        h.settle();
        h.step(&json!({"widget": "OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{command} {operation:?}: {:?}", h.app.session.log);
        let now = h.app.session.doc.feature(f.id).unwrap();
        assert!(h.app.session.model.result(f.id).unwrap().error.is_none(), "{command} {operation:?}");
        assert_eq!(now.face_names, f.face_names, "{command} {operation:?}");
        assert_eq!(now.kind.sweep_faces().unwrap().angle, f.kind.sweep_faces().unwrap().angle, "{command} {operation:?}");
    }
}

/// Guide rails set the profile's turn, so they can't go with Square to Faces: OK says so and leaves
/// the dialog open, where it swept along the rails alone with the picked faces dropped.
#[test]
fn guide_rails_with_square_to_faces_are_refused() {
    for command in ["solid.sweep", "surface.sweep"] {
        let mut h = Harness::new();
        let sketch = setup(&mut h);
        h.app.run("solid.box", json!({"corner":[-20,0,0],"length":40,"width":10,"height":40,"body_name":"Block"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XZ","name":"R"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[5,0],[10,-40]],"ids":["out"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let rail = h.app.session.doc.find_feature("R").unwrap().id;
        h.app.session.selection.clear();
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(3);
        match &mut h.app.dialog.as_mut().unwrap().kind {
            Kind::Sweep { opts, operation } => (opts.orientation, *operation) = (crate::dialogs_sweep::SQUARE_TO_FACES, 0),
            Kind::Surface(Surf::Sweep(opts)) => opts.orientation = crate::dialogs_sweep::SQUARE_TO_FACES,
            other => panic!("{other:?}"),
        }
        h.frames(3);
        let side = crate::dialogs::face_sel_shown_on(&h.app.session, "Block", Vec3::new(5.0, 0.0, 20.0)).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
        d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
        d.inputs[3].items = vec![Sel::SketchCurve { id: "out".into(), sketch: Some(rail) }];
        let faces = d.inputs.iter().position(|i| i.label == "Faces").unwrap();
        d.inputs[faces].items = vec![side];
        h.frames(2);
        let before = h.app.session.doc.features.len();
        h.step(&json!({"widget":"OK"})).unwrap();
        h.settle();
        let said = h.app.dialog.as_ref().and_then(|d| d.error.clone().or_else(|| h.app.preview.error.clone()));
        let error = said.unwrap_or_else(|| panic!("{command} took the rails: {:?}", h.app.session.log));
        assert!(error.contains("guide rails set the profile's turn"), "{command}: {error}");
        assert_eq!(h.app.session.doc.features.len(), before, "{command}");
    }
}

#[test]
fn a_plain_sweep_from_the_dialog_stores_no_options() {
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.features.last().unwrap();
    let FeatureKind::Sweep { orientation, twist, scale, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(orientation.is_perpendicular() && twist.is_none() && scale.is_none());
    assert!(matches!(&f.kind, FeatureKind::Sweep { start_offset: None, end_offset: None, .. }), "{:?}", f.kind);
}

/// #37695: Sweep's Advanced section has the distances it stops short of its path's ends, 0 in a
/// new sweep. The 40 long path less 5 and 10 leaves the square's sweep from z 5 to 30; the edit
/// form shows both as stored, and one set back to 0 is stored as none. Surface Sweep has no such
/// rows.
#[test]
fn a_sweep_stops_short_of_its_paths_ends_from_the_dialog() {
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"surface.sweep"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    assert!(h.widget("Twist").is_some() && h.widget("Start Offset").is_none() && h.widget("End Offset").is_none());
    h.app.dialog = None;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    if h.widget("Twist").is_none() {
        h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    }
    assert!(h.widget("Start Offset").is_some() && h.widget("End Offset").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    let Kind::Sweep { opts, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!((opts.start_offset.as_str(), opts.end_offset.as_str()), ("0 mm", "0 mm"));
    (opts.start_offset, opts.end_offset) = ("5 mm".into(), "10 mm".into());
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let stored = |h: &Harness| {
        let f = h.app.session.doc.features.last().unwrap();
        let FeatureKind::Sweep { start_offset, end_offset, .. } = &f.kind else { panic!("{:?}", f.kind) };
        [start_offset, end_offset].map(|e| e.as_ref().map(|e| e.as_str().to_string()))
    };
    assert_eq!(stored(&h), [Some("5 mm".to_string()), Some("10 mm".to_string())]);
    let bounds = solidcraft_engine::kernel::measure(&h.app.session.model.state().bodies[0].body).unwrap().bbox;
    assert!((bounds.min.z - 5.0).abs() < 1e-6 && (bounds.max.z - 30.0).abs() < 1e-6, "{bounds:?}");
    let id = h.app.session.doc.features.last().unwrap().id;
    h.step(&json!({"call":"ui.editFeature","params":{"feature":id}})).unwrap();
    h.frames(8);
    let Kind::Sweep { opts, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("not the sweep's form") };
    assert_eq!((opts.start_offset.as_str(), opts.end_offset.as_str()), ("5 mm", "10 mm"));
    opts.start_offset = "0 mm".into();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(stored(&h), [None, Some("10 mm".to_string())]);
}

/// The distances are lengths in the design's unit, as every other length field: in an inch design a
/// bare 0.1 is 0.1 in, so the sweep starts 2.54 mm along. An emptied field is no distance.
#[test]
fn a_sweeps_distances_from_its_paths_ends_follow_the_design_unit() {
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "solid.sweep").unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    let Kind::Sweep { opts, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    assert_eq!((opts.start_offset.as_str(), opts.end_offset.as_str()), ("0 in", "0 in"));
    (opts.start_offset, opts.end_offset) = ("0.1".into(), String::new());
    let (command, params) = crate::dialogs::apply_commands(&h.app, &d).unwrap().remove(0);
    assert!(params.get("end_offset").is_none(), "{params}");
    h.app.session.execute(&command, &params).unwrap();
    let bounds = solidcraft_engine::kernel::measure(&h.app.session.model.state().bodies[0].body).unwrap().bbox;
    assert!((bounds.min.z - 2.54).abs() < 1e-6 && (bounds.max.z - 40.0).abs() < 1e-6, "{bounds:?}");
}

#[test]
fn editing_sweeps_keeps_their_options() {
    let mut h = Harness::new();
    setup(&mut h);
    h.app
        .run(
            "solid.sweep",
            json!({"sketch":"Q","path_sketch":"P","path":["up"],"orientation":[1,1,0],"twist":"30 deg","scale":"2","operation":"new","name":"Solid"}),
        )
        .unwrap();
    h.app
        .run(
            "surface.sweep",
            json!({"sketch":"Q","path_sketch":"P","path":["up"],"orientation":"parallel","twist":"45 deg","scale":"0.5","name":"Sheet"}),
        )
        .unwrap();
    h.frames(4);
    for name in ["Solid", "Sheet"] {
        let before = h.app.session.doc.find_feature(name).unwrap().clone();
        h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
        h.frames(8);
        match &h.app.dialog.as_ref().unwrap().kind {
            Kind::Sweep { opts, .. } | Kind::Surface(Surf::Sweep(opts)) => assert_eq!(opts.twist, if name == "Solid" { "30 deg" } else { "45 deg" }),
            k => panic!("{k:?}"),
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        // The options come back as they were (the profile pick is stored by its curves).
        let options = |k: &FeatureKind| match k {
            FeatureKind::Sweep { orientation, twist, scale, .. } | FeatureKind::SurfaceSweep { orientation, twist, scale, .. } => {
                (orientation.clone(), twist.clone(), scale.clone())
            }
            k => panic!("{k:?}"),
        };
        let after = h.app.session.doc.find_feature(name).unwrap();
        assert_eq!(options(&after.kind), options(&before.kind), "{name}");
        assert_eq!(after.param_names, before.param_names, "{name}");
    }
}

/// #2216: the path of a sweep is the path the user chose: an edge of a body can be the path, as
/// a sketch's curve is. The pick goes into the Path input and the sweep is built with it.
#[test]
fn a_sweep_takes_a_body_edge_as_its_path() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    // A block whose upright corner edge is the path, and a square profile at its foot.
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [-40, 0, 0]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Q"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Q").unwrap().id;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    // The Path input is the one the click goes to.
    d.active = 1;
    let Kind::Sweep { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = 0;
    h.frames(2);
    // The corner edge of the block, where the cursor is.
    let at = h.at(&json!({"world": [0.0, 0.0, 5.0]})).unwrap();
    h.step(&json!({"move": at})).unwrap();
    h.step(&json!({"click": at})).unwrap();
    let path = h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
    assert!(matches!(path.as_slice(), [Sel::Edge { .. }]), "the path took the edge: {path:?}");
    h.step(&json!({"widget":"OK"})).unwrap();
    let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
    assert!(refused.is_none(), "the sweep was refused: {refused:?}");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.features.last().unwrap();
    assert!(matches!(f.kind, FeatureKind::Sweep { .. }), "{:?}", f.kind);
}

/// #35212: editing a Pipe, Sweep or Surface Sweep whose path is a body's edge opens on that edge,
/// and OK keeps it, when an earlier feature has moved the edge. The 40 x 20 x 10 block stands at
/// y = dy and each path is its bottom front edge, picked at (20, 0, 0) while dy = 0. At dy = -20
/// that edge is at y = -20, and the block's bottom back edge runs through the saved point.
#[test]
fn editing_a_path_along_a_moved_edge_keeps_that_edge() {
    let mut h = Harness::new();
    let path = |name: &str, extra: serde_json::Value| {
        let mut params = json!({"path_body": "Block", "path_edges": [[20, 0, 0]], "name": name});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        params
    };
    for (command, params) in [
        ("parameters.add", json!({"name": "dy", "expression": "0 mm"})),
        ("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, "dy", 0], "body_name": "Block"})),
        ("sketch.create", json!({"plane": "YZ", "name": "Prof"})),
        ("sketch.circle.center", json!({"center": ["dy", 0], "radius": 2})),
        ("sketch.finish", json!({})),
        ("solid.pipe", path("Pipe", json!({"diameter": 4, "operation": "new"}))),
        ("solid.sweep", path("Solid", json!({"sketch": "Prof", "operation": "new"}))),
        ("surface.sweep", path("Sheet", json!({"sketch": "Prof"}))),
        ("parameters.change", json!({"name": "dy", "expression": "-20 mm"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.frames(4);
    for (name, input) in [("Pipe", 0), ("Solid", 1), ("Sheet", 1)] {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
        h.frames(8);
        let picks = h.app.dialog.as_ref().unwrap().inputs[input].items.clone();
        let [Sel::Edge { body, point, .. }] = picks.as_slice() else { panic!("{name}: {picks:?}") };
        assert_eq!(body, "Block", "{name}");
        assert!((point.y + 20.0).abs() < 1e-6 && point.z.abs() < 1e-6, "{name} opens on another edge: {point:?}");
        h.settle();
        h.step(&json!({"widget":"OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{name}: {:?}", h.app.session.log);
        let f = h.app.session.doc.find_feature(name).unwrap();
        assert!(h.app.session.model.result(f.id).unwrap().error.is_none(), "{name}");
        let (_, edges) = f.kind.edge_path().unwrap();
        assert!(edges.len() == 1 && (edges[0].0.y + 20.0).abs() < 1e-6, "{name} was moved to another edge: {edges:?}");
    }
}

/// The same for a Pattern on Path, which follows its body's edges by name too: its window opens on
/// the edge it was picked on, and OK leaves the copies where they are. The path starts at the end
/// nearest its first pick, so it is tried from both halves of the edge.
#[test]
fn editing_a_path_pattern_along_a_moved_edge_keeps_that_edge() {
    for x in [10, 30] {
        let mut h = Harness::new();
        for (command, params) in [
            ("parameters.add", json!({"name": "dy", "expression": "0 mm"})),
            ("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, "dy", 0], "body_name": "Block"})),
            ("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [100, 0, 0], "body_name": "Peg"})),
            (
                "solid.pattern.path",
                json!({"bodies": ["Peg"], "path_body": "Block", "path_edges": [[x, 0, 0]], "count": 2, "spacing": 10, "name": "Row"}),
            ),
            ("parameters.change", json!({"name": "dy", "expression": "-20 mm"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        h.frames(4);
        let boxes = |h: &mut Harness| h.app.session.execute("inspect.measure", &json!({})).unwrap()["bodies"].clone();
        let before = boxes(&mut h);
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Row"}})).unwrap();
        h.frames(8);
        let picks = h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
        let [Sel::Edge { body, point, .. }] = picks.as_slice() else { panic!("{x}: {picks:?}") };
        assert_eq!(body, "Block", "{x}");
        assert!((point.y + 20.0).abs() < 1e-6 && point.z.abs() < 1e-6, "{x} opens on another edge: {point:?}");
        h.settle();
        h.step(&json!({"widget":"OK"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{x}: {:?}", h.app.session.log);
        assert_eq!(boxes(&mut h), before, "{x}: OK moved the copies");
    }
}

/// A rail picked in the dialog reaches the command with its sketch, the fit with it; editing the
/// sweep brings both back and keeps them.
#[test]
fn a_rail_picked_in_the_dialog_is_kept_through_an_edit() {
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.app.run("sketch.create", json!({"plane":"XZ","name":"R"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[5,0],[10,-40]],"ids":["out"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let rail_sketch = h.app.session.doc.find_feature("R").unwrap().id;
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    assert!(h.widget("Rail Fit").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    d.inputs[3].items = vec![Sel::SketchCurve { id: "out".into(), sketch: None }];
    let Kind::Sweep { opts, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    opts.rail_fit = 1;
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let rails = |h: &Harness| match &h.app.session.doc.find_feature(&name).unwrap().kind {
        FeatureKind::Sweep { rails, rail_fit, .. } => (rails.clone(), *rail_fit),
        k => panic!("{k:?}"),
    };
    let (stored, fit) = rails(&h);
    assert_eq!(stored, vec![solidcraft_engine::doc::SweepRail { sketch: solidcraft_engine::doc::SketchId(rail_sketch), curves: vec!["out".into()] }]);
    assert_eq!(fit, solidcraft_engine::doc::RailFit::Stretch);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[3].items, vec![Sel::SketchCurve { id: "out".into(), sketch: Some(rail_sketch) }]);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(rails(&h), (stored, fit));
}

/// #2216: a sweep whose path is a body's edge comes back on the body it was picked on, even
/// when another body has an edge at the same place: the path must not change on an edit.
#[test]
fn a_sweep_path_edge_is_restored_on_the_body_it_was_picked_on() {
    let mut h = Harness::new();
    // Two blocks that share the upright edge at (0, 20): the path is on the second one.
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [-40, 0, 0], "body_name": "B"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [-40, 20, 0], "body_name": "A"})).unwrap();
    // A square profile at the origin.
    h.app.run("sketch.create", json!({"plane":"XY","name":"Q"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // The sweep's path is the shared edge, on the body A.
    h.app.run("solid.sweep", json!({"sketch":"Q","path_body":"A","path_edges":[[0,20,5]],"operation":"new","name":"Swept"})).unwrap();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Swept"}})).unwrap();
    h.frames(8);
    let path = h.app.dialog.as_ref().unwrap().inputs[1].items.clone();
    match path.as_slice() {
        [Sel::Edge { body, .. }] => assert_eq!(body, "A", "the path was restored on another body"),
        other => panic!("the path was not restored as an edge: {other:?}"),
    }
}

/// #17550: a sweep whose path curve was deleted from its sketch fails with "unknown path curve
/// `l1`", and the guide curve cannot be picked again: the stale pick stays in the Path input and
/// the sweep keeps failing. The path must be picked again, and the sweep must build.
#[test]
fn a_sweep_path_curve_deleted_from_its_sketch_can_be_picked_again() {
    let mut h = Harness::new();
    // A square `Q` on XY (the profile), a path `P` on XZ (the line `l1`) and `R` on YZ (a line
    // `l1` as well: curve ids repeat from one sketch to the next, #3726).
    h.app.run("sketch.create", json!({"plane":"XY","name":"Q"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[5,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"P"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,-40]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[20,0],[20,-20]],"ids":["keep"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"YZ","name":"R"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,-30]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let other = h.app.session.doc.find_feature("R").unwrap().id;
    // The sweep follows P's line.
    h.app.run("solid.sweep", json!({"sketch":"Q","path_sketch":"P","path":["l1"],"operation":"new","name":"Swept"})).unwrap();
    let swept = h.app.session.doc.find_feature("Swept").unwrap().id;
    assert!(h.app.session.model.result(swept).unwrap().error.is_none(), "{:?}", h.app.session.log);
    // The line is deleted from P: the sweep cannot find its path curve any more.
    h.app.run("sketch.edit", json!({"sketch":"P"})).unwrap();
    h.app.run("sketch.delete", json!({"sketch":"P","entities":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    assert_eq!(h.app.session.model.result(swept).unwrap().error.as_deref(), Some("unknown path curve `l1`"));
    // The user opens the sweep and picks the guide curve again, in R.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Swept"}})).unwrap();
    h.frames(8);
    let hit = Hit::SketchCurve { sketch: other, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None };
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 1;
    let pick = d.candidate_on(&h.app.session, &hit, None).expect("the line of R is a valid path pick");
    d.pick(&h.app.session, pick);
    // The preview of the sweep is computed again, so the dialog's OK is drawn with what the
    // picks make now.
    h.frames(8);
    h.settle();
    h.step(&json!({"widget":"OK"})).unwrap();
    h.settle();
    // The sweep follows R's line now, and builds.
    let f = h.app.session.doc.find_feature("Swept").unwrap();
    let FeatureKind::Sweep { path_sketch, path, .. } = &f.kind else { panic!("{:?}", f.kind) };
    assert_eq!(path_sketch.0, other, "the sweep still follows the stale path");
    assert_eq!(path, &vec![PathEntry::OfPathSketch("l1".into())]);
    assert!(
        h.app.session.model.result(f.id).unwrap().error.is_none(),
        "the sweep does not build: {:?}",
        h.app.session.model.result(f.id).unwrap().error
    );
    assert!(h.app.dialog.is_none(), "the sweep was not applied: {:?}", h.app.preview.error);
}

/// A 40 x 20 x 10 block `B` whose four upright edges are rounded 4: its top outline is eight
/// edges, each running on smoothly into the next. The display index of its top front edge.
fn rounded_block(h: &mut Harness) -> (usize, Vec3) {
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "B"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 5], [40, 0, 5], [0, 20, 5], [40, 20, 5]], "radius": 4, "tangent_chain": false})).unwrap();
    let world = crate::open_meshing::session_world(&h.app.session);
    let b = world.body("B").unwrap();
    let at = Vec3::new(20.0, 0.0, 10.0);
    // The straight top front edge: every point of it at y = 0, z = 10.
    let index = b.mesh().edges.iter().position(|e| e.len() > 1 && e.iter().all(|p| p.y.abs() < 1e-6 && (p.z - 10.0).abs() < 1e-6)).unwrap();
    (index, at)
}

/// The Sweep dialog's Path has a Tangent Chain switch: ticked, one pick of a body edge brings
/// every edge that continues it smoothly (the block's whole rounded top outline); a listed
/// row's remove button takes the whole chain out; unticked, the path is the picked edge again.
#[test]
fn sweep_path_tangent_chain_brings_the_smooth_outline() {
    let mut h = Harness::new();
    let (index, at) = rounded_block(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let top = |h: &Harness| -> Vec<Sel> { h.app.dialog.as_ref().unwrap().inputs[1].items.clone() };
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].chain, Some(false), "off by default");
    h.app.dialog.as_mut().unwrap().active = 1;
    let pick = Sel::Edge { body: "B".into(), index, point: at };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
    h.frames(2);
    assert_eq!(top(&h), vec![pick.clone()], "off: only the picked edge");
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    let chain = top(&h);
    assert_eq!(chain.len(), 8, "{chain:?}");
    assert!(chain.iter().all(|x| matches!(x, Sel::Edge { point, .. } if (point.z - 10.0).abs() < 1e-6)), "{chain:?}");
    // Picking the same edge again takes the chain out, and again brings it back.
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
    h.frames(2);
    assert!(top(&h).is_empty(), "{:?}", top(&h));
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
    h.frames(2);
    assert_eq!(top(&h).len(), 8);
    // A listed row of the chain (not the picked edge) takes the whole chain with it.
    let other = top(&h)[3].clone();
    let d = h.app.dialog.as_mut().unwrap();
    d.remove_listed(&h.app.session, 1, 3, &other);
    h.frames(2);
    assert!(top(&h).is_empty(), "{:?}", top(&h));
    // Unticked: back to the picked edges.
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
    h.frames(2);
    assert_eq!(top(&h).len(), 8);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h), vec![pick]);
}

/// Tangent Chain keeps every edge picked by hand: two edges of one chain picked before it is
/// ticked both come back when it is unticked, and a marquee that replaces an expanded chain with
/// one of its edges brings that edge's chain (not nothing) and that edge alone when unticked.
#[test]
fn tangent_chain_keeps_each_hand_picked_edge() {
    let mut h = Harness::new();
    let (index, at) = rounded_block(&mut h);
    let world = crate::open_meshing::session_world(&h.app.session);
    // The straight top back edge: every point of it at y = 20, z = 10.
    let back = world
        .body("B")
        .unwrap()
        .mesh()
        .edges
        .iter()
        .position(|e| e.len() > 1 && e.iter().all(|p| (p.y - 20.0).abs() < 1e-6 && (p.z - 10.0).abs() < 1e-6))
        .unwrap();
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let top = |h: &Harness| -> Vec<Sel> { h.app.dialog.as_ref().unwrap().inputs[1].items.clone() };
    h.app.dialog.as_mut().unwrap().active = 1;
    let front = Sel::Edge { body: "B".into(), index, point: at };
    let back = Sel::Edge { body: "B".into(), index: back, point: Vec3::new(20.0, 20.0, 10.0) };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, front.clone());
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, back.clone());
    h.frames(2);
    assert_eq!(top(&h), vec![front.clone(), back.clone()]);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h).len(), 8, "{:?}", top(&h));
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h), vec![front.clone(), back.clone()], "both hand-picked edges come back");
    // Ticked again (8 edges), a marquee taking only the back edge replaces the chain with its own.
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h).len(), 8);
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, vec![back.clone()], false);
    h.frames(2);
    let chain = top(&h);
    assert_eq!(chain.len(), 8, "{chain:?}");
    assert_eq!(chain[0], back, "{chain:?}");
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h), vec![back]);
}

/// A marquee that adds an edge already listed through another pick's chain still makes it a pick:
/// unticking Tangent Chain brings back both picks, not only the first. A marquee over a whole
/// smooth loop walks the chain once (the other picks lie in it), and removing one row of it still
/// takes every pick whose chain held that row.
#[test]
fn tangent_chain_marquee_over_a_listed_edge_keeps_it_as_a_pick() {
    let mut h = Harness::new();
    let (index, at) = rounded_block(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let top = |h: &Harness| -> Vec<Sel> { h.app.dialog.as_ref().unwrap().inputs[1].items.clone() };
    h.app.dialog.as_mut().unwrap().active = 1;
    let front = Sel::Edge { body: "B".into(), index, point: at };
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, front.clone());
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    let chain = top(&h);
    assert_eq!(chain.len(), 8, "{chain:?}");
    // An additive marquee over an edge the chain already lists changes no row but is a pick.
    let other = chain[3].clone();
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, vec![other.clone()], true);
    h.frames(2);
    assert_eq!(top(&h), chain);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert_eq!(top(&h), vec![front.clone(), other.clone()], "both picks come back");
    // Ticked, a replacing marquee over the whole loop: the same eight rows, one walk.
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    h.app.dialog.as_mut().unwrap().take_box(&h.app.session, chain.clone(), false);
    h.frames(2);
    assert_eq!(top(&h), chain);
    let seeds = &h.app.dialog.as_ref().unwrap().inputs[1].chain_seeds;
    assert_eq!(seeds.len(), 8);
    assert_eq!(seeds.iter().filter(|(_, c)| c.is_some()).count(), 1, "one walk for the loop");
    // Removing a row takes out every pick, each of whose chain is the whole loop.
    let row = top(&h).iter().position(|x| *x == other).expect("the row is listed");
    h.app.dialog.as_mut().unwrap().remove_listed(&h.app.session, 1, row, &other);
    h.frames(2);
    assert!(top(&h).is_empty(), "{:?}", top(&h));
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.frames(2);
    assert!(top(&h).is_empty(), "{:?}", top(&h));
}

/// #16084: Pipe and Pattern on Path take a body's edges as their path, as Sweep does: with
/// Tangent Chain ticked, one pick of the rounded block's top front edge sends its whole top
/// outline (eight edges) as `path_body` and `path_edges`, with no sketch anywhere in the design
/// (none is drawn, projected or made), and editing the feature brings the eight edges back into
/// the Path input.
#[test]
fn pipe_and_path_pattern_take_a_tangent_chain_of_body_edges() {
    let mut h = Harness::new();
    let (index, at) = rounded_block(&mut h);
    h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [19, -1, 10], "body_name": "Pin"})).unwrap();
    let pick = Sel::Edge { body: "B".into(), index, point: at };
    for (command, path_input) in [("solid.pipe", 0), ("solid.pattern.path", 1)] {
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(3);
        if path_input == 1 {
            h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Pin".into() }];
        }
        h.app.dialog.as_mut().unwrap().active = path_input;
        h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick.clone());
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[path_input].items.len(), 8, "{command}");
        h.step(&json!({"widget":"OK"})).unwrap();
        let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        assert!(refused.is_none(), "{command} was refused: {refused:?}");
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.session.log);
        let doc = &h.app.session.doc;
        let f = doc
            .features
            .iter()
            .rev()
            .find(|f| matches!((command, &f.kind), ("solid.pipe", FeatureKind::Pipe { .. }) | ("solid.pattern.path", FeatureKind::Pattern { .. })))
            .unwrap_or_else(|| panic!("{command}: {:?} {:?}", doc.features.iter().map(|f| &f.name).collect::<Vec<_>>(), h.app.session.log));
        let (body, edges, curves) = match &f.kind {
            FeatureKind::Pipe { path_body, path_edges, path, .. } => (path_body.clone(), path_edges.len(), path.len()),
            FeatureKind::Pattern { pattern: solidcraft_engine::doc::PatternKind::Path { path_body, path_edges, path, .. }, .. } => {
                (path_body.clone(), path_edges.len(), path.len())
            }
            other => panic!("{command}: {other:?}"),
        };
        // The edges are the path themselves: no sketch curve stands between them and the feature.
        assert_eq!((body.map(|b| b.0), edges, curves), (Some("B".to_string()), 8, 0), "{command}");
        assert!(!doc.features.iter().any(|f| matches!(f.kind, FeatureKind::Sketch { .. })), "{command}: the design has a sketch");
        assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()), "{command}: {:?}", h.app.session.model.results.last());
        let feature = f.name.clone();
        h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
        h.frames(8);
        let d = h.app.dialog.as_ref().unwrap();
        let path = d
            .inputs
            .get(path_input)
            .map(|i| i.items.clone())
            .unwrap_or_else(|| panic!("{command} {feature}: {:?} {:?}", d.kind, d.inputs.iter().map(|i| &i.label).collect::<Vec<_>>()));
        assert_eq!(path.len(), 8, "{command}: {path:?}");
        assert!(path.iter().all(|x| matches!(x, Sel::Edge { body, .. } if body == "B")), "{command}: {path:?}");
        h.app.dialog = None;
    }
}

#[test]
fn sketch_tangent_chain_stops_at_corners_and_restores_the_pick() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Route"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,10],[0,0],[20,0]],"ids":["before","entry"]})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center":[20,10],"start":[20,0],"sweep":90,"id":"bend"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[50,30],[30,30],[30,10]],"ids":["after","exit"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Route").unwrap().id;
    let pick = |id| crate::selection::curve_pick(id, sketch, None);
    for (command, input) in [
        ("solid.sweep", 1),
        ("solid.pipe", 0),
        ("solid.pattern.path", 1),
        ("surface.sweep", 1),
        ("surface.loft", 0),
        ("surface.boundary", 0),
        ("surface.boundary", 1),
        ("surface.patch", 0),
    ] {
        let s = &h.app.session;
        let mut d = crate::dialogs::Dialog::for_command(&h.app, command).unwrap();
        d.active = input;
        d.set_input_chain(s, input, true);
        d.pick(s, pick("bend"));
        d.sync_input_chains(s);
        let expected = if command == "surface.boundary" && input == 0 { ["entry", "bend", "exit"] } else { ["bend", "entry", "exit"] };
        assert_eq!(d.inputs[input].items, expected.map(pick), "{command}");
        d.set_input_chain(s, input, false);
        assert_eq!(d.inputs[input].items, [pick("bend")]);
        d.set_input_chain(s, input, true);
        d.pick(s, pick("exit"));
        d.sync_input_chains(s);
        assert!(d.inputs[input].items.is_empty(), "{command}");
    }
}

#[test]
fn boundary_sends_a_sketch_tangent_chain_in_loop_order() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Loop"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"ids":["base"]})).unwrap();
    h.app.run("sketch.arc.center_point", json!({"center":[20,10],"start":[20,0],"sweep":90,"id":"bend"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[30,10],[30,30],[0,0]],"ids":["rise","close"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let s = &h.app.session;
    let sketch = s.doc.find_feature("Loop").unwrap().id;
    let mut d = crate::dialogs::Dialog::for_command(&h.app, "surface.boundary").unwrap();
    d.set_input_chain(s, 0, true);
    for id in ["bend", "close"] {
        d.pick(s, crate::selection::curve_pick(id, sketch, None));
        d.sync_input_chains(s);
    }
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert_eq!(commands[0].0, "surface.boundary");
    assert_eq!(commands[0].1["curves"], json!(["base", "bend", "rise", "close"]));
}

#[test]
fn pipe_reopens_with_the_selected_sketch_tangent_chain() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Route"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[20,0],[40,0],[40,20]],"ids":["a","b","c"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Route").unwrap().id;
    let pick = |id| crate::selection::curve_pick(id, sketch, None);
    h.app.start("solid.pipe");
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:Tangent Chain"}})).unwrap();
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick("a"));
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let feature = h.app.session.doc.features.last().unwrap().id;
    h.app.edit_feature(feature);
    h.frames(3);
    let path = &h.app.dialog.as_ref().unwrap().inputs[0];
    assert_eq!(path.items, [pick("a"), pick("b")]);
    assert_eq!(path.chain, Some(false));
}

/// Every input that takes a chain of edges offers Tangent Chain, off: both Sweeps' Path, the
/// Surface Loft's sections, Blend's two edge sets, Boundary's curves, Patch's boundary and
/// Ruled's edges.
#[test]
fn edge_chain_inputs_offer_tangent_chain() {
    let mut h = Harness::new();
    rounded_block(&mut h);
    for (command, labels) in [
        ("solid.sweep", &["Path"][..]),
        ("surface.sweep", &["Path"][..]),
        ("surface.loft", &["Sections"][..]),
        ("surface.blend", &["From edges", "To edges"][..]),
        ("surface.boundary", &["Curves", "Cross curves"][..]),
        ("surface.patch", &["Boundary"][..]),
        ("surface.ruled", &["Edges"][..]),
        ("solid.pipe", &["Path"][..]),
        ("solid.pattern.path", &["Path"][..]),
    ] {
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{command}: no dialog"));
        for inp in &d.inputs {
            let want = if labels.contains(&inp.label) { Some(false) } else { None };
            assert_eq!(inp.chain, want, "{command}: {}", inp.label);
        }
        h.app.dialog = None;
    }
}

#[test]
fn double_click_toggles_only_the_connected_3d_path() {
    let mut h = Harness::new();
    let profile = setup(&mut h);
    let sketch = h.app.run("sketch.create3d", json!({})).unwrap()["sketch"].as_u64().unwrap();
    let mut lines = Vec::new();
    // Out of order, with a reversed segment. The other line coincides in XY only.
    for points in [[[10, 0, 30], [10, 20, 30]], [[0, 0, 0], [0, 0, 20]], [[10, 0, 30], [0, 0, 20]], [[0, 0, 21], [10, 0, 31]]] {
        let line = h.app.run("sketch.line3d", json!({"points":points})).unwrap();
        lines.push(line["curves"][0].as_str().unwrap().to_string());
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    for (command, input) in [("solid.sweep", 1), ("surface.sweep", 1), ("solid.pipe", 0), ("solid.loft", 1), ("surface.loft", 0)] {
        let mut d = crate::dialogs::Dialog::for_command(&h.app, command).unwrap();
        if input == 1 {
            d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
        }
        d.active = input;
        h.app.dialog = Some(d);
        h.app.viewport.hover = Some(Hit::SketchCurve { sketch, id: lines[2].clone(), straight: true, point: Vec3::ZERO, ink_frame: None });
        assert!(crate::sketch_modify_ui::double_click_entities(&mut h.app), "{command}");
        let items = &h.app.dialog.as_ref().unwrap().inputs[input].items;
        assert_eq!(items.len(), 3, "{command}");
        for id in &lines[..3] {
            assert!(items.contains(&crate::selection::curve_pick(id, sketch, None)));
        }
        assert!(crate::sketch_modify_ui::double_click_entities(&mut h.app));
        assert!(h.app.dialog.take().unwrap().inputs[input].items.is_empty());
    }
}

#[test]
fn double_click_selects_connected_sweep_path_curves() {
    let mut h = Harness::new();
    let profile = setup(&mut h);
    h.app.run("sketch.create", json!({"plane":"XZ","name":"Chain"})).unwrap();
    // Neither the centerline nor the construction bridge to "far" belongs to this path.
    h.app
        .run(
            "sketch.line",
            json!({
                "points":[[-10,0],[0,0],[0,-20],[10,-40],[20,-40],[30,-40]],
                "ids":["axis","seg1","seg2","bridge","far"]
            }),
        )
        .unwrap();
    h.app.run("sketch.centerline", json!({"curves":["axis"],"value":true})).unwrap();
    h.app.run("sketch.construction", json!({"curves":["bridge"],"value":true})).unwrap();
    h.app.run("sketch.line", json!({"points":[[60,0],[60,10]],"ids":["lone"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Chain").unwrap().id;
    assert!(h.app.session.active_sketch.is_none());
    for command in ["solid.sweep", "surface.sweep"] {
        h.step(&json!({"call":"ui.start","params":{"command":command}})).unwrap();
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
        d.active = 1;
        h.app.viewport.hover = Some(Hit::SketchCurve { sketch, id: "seg1".into(), straight: true, point: Vec3::ZERO, ink_frame: None });
        assert!(crate::sketch_modify_ui::double_click_entities(&mut h.app), "{command}");
        let items = &h.app.dialog.as_ref().unwrap().inputs[1].items;
        assert_eq!(items.len(), 2);
        for id in ["seg1", "seg2"] {
            assert!(items.contains(&crate::selection::curve_pick(id, sketch, h.app.session.active_sketch)));
        }
        assert!(crate::sketch_modify_ui::double_click_entities(&mut h.app));
        assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty());
        h.app.dialog = None;
    }
}

/// The Sweep window shows the bodies a Join joins, and joins the body picked there (#17895).
/// With none picked (All), a Join takes every body the material meets. Its row sits under
/// Operation, above the Advanced section.
#[test]
fn sweep_join_joins_the_target_bodies_picked_in_the_dialog() {
    for picked in [vec![], vec!["Left"]] {
        let mut h = Harness::new();
        // Two slabs the swept square passes through: All joins both of them.
        h.app.run("solid.box", json!({"length":6,"width":6,"height":10,"corner":[-3,-3,-5],"body_name":"Left"})).unwrap();
        h.app.run("solid.box", json!({"length":6,"width":6,"height":15,"corner":[-3,-3,30],"body_name":"Right"})).unwrap();
        let sketch = setup(&mut h);
        h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
        h.frames(3);
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
            d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
            let Kind::Sweep { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
            *operation = 1;
        }
        // The operation is picked by hand, as in the window's list.
        h.app.dialog.as_mut().unwrap().op_auto.manual = true;
        h.frames(2);
        let shown = |h: &Harness| h.app.dialog.as_ref().and_then(crate::dialogs::targets::bodies);
        assert_eq!(shown(&h), Some(vec![]), "a sketch on no body: All");
        let y = |text: &str| h.widget(text).map(|at| at[1]).unwrap_or_else(|| panic!("no {text} row"));
        assert!(y("Operation") < y("Target bodies") && y("Target bodies") < y("Advanced"), "Target Bodies under Operation");
        if !picked.is_empty() {
            crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, &picked);
            h.frames(2);
            assert_eq!(shown(&h), Some(picked.iter().map(|n| n.to_string()).collect()));
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        let FeatureKind::Sweep { targets, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("sweep") };
        let targets: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
        let bodies = crate::open_meshing::session_world(&h.app.session).bodies.len();
        if picked.is_empty() {
            assert!(targets.is_empty(), "All stores no targets");
            assert_eq!(bodies, 1, "the swept square joins both slabs");
        } else {
            assert_eq!(targets, picked, "the picked bodies");
            assert_eq!(bodies, 2, "the slab that was not picked stays apart");
        }
    }
}

#[test]
fn a_sweep_from_the_dialog_can_make_a_new_component_and_reopens_on_it() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    let mut h = Harness::new();
    let sketch = setup(&mut h);
    h.step(&json!({"call":"ui.start","params":{"command":"solid.sweep"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::SketchCurve { id: "up".into(), sketch: None }];
    let Kind::Sweep { operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = NEW_COMPONENT;
    d.op_auto.manual = true;
    d.extra.insert("component_name".into(), json!(" Rod "));
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let component = h.app.session.doc.find_component("Rod").unwrap();
    let feature = h.app.session.doc.features.last().unwrap();
    assert!(matches!(feature.kind, FeatureKind::Sweep { .. }));
    assert_eq!(feature.component, component);
    assert_eq!(h.app.session.active_component, 0);
    let name = feature.name.clone();

    // Edited again, the window opens on New Component with the component's name.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Sweep { operation: NEW_COMPONENT, .. }), "{:?}", d.kind);
    assert_eq!(d.extra.get("component_name").and_then(serde_json::Value::as_str), Some("Rod"));
}

#[test]
fn a_box_from_the_dialog_can_make_a_new_component_and_coil_offers_it() {
    use crate::dialogs_new_component::{NEW_COMPONENT, primitive_offers};
    assert!(
        ["solid.box", "solid.cylinder", "solid.sphere", "solid.torus", "solid.cone", "solid.wedge", "solid.coil"].into_iter().all(primitive_offers)
    );
    let mut h = Harness::new();
    h.step(&json!({"call":"ui.start","params":{"command":"solid.box"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Primitive { operation, fields, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = NEW_COMPONENT;
    for (key, value) in fields.iter_mut() {
        if matches!(*key, "length" | "width" | "height") {
            *value = "10".into();
        }
    }
    d.op_auto.manual = true;
    d.extra.insert("component_name".into(), json!(" Block "));
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let component = h.app.session.doc.find_component("Block").unwrap();
    let feature = h.app.session.doc.features.last().unwrap();
    assert!(matches!(feature.kind, FeatureKind::Box { .. }));
    assert_eq!(feature.component, component);
    let name = feature.name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Primitive { operation: NEW_COMPONENT, .. }), "{:?}", d.kind);
    assert_eq!(d.extra.get("component_name").and_then(serde_json::Value::as_str), Some("Block"));
}

#[test]
fn a_pipe_thicken_and_boundary_fill_reopen_on_new_component_and_keep_it_on_ok() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    use crate::dialogs_surface::Surf;
    let mut h = Harness::new();
    let s = &mut h.app.session;
    let mut run = |command: &str, params: serde_json::Value| s.execute(command, &params).unwrap();
    // A pipe along a path, a thickened sheet and a boundary fill of two boxes, each in a component.
    run("sketch.create", json!({"plane": "XY", "name": "Path"}));
    run("sketch.options", json!({"sketch_3d": true}));
    let curve = run("sketch.line3d", json!({"points": [[2, 2, 0], [2, 2, 20]]}))["curves"][0].as_str().unwrap().to_string();
    run("sketch.finish", json!({}));
    run(
        "solid.pipe",
        json!({"path_sketch": "Path", "path": [curve], "diameter": 4, "name": "Tube", "operation": "new_component", "component_name": "Tube part"}),
    );
    run("sketch.create", json!({"plane": "XY", "name": "S"}));
    run("sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]}));
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    run(
        "surface.thicken",
        json!({"bodies": ["Sheet"], "thickness": 2, "name": "Slab", "body_name": "Slab", "operation": "new_component", "component_name": "Slab part"}),
    );
    run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"}));
    run("solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"}));
    run(
        "solid.boundary_fill",
        json!({"tools": ["A", "B"], "cells": [[15, 10, 10]], "name": "Lens", "body_name": "Lens", "operation": "new_component", "component_name": "Lens part"}),
    );
    for (feature, name) in [("Tube", "Tube part"), ("Slab", "Slab part"), ("Lens", "Lens part")] {
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": feature}})).unwrap();
        h.frames(8);
        let d = h.app.dialog.as_ref().unwrap();
        let chosen = match &d.kind {
            Kind::Pipe { operation, .. } | Kind::BoundaryFill { operation, .. } | Kind::Surface(Surf::Thicken { operation, .. }) => *operation,
            other => panic!("{feature}: {other:?}"),
        };
        assert_eq!(chosen, NEW_COMPONENT, "{feature}");
        assert_eq!(d.extra.get("component_name").and_then(serde_json::Value::as_str), Some(name), "{feature}");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{feature}: {:?}", h.app.session.log);
        let component = h.app.session.doc.find_component(name).unwrap();
        let f = h.app.session.doc.find_feature(feature).unwrap();
        assert_eq!(f.component, component, "{feature} stays in its component after OK");
        assert_eq!(h.app.session.doc.component_started_by(f.id), Some(component), "{feature}");
    }
}

#[test]
fn a_thicken_edited_from_new_component_back_to_new_body_leaves_its_component() {
    use crate::dialogs_surface::Surf;
    let mut h = Harness::new();
    let s = &mut h.app.session;
    let mut run = |command: &str, params: serde_json::Value| s.execute(command, &params).unwrap();
    run("sketch.create", json!({"plane": "XY", "name": "S"}));
    run("sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]}));
    run("sketch.finish", json!({}));
    run("surface.extrude", json!({"sketch": "S", "curves": ["l1"], "distance": 10, "body_name": "Sheet"}));
    run(
        "surface.thicken",
        json!({"bodies": ["Sheet"], "thickness": 2, "name": "Slab", "body_name": "Slab", "operation": "new_component", "component_name": "Slab part"}),
    );
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Slab"}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Surface(Surf::Thicken { operation, .. }) = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = 0;
    d.op_auto.manual = true;
    h.frames(2);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let f = h.app.session.doc.find_feature("Slab").unwrap();
    assert_eq!(f.component, 0, "back in the parent component");
    assert_eq!(h.app.session.doc.component_started_by(f.id), None);
}

#[test]
fn a_coil_from_the_dialog_can_make_a_new_component_and_reopens_on_it() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    let mut h = Harness::new();
    h.step(&json!({"call":"ui.start","params":{"command":"solid.coil"}})).unwrap();
    h.frames(3);
    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Primitive { cmd: "solid.coil", operation, .. } = &mut d.kind else { panic!("{:?}", d.kind) };
    *operation = NEW_COMPONENT;
    d.op_auto.manual = true;
    d.extra.insert("component_name".into(), json!(" Spring "));
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let component = h.app.session.doc.find_component("Spring").unwrap();
    let feature = h.app.session.doc.features.last().unwrap();
    assert!(matches!(feature.kind, FeatureKind::Coil { .. }), "{:?}", feature.kind);
    assert_eq!(feature.component, component);
    let name = feature.name.clone();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.kind, Kind::Primitive { cmd: "solid.coil", operation: NEW_COMPONENT, .. }), "{:?}", d.kind);
    assert_eq!(d.extra.get("component_name").and_then(serde_json::Value::as_str), Some("Spring"));
}

/// Editing a Box that started a component, after that component was moved (#33755): the window
/// opens on New Component, so OK keeps the Box there, also with nothing changed.
#[test]
fn a_box_in_a_moved_component_is_edited_and_stays_in_its_component() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    // How the component was displaced, and where the history and the active component were.
    for (jointed, rolled_back, from_browser) in
        [(false, false, false), (true, false, false), (true, true, false), (true, false, true), (true, true, true)]
    {
        let case = format!("jointed {jointed}, rolled back {rolled_back}, from the Browser {from_browser}");
        let mut h = Harness::new();
        let s = &mut h.app.session;
        let mut run = |command: &str, params: serde_json::Value| s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        run("solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [0, 0, 0], "new_component": true, "name": "First"}));
        let made = run("solid.box", json!({"length": 20, "width": 20, "height": 5, "corner": [40, 0, 0], "new_component": true, "name": "Second"}));
        let component = made["component"].as_u64().unwrap();
        let first = s.doc.occurrence_of(s.doc.find_feature("First").unwrap().component).unwrap().id;
        let occurrence = s.doc.occurrence_of(component).unwrap().id;
        let mut run = |command: &str, params: serde_json::Value| s.execute(command, &params).unwrap_or_else(|e| panic!("{case}: {command}: {e}"));
        run("occurrence.move", json!({"occurrence": occurrence, "translate": ["50 mm", "0 mm", "0 mm"]}));
        run("component.capture_position", json!({}));
        if jointed {
            run(
                "joint.create",
                json!({"type": "rigid", "a": {"occurrence": first, "point": [20, 10, 0]}, "b": {"occurrence": occurrence, "point": [40, 10, 0]}}),
            );
        }
        if rolled_back {
            run("timeline.roll_to", json!({"position": 1}));
        }
        let id = h.app.session.doc.find_feature("Second").unwrap().id;
        if from_browser {
            h.app.edit_feature_in(id, Some((component, &[occurrence])));
        } else {
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Second"}})).unwrap();
        }
        h.frames(8);
        let d = h.app.dialog.as_ref().unwrap_or_else(|| panic!("{case}: no window: {:?}", h.app.session.log));
        assert!(matches!(d.kind, Kind::Primitive { operation: NEW_COMPONENT, .. }), "{case}: {:?}", d.kind);
        let sent = crate::dialogs::apply_commands(&h.app, d).unwrap();
        assert_eq!(sent[0].1["params"]["operation"], "new_component", "{case}");
        assert!(sent[0].1["params"].get("new_component").is_none(), "{case}: {sent:?}");
        h.step(&json!({"widget": "OK"})).unwrap();
        h.frames(8);
        assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.session.log);
        assert_eq!(h.app.session.doc.component_started_by(id), Some(component), "{case}");

        // New Body would take the Box out: refused, and the window says how to keep it there.
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Second"}})).unwrap();
        h.frames(8);
        let d = h.app.dialog.as_mut().unwrap();
        let Kind::Primitive { operation, .. } = &mut d.kind else { panic!("{case}: {:?}", d.kind) };
        *operation = 0;
        d.op_auto.manual = true;
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        // The window shows OK's refusal or the preview's; both come from a worker.
        let shown = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone().or_else(|| h.app.preview.error.clone()));
        for _ in 0..500 {
            h.frames(1);
            if h.app.applying.is_none() && shown(&h).is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let error =
            shown(&h).unwrap_or_else(|| panic!("{case}: no refusal, window {:?}, {:?}", h.app.dialog.as_ref().map(|d| &d.kind), h.app.session.log));
        assert!(error.contains("choose New Component as the Operation"), "{case}: {error}");
        assert_eq!(h.app.session.doc.component_started_by(id), Some(component), "{case}");
    }
}

/// A sweep made without picking profiles, from a square with a round hole, keeps that default
/// as a rule (`drawn_material_filled`) that follows the sketch (#33362): an unchanged edit keeps it, and
/// boxing the region it already has saves that pick instead.
#[test]
fn a_sweep_edit_keeps_the_default_profile_rule_until_a_profile_is_picked() {
    use solidcraft_engine::doc::ProfileSel;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Q"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-5,-5],[5,-5],[5,5],[-5,5]],"closed":true})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let q = h.app.session.doc.find_feature("Q").unwrap().id;
    h.app.run("sketch.create", json!({"plane":"XZ","name":"P"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[0,-40]],"ids":["up"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.sweep", json!({"sketch":"Q","path_sketch":"P","path":["up"],"operation":"new","name":"Swept"})).unwrap();
    let profiles = |h: &Harness| match &h.app.session.doc.find_feature("Swept").unwrap().kind {
        FeatureKind::Sweep { profiles, .. } => profiles.clone(),
        k => panic!("{k:?}"),
    };
    assert_eq!(profiles(&h), ProfileSel::DrawnMaterialFilled);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Swept"}})).unwrap();
    h.frames(8);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["profiles"], json!({"type": "drawn_material_filled"}), "{:?}", commands[0]);
    let plate = h.app.session.model.state().sketch(q).unwrap().profiles.iter().position(|p| !p.region.holes.is_empty()).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 0;
    d.take_box(&h.app.session, vec![Sel::Profile { sketch: q, index: plate }], true);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(commands[0].1["params"]["profiles"].is_array(), "{:?}", commands[0]);
}
