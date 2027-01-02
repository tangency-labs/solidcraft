//! The Move window's main value: the one the canvas box shows and the keyboard types into.
//! It follows the move type, because each type uses a different value.
use cad_geom::det::DetMath;
use serde_json::json;
use solidcraft_engine::PickMode;

use super::*;
use crate::Services;
use crate::dialogs::Dialog;

fn move_dialog(mode: usize) -> Dialog {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.start("solid.move");
    let mut d = app.dialog.clone().unwrap();
    d.kind = kind(mode, &app.session.doc);
    d.inputs = inputs(mode);
    if let Some(inp) = d.inputs.first_mut() {
        inp.items = vec![Sel::Body { name: "Body1".into() }];
    }
    d
}

/// The transform of solid.move parameters that move bodies.
fn transform(app: &SolveApp, p: &Value) -> Result<Mat, String> {
    super::transform(app, &move_dialog(FREE), p)
}

#[test]
fn move_from_pivot_uses_the_shown_point_and_replaces_the_destination() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":15,"height":10,"corner":[60,0,0]})).unwrap();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![body("Body1")];
    if let Kind::Move { y, rz, .. } = &mut d.kind {
        *y = "12 mm".into();
        *rz = "90 deg".into();
    }
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:action:move_from_pivot"}})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    assert_eq!(items(&d, 0), [body("Body1")]);
    assert_eq!(d.active, 2);
    let centre = Vec3::new(20.0, 15.0, 10.0);
    let shown = Vec3::new(20.0, 27.0, 10.0);
    assert_eq!(sel_point(&h.app, &d, items(&d, 1).first()), Some(shown));
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    let preview = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    let before = transform(&h.app, &preview[0].1).unwrap();
    assert!((apply_point(&before, centre) - shown).len() < 1e-8);
    let target = Vec3::new(60.0, 0.0, 0.0);
    for point in [Vec3::new(70.0, 0.0, 0.0), target] {
        d.inputs[2].toggle(vec![Sel::Vertex { body: "Body2".into(), point }]);
    }
    let delta = made(&h.app, &d).unwrap();
    assert_eq!(apply_point(&delta, Vec3::ZERO), Vec3::new(40.0, -27.0, -10.0));
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "solid.move");
    let after = transform(&h.app, &cmds[0].1).unwrap();
    assert!((apply_point(&after, centre) - target).len() < 1e-8);
    assert!((apply_vector(&after, Vec3::X) - Vec3::Y).len() < 1e-8);
    h.app.dialog = Some(d);
    press_ok(&mut h);
    let bounds = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap();
    assert!((bounds(&h).center() - target).len() < 1e-8);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((bounds(&h).center() - centre).len() < 1e-8);
}

#[test]
fn move_from_pivot_guards_the_draft_and_does_not_carry_stale_picks() {
    let mut app = two_box_move();
    let mut d = app.dialog.take().unwrap();
    d.inputs[0].items = vec![body("Body1")];
    if let Kind::Move { x, .. } = &mut d.kind {
        *x = "gap".into();
    }
    assert!(start_from_pivot(&app, &mut d).is_err());
    assert!(matches!(&d.kind, Kind::Move { mode: FREE, x, .. } if x == "gap"));
    if let Kind::Move { x, .. } = &mut d.kind {
        *x = "8 mm".into();
    }
    switch_type(&app, &mut d, ROTATE);
    switch_type(&app, &mut d, FREE);
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(30.0, 40.0, 50.0) }];
    start_from_pivot(&app, &mut d).unwrap();
    assert_eq!(sel_point(&app, &d, items(&d, 1).first()), Some(Vec3::new(30.0, 40.0, 50.0)));
    d.inputs[2].items = vec![Sel::Vertex { body: "Gone".into(), point: Vec3::ZERO }];
    assert!(commands(&app, &d).is_err());
    d.inputs[2].items = vec![Sel::Vertex { body: "Body2".into(), point: Vec3::new(100.0, 0.0, 0.0) }];
    assert!(commands(&app, &d).is_ok());
    d.inputs[0].items = vec![body("Body2")];
    assert!(commands(&app, &d).is_err());
}

#[test]
fn cancelling_a_move_from_the_pivot_discards_the_whole_preview() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, ROTATE);
    switch_type(&h.app, &mut d, FREE);
    start_from_pivot(&h.app, &mut d).unwrap();
    assert_eq!(sel_point(&h.app, &d, items(&d, 1).first()), Some(Vec3::new(20.0, 15.0, 5.0)));
    h.app.dialog = Some(d);
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let centre = h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap().center();
    assert!((centre - Vec3::new(10.0, 15.0, 5.0)).len() < 1e-8);
}

#[test]
fn edge_directions_fill_rotate_once_and_keep_the_axis_and_pivot() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 4, "height": 2})).unwrap();
    let pivot = Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 0.0, 0.0) };
    let axis = Sel::Axis { name: "Z".into(), feature: None };
    let mut d = rotate_dialog(&mut h, vec![body("Body1")], axis, Some(pivot), None, "12 deg");
    let world = crate::open_meshing::session_world(&h.app.session);
    let b = &world.body("Body1").unwrap().body;
    let edge = |along: Vec3| {
        (0..b.edge_count())
            .find_map(|index| {
                let (point, dir) = solidcraft_kernel::datum::edge_line(b, index).ok()?;
                (dir == along || dir == -along).then(|| Sel::Edge { body: "Body1".into(), index, point })
            })
            .unwrap()
    };
    begin_directions(&h.app, &mut d);
    d.pick(&h.app.session, edge(Vec3::X));
    assert_eq!(d.active, 4);
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    d.pick(&h.app.session, edge(Vec3::Z));
    assert_eq!(fill_direction_angle(&h.app, &mut d), Err(tr!("move.direction_parallel")));
    assert!(commands(&h.app, &d).is_err());
    assert_eq!(crate::dialogs::preview_commands(&h.app, &d).unwrap()[0].1["angle"], "12 deg");
    d.pick(&h.app.session, edge(Vec3::Y));
    fill_direction_angle(&h.app, &mut d).unwrap();
    let first = direction_angle(&h.app, &d).unwrap();
    assert!((first.to_degrees().abs() - 90.0).abs() < 1e-9);
    d.extra.insert(TURN_REVERSE.into(), json!(true));
    fill_direction_angle(&h.app, &mut d).unwrap();
    assert_eq!(params(&h.app, &d).unwrap()["angle"], saved_deg(-first));
    // The box's edge orientations determine which target sense gives a positive quarter turn.
    d.extra.insert(TURN_REVERSE.into(), json!(first < 0.0));
    fill_direction_angle(&h.app, &mut d).unwrap();
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["angle"], "90 deg");
    assert_eq!(p["origin"], json!(["10 mm", "0 mm", "0 mm"]));
    assert_eq!(p["axis"], json!([0.0, 0.0, 1.0]));
    let mut corrected = d.clone();
    if let Kind::Move { angle, .. } = &mut corrected.kind {
        *angle = "37 deg".into();
    }
    fill_direction_angle(&h.app, &mut corrected).unwrap();
    assert_eq!(commands(&h.app, &corrected).unwrap()[0].1["angle"], "37 deg");
    let mut switched = corrected.clone();
    switch_type(&h.app, &mut switched, TRANSLATE);
    assert_eq!(commands(&h.app, &switched).unwrap()[0].1["angle"], "37 deg");
    clear_directions(&mut corrected);
    assert_eq!(corrected.inputs.len(), 3);
    assert_eq!(params(&h.app, &corrected).unwrap()["angle"], "37 deg");
    let mut stale = d.clone();
    stale.inputs[4].items.clear();
    assert!(commands(&h.app, &stale).is_err());
    switch_type(&h.app, &mut stale, TRANSLATE);
    assert!(chain(&stale).is_none());
    apply_rotate(&mut h, &d);
    let bounds = h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap();
    near(bounds.min, Vec3::new(6.0, -10.0, 0.0));
    near(bounds.max, Vec3::new(10.0, 0.0, 2.0));
    assert!(commands(&h.app, &d).is_err(), "the model has changed");
    assert_eq!(crate::dialogs::preview_commands(&h.app, &d).unwrap()[0].1["angle"], "90 deg");

    // Keep an earlier translation, but never fold the stale turn into it.
    let prior = rigid(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
    d.extra.insert("chain".into(), json!(prior));
    switch_type(&h.app, &mut d, TRANSLATE);
    assert_eq!(chain(&d), Some(prior));
    let cmds = commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["translate"], json!(["5 mm", "0 mm", "0 mm"]));
    assert!(cmds[0].1.get("angle").is_none());
}

#[test]
fn the_main_value_follows_the_move_type() {
    for mode in [FREE, TRANSLATE, POINT_TO_POSITION] {
        let mut d = move_dialog(mode);
        let got = d.primary().map(|p| (p.0, p.1));
        assert_eq!(got, Some(("X", ValueKind::Length)), "{} types a distance", TYPES[mode]);
    }

    let mut d = move_dialog(ROTATE);
    let got = d.primary().map(|p| (p.0, p.1));
    assert_eq!(got, Some(("Angle", ValueKind::Angle)), "Rotate types an angle, not an X distance");

    let mut d = move_dialog(POINT_TO_POINT);
    assert!(d.primary().is_none(), "Point to Point is two picks with nothing to type");
}

#[test]
fn the_main_value_writes_through_to_the_command() {
    let mut d = move_dialog(ROTATE);
    if let Some((_, _, value)) = d.primary() {
        *value = "90 deg".into();
    }
    let Kind::Move { angle, .. } = &d.kind else { panic!("not a move") };
    assert_eq!(angle, "90 deg", "the box edits the angle itself, not a copy of it");

    let mut d = move_dialog(TRANSLATE);
    if let Some((_, _, value)) = d.primary() {
        *value = "30 mm".into();
    }
    let Kind::Move { x, y, z, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("30 mm", "0 mm", "0 mm"), "the box edits X alone");
}

/// Another component's origin is a To point, where that component stands (#32392).
#[test]
fn point_to_point_goes_onto_another_components_origin() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "A", "grounded": false})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "A:1", "translate": [30, 20, 10]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
    let placed = h.app.session.doc.occurrences.iter().map(|o| o.id).next().unwrap();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.inputs[1].items = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::ZERO }];
    d.inputs[2].items = vec![Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[placed], "O"), feature: None }];
    let d = h.app.dialog.clone().unwrap();
    let p = params(&h.app, &d).unwrap();
    let translate: [String; 3] = serde_json::from_value(p["translate"].clone()).unwrap();
    assert_eq!(Vec3::from(translate.map(|distance| len(&h.app, &distance).unwrap())), Vec3::new(30.0, 20.0, 10.0), "{p}");
}

/// The issue's own steps: a component goes onto another component's origin, from a corner of its
/// body or from its own origin after a move already made in the window (#32392).
#[test]
fn a_component_moves_onto_another_components_origin() {
    for own_origin_after_a_move in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "A", "grounded": false})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": "A:1", "translate": [30, 20, 10]})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("component.create", json!({"name": "B", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Moved"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let ids: Vec<u64> = h.app.session.doc.occurrences.iter().map(|o| o.id).collect();
        let (a, b) = (ids[0], ids[1]);
        let low = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).body("Moved").unwrap().mesh().bounds().min;
        let start = low(&h);
        h.app.start("solid.move");
        let mut d = h.app.dialog.clone().unwrap();
        d.kind = kind(TRANSLATE, &h.app.session.doc);
        d.inputs = inputs(TRANSLATE);
        d.inputs[0].items = vec![Sel::Occurrence { path: vec![b] }];
        if own_origin_after_a_move && let Kind::Move { x, .. } = &mut d.kind {
            *x = "10 mm".into();
        }
        switch_type(&h.app, &mut d, POINT_TO_POINT);
        let origin = |id| Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[id], "O"), feature: None };
        d.inputs[1].items = vec![if own_origin_after_a_move { origin(b) } else { Sel::Vertex { body: "Moved".into(), point: start } }];
        d.inputs[2].items = vec![origin(a)];
        for (cmd, p) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
            h.app.run(&cmd, p).unwrap();
        }
        let end = low(&h);
        // From its own origin the box keeps where it stands about that origin.
        let want = if own_origin_after_a_move { Vec3::new(30.0, 20.0, 10.0) + start } else { Vec3::new(30.0, 20.0, 10.0) };
        assert!((end - want).length() < 1e-6, "{own_origin_after_a_move}: {end:?} against {want:?}");
    }
}

#[test]
fn editing_a_move_in_a_turned_component_keeps_world_distances() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("parameters.add", json!({"name": "travel", "expression": "4 mm"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg", "translate": [50, 10, 20]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let moved = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["0 mm", "-travel", "0 mm"]})).unwrap()["feature"].as_u64().unwrap();
    let bounds = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds();
    let before = bounds(&h);
    let mut d = crate::dialogs::for_feature(&h.app, moved, None).unwrap();
    let Kind::Move { x, y, z, .. } = &d.kind else { panic!("not a move") };
    let displayed = Vec3::new(len(&h.app, x).unwrap(), len(&h.app, y).unwrap(), len(&h.app, z).unwrap());
    assert!((displayed - Vec3::new(0.0, -4.0, 0.0)).len() < 1e-6, "{displayed:?}");
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = bounds(&h);
    assert!((after.min - before.min).len() < 1e-6 && (after.max - before.max).len() < 1e-6, "accepting the unchanged dialog must not move the body");
    h.app.run("parameters.change", json!({"name": "travel", "expression": "8 mm"})).unwrap();
    assert!((bounds(&h).min - before.min - Vec3::new(0.0, -4.0, 0.0)).len() < 1e-6);
    if let Kind::Move { y, .. } = &mut d.kind {
        *y = "-12 mm".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    assert!((bounds(&h).min - before.min - Vec3::new(0.0, -8.0, 0.0)).len() < 1e-6, "edited distances follow world axes too");
}

/// #6822: Rotate must offer a draggable handle after the body and axis are picked.
#[test]
fn rotate_handle_updates_the_angle_without_moving_the_camera() {
    let mut h = crate::scenario::Harness::new();
    h.app.preferences.navigation.nav = "openscad".into();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    h.app.cam.distance = 180.0;
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(ROTATE, &h.app.session.doc);
        d.inputs = inputs(ROTATE);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    }
    h.frames(5);
    let before = serde_json::to_value(&*h.app.session.doc).unwrap();
    let camera = h.app.cam;
    let start = h.at(&json!({"handle": "move_rotate"})).unwrap();
    let centre = h.at(&json!({"world": [0, 0, 5]})).unwrap();
    // A quarter turn clockwise in the top view is -90 degrees about +Z.
    let end = [centre[0] - (start[1] - centre[1]), centre[1] + (start[0] - centre[0])];
    h.step(&json!({"drag": [start, end], "steps": 12})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let p = params(&h.app, d).unwrap();
    assert_eq!(p["angle"], "-90 deg");
    assert_eq!(p["axis"], json!([0.0, 0.0, 1.0]));
    assert_eq!(h.app.cam, camera, "the handle owns the drag");
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before, "a preview does not commit the move");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    let bounds = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    assert!((bounds.min - Vec3::new(0.0, -20.0, 0.0)).len() < 1e-6, "{bounds:?}");
    assert!((bounds.max - Vec3::new(30.0, 0.0, 10.0)).len() < 1e-6, "{bounds:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before);
}

/// #15113: close up, the pivot can lie far outside the view. The arrows show in the view then, drag
/// the body as they do at the pivot, and go back to the pivot once it shows.
#[test]
fn move_handles_stay_in_the_view_when_the_pivot_is_outside_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 100, "width": 100, "height": 20})).unwrap();
    h.step(&json!({"call": "ui.view", "params": {"view": "iso"}})).unwrap();
    h.app.start("solid.move");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    h.frames(5);
    let shown = |h: &crate::scenario::Harness| {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let d = h.app.dialog.as_ref().unwrap();
        (triad(&h.app, d).unwrap(), handles(&h.app, d, &proj).unwrap(), proj)
    };
    let (pivot, drawn, _) = shown(&h);
    assert_eq!(pivot.center, drawn.center, "the pivot shows, so the handles are on it");
    assert!(drawn.rotate);
    for fov in [0.0, 0.8] {
        // A corner of the box from 6 mm away.
        h.app.cam.target = Vec3::new(100.0, 0.0, 20.0);
        h.app.cam.distance = 6.0;
        h.app.cam.fov = fov;
        h.frames(5);
        let camera = h.app.cam;
        let (pivot, drawn, proj) = shown(&h);
        assert!(proj.to_screen(pivot.center).is_none_or(|p| !proj.rect.contains(p)), "the pivot is out of the view");
        let free = h.app.viewport.layout.as_ref().unwrap().drawable;
        let region = gizmo::handles_region(&proj, &drawn).unwrap();
        assert!(free.expand(gizmo::HIT_TOLERANCE + 1.0).contains_rect(region), "{region:?} in {free:?}");
        assert!(!drawn.rotate, "a ring would turn about a point that can't be seen");
        let start = h.at(&json!({"handle": "move_x"})).unwrap();
        let before = drawn.center;
        let far = proj.to_screen(before + Vec3::X * 0.5).unwrap() - proj.to_screen(before).unwrap();
        let end = [start[0] + f64::from(far.x), start[1] + f64::from(far.y)];
        h.step(&json!({"drag": [start, end], "steps": 12})).unwrap();
        let p = params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let moved = (triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().center - pivot.center).x;
        assert!((moved - 0.5).abs() < 0.11, "{moved} {p}");
        assert_eq!(h.app.cam, camera, "the handle owns the drag");
        assert!(!h.app.dialog.as_ref().unwrap().extra.contains_key("drag0_handles"));
    }
}

/// Rotate about a picked body edge keeps the edge (#17974): the command gets it as `about`, the
/// Move saves it, and a move dragged before the turn takes the turn with the edge.
#[test]
fn rotate_about_a_picked_edge_keeps_the_edge() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let Some(edge @ Sel::Edge { .. }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(40.0, 15.0, 10.0)) else { panic!("the top right edge") };
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(ROTATE, &h.app.session.doc);
        d.inputs = inputs(ROTATE);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![edge];
        if let Kind::Move { angle, .. } = &mut d.kind {
            *angle = "10 deg".into();
        }
    }
    let p = params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(p["about"]["body"], "Body1", "{p}");
    h.frames(5);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let saved = serde_json::to_value(&h.app.session.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["rotate_about"]["type"], "edge", "{saved}");
    let turned = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    // A move along X dragged before the turn: the turn follows the edge, so the box is the
    // turned box moved along X, not one swung about where the edge was.
    h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [20, 0, 0]})).unwrap();
    let last = h.app.session.doc.features.last().unwrap().name.clone();
    h.app.run("timeline.reorder", json!({"feature": last, "position": 1})).unwrap();
    h.settle();
    let b = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    assert!((b.min - (turned.min + Vec3::new(20.0, 0.0, 0.0))).len() < 1e-6, "{b:?} vs {turned:?}");
    assert!((b.max - (turned.max + Vec3::new(20.0, 0.0, 0.0))).len() < 1e-6, "{b:?} vs {turned:?}");
}

#[test]
fn rotate_handle_follows_an_offset_axis_and_preserves_full_turns() {
    for (direction, initial, expected, free) in [(Vec3::new(1.0, 1.0, 1.0), "720 deg", 755.0, false), (-Vec3::Z, "", 37.3, true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
        let origin = Vec3::new(5.0, 7.0, 9.0);
        let end = origin + direction;
        h.app
            .run(
                "construct.axis.two_points",
                json!({"a": {"point": [origin.x, origin.y, origin.z]}, "b": {"point": [end.x, end.y, end.z]}, "name": "TurnAxis"}),
            )
            .unwrap();
        h.app.cam = h.app.cam.looking_from(direction);
        h.app.cam.distance = 180.0;
        h.app.start("solid.move");
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.kind = kind(ROTATE, &h.app.session.doc);
            d.inputs = inputs(ROTATE);
            d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        }
        h.frames(3);
        assert!(crate::scenario::handle_at("move_rotate").is_none(), "an axis must be selected first");
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[1].items = vec![Sel::Axis { name: "TurnAxis".into(), feature: None }];
            if let Kind::Move { angle, .. } = &mut d.kind {
                *angle = initial.into();
            }
        }
        h.frames(3);
        let before = serde_json::to_value(&*h.app.session.doc).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let (centre, axis) = rotation_axis(&h.app, d).unwrap();
        assert!((centre - origin).cross(direction).len() < 1e-9);
        assert!((axis - direction.normalized().unwrap()).len() < 1e-9);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let radius = crate::gizmo::ring_radius(&proj, centre).unwrap();
        let e1 = axis.any_perp();
        let e2 = axis.cross(e1);
        let th = 37.3_f64.to_radians();
        let target = centre + (e1 * th.det_cos() + e2 * th.det_sin()) * radius;
        h.step(&json!({"drag": [{"handle": "move_rotate"}, {"world": [target.x, target.y, target.z]}], "ctrl": free, "steps": 12})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let p = params(&h.app, d).unwrap();
        let actual = ang(&h.app, p["angle"].as_str().unwrap()).unwrap();
        assert!((actual.to_degrees() - expected).abs() < 0.11, "{p}");
        let pivot: [String; 3] = serde_json::from_value(p["origin"].clone()).unwrap();
        let pivot = pivot.map(|v| len(&h.app, &v).unwrap());
        let pivot = Vec3::new(pivot[0], pivot[1], pivot[2]);
        let moved_origin = gizmo::apply(&gizmo::rotation(axis, actual), origin - pivot) + pivot;
        assert!((moved_origin - origin).len() < 1e-5, "the selected axis stays fixed");
        h.step(&json!({"widget": "Cancel"})).unwrap();
        assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before);
    }
}

/// Free Move and Translate carry the triad. The other modes still need a place for their value
/// box before enough geometry is picked to draw a handle.
#[test]
fn every_move_type_has_somewhere_to_put_its_value_box() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let app = SolveApp::new(s, Services::default());
    for mode in [FREE, TRANSLATE, ROTATE, POINT_TO_POINT, POINT_TO_POSITION] {
        let d = move_dialog(mode);
        let has_triad = triad(&app, &d).is_some();
        assert_eq!(has_triad, matches!(mode, FREE | TRANSLATE), "{} triad", TYPES[mode]);
        let at = triad(&app, &d).map(|t| t.center).or_else(|| crate::canvas::anchor(&app, &d).map(|(base, _)| base));
        assert!(at.is_some(), "{} has nowhere to put its value box", TYPES[mode]);
    }
}

/// Point to Point takes the origin point as From or To (#3696): a click on the origin dot picks
/// it, and the body moves from its corner onto the origin.
#[test]
fn point_to_point_takes_the_origin_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.set_origin_shown(true);
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["30 mm", "20 mm", "0 mm"]})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    let hi = h.app.session.model.state().body("Body1").unwrap().mesh().bounds().max;
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
        d.inputs = inputs(POINT_TO_POINT);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.active = 1;
    }
    let corner = h.call("ui.at", json!({ "world": [hi.x, hi.y, hi.z] }))["result"].clone();
    h.step(&json!({ "click": corner })).unwrap();
    h.app.dialog.as_mut().unwrap().active = 2;
    let origin = h.call("ui.at", json!({ "world": [0, 0, 0] }))["result"].clone();
    h.step(&json!({ "click": origin })).unwrap();
    let d = h.app.dialog.clone().unwrap();
    assert_eq!(d.inputs[2].items, vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }], "the origin is the To point");
    let p = params(&h.app, &d).unwrap();
    let translate: [String; 3] = serde_json::from_value(p["translate"].clone()).unwrap();
    assert_eq!(Vec3::from(translate.map(|distance| len(&h.app, &distance).unwrap())), -hi, "the corner goes onto the origin");
}

#[test]
fn point_placement_picks_planar_spatial_and_construction_points() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "offset": 3})).unwrap();
    h.app.run("sketch.point", json!({"point": [42.123456789, 7], "id": "target"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
    h.app.run("sketch.point3d", json!({"point": [55, 18, 12]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("construct.point.vertex", json!({"point": {"point": [32, 25, 8]}, "name": "Datum"})).unwrap();
    h.call("ui.set", json!({"showSketches": true}));
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.camera", json!({"target": [25, 12, 0], "distance": 130}));
    h.settle();

    let planar = [42.123456789, 7.0, 3.0];
    let spatial = [55.0, 18.0, 12.0];
    let datum = [32.0, 25.0, 8.0];
    for (mode, from, to, expected) in [
        (POINT_TO_POINT, [0.0, 0.0, 10.0], Some(planar), [planar[0], 7.0, -7.0]),
        (POINT_TO_POINT, planar, Some(spatial), [55.0 - planar[0], 11.0, 9.0]),
        (POINT_TO_POINT, spatial, Some(datum), [-23.0, 7.0, -4.0]),
        (POINT_TO_POSITION, datum, None, [-32.0, -25.0, -8.0]),
        (POINT_TO_POSITION, spatial, None, [-55.0, -18.0, -12.0]),
    ] {
        h.app.start("solid.move");
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.kind = kind(mode, &h.app.session.doc);
            d.inputs = inputs(mode);
            d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
            d.active = 1;
        }
        h.step(&json!({"click": {"world": from}})).unwrap();
        if let Some(to) = to {
            h.app.dialog.as_mut().unwrap().active = 2;
            h.step(&json!({"click": {"world": to}})).unwrap();
        }
        let d = h.app.dialog.as_ref().unwrap();
        let p = params(&h.app, d).unwrap();
        let translate: [String; 3] = serde_json::from_value(p["translate"].clone()).unwrap();
        let translate = translate.map(|distance| len(&h.app, &distance).unwrap());
        assert!(Vec3::from(translate).dist(Vec3::from(expected)) < 1e-9, "{p}");
        h.step(&json!({"widget": "Cancel"})).unwrap();
    }
}

/// #4776: the box shows the value of the handle dragged: the distance along the Y arrow after
/// dragging it, the angle of a ring after turning it; typing then edits that value.
#[test]
fn the_box_shows_the_dragged_axis() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let mut d = move_dialog(FREE);
    let g = |handle, change| crate::gizmo::Drag { handle, change, started: true, done: true };
    drag(
        &app,
        &mut d,
        g(crate::gizmo::Handle::Axis(1), Change::Translate(Vec3::new(0.0, 5.0, 0.0))),
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let (label, kind, value) = d.primary().unwrap();
    assert_eq!((label, kind, value.as_str()), ("Y", ValueKind::Length, "5 mm"));
    *value = "7 mm".into();
    let Kind::Move { x, y, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str()), ("0 mm", "7 mm"), "typing edits Y");
    drag(&app, &mut d, g(crate::gizmo::Handle::Ring(2), Change::Rotate { axis: 2, angle: 0.5 }), solidcraft_engine::view::GridDrawContext::default());
    assert_eq!(d.primary().map(|p| (p.0, p.1)), Some(("Z Angle", ValueKind::Angle)));
    // Translate has no rings: a ring index past its values leaves the box on a distance.
    let mut t = move_dialog(TRANSLATE);
    drag(
        &app,
        &mut t,
        g(crate::gizmo::Handle::Axis(2), Change::Translate(Vec3::new(0.0, 0.0, 3.0))),
        solidcraft_engine::view::GridDrawContext::default(),
    );
    assert_eq!(t.primary().map(|p| p.0), Some("Z"));
}

/// #4776: Tab in the box goes to the next value (X, Y, Z, then the angles in Free Move) and
/// Shift+Tab back, the keyboard staying in the box; Enter moves the body by what was typed.
#[test]
fn tab_in_the_box_goes_to_the_next_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.settle();
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Body1".into() }]})).unwrap();
    h.app.start("solid.move");
    h.frames(3);
    assert_eq!(h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0), Some("X"));
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0), Some("Y"));
    h.step(&json!({"key": "Tab"})).unwrap();
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0), Some("Y"), "Shift+Tab goes back");
    h.step(&json!({"text": "12"})).unwrap();
    h.frames(1);
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    let b = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    assert!((b.min.y - 12.0).abs() < 1e-6 && b.min.x.abs() < 1e-6, "moved along Y: {b:?}");
}

/// After a body is picked in the view (the form's X Distance has the keyboard), dragging the Y
/// arrow and typing straight away edits Y, not X: the release does not hand the keyboard back to
/// the form's first field.
#[test]
fn typing_after_an_arrow_drag_edits_the_dragged_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.start("solid.move");
    h.frames(2);
    let top = h.at(&json!({"world": [10, 10, 20]})).unwrap();
    h.step(&json!({"click": top})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.body_names(), ["Body1"]);
    let start = h.at(&json!({"handle": "move_y"})).unwrap();
    let end = h.at(&json!({"world": [10, 30, 10]})).unwrap();
    h.step(&json!({"drag": [start, end], "steps": 12})).unwrap();
    h.frames(3);
    assert_eq!(h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0), Some("Y"));
    h.step(&json!({"text": "12"})).unwrap();
    h.frames(1);
    let Some(Kind::Move { x, y, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str()), ("0 mm", "12"), "typing edits Y");
}

/// Move/Copy of sketch geometry has the same box: Tab steps X to Y, and dragging the Y arrow
/// shows Y, so typing then edits Y alone.
#[test]
fn sketch_move_box_follows_the_dragged_arrow_and_tab() {
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    let point = h.app.run("sketch.point", json!({"point": [10, 5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.point", json!({"point": [-30, -20]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    let label = |h: &mut crate::scenario::Harness| h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0);
    assert_eq!(label(&mut h), Some("X Distance"));
    h.step(&json!({"key": "Tab"})).unwrap();
    h.frames(2);
    assert_eq!(label(&mut h), Some("Y Distance"), "Tab steps from X to Y");
    h.step(&json!({"key": "Tab", "shift": true})).unwrap();
    h.frames(2);
    assert_eq!(label(&mut h), Some("X Distance"), "Shift+Tab goes back");

    let [ax, ay] = h.at(&json!({"handle": "move_y"})).unwrap();
    h.call("ui.drag", json!({"x0": ax, "y0": ay, "x1": ax, "y1": ay - 40.0, "steps": 8}));
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    let (label, kind, value) = d.primary().unwrap();
    assert_eq!((label, kind), ("Y Distance", ValueKind::Length), "the box shows the dragged Y arrow's value");
    *value = "7 mm".into();
    let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { x, y, .. }) = &d.kind else { panic!("not a sketch move") };
    assert_eq!((x.as_str(), y.as_str()), ("0 mm", "7 mm"), "typing edits Y alone");
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    let st = h.app.session.model.state();
    let p = st.sketch(sketch).unwrap().sketch.points.iter().find(|q| q.id == point).unwrap().pos;
    assert!((p.x - 10.0).abs() < 1e-6 && (p.y - 12.0).abs() < 1e-6, "moved along Y: {p:?}");
}

/// #2604: a sketch move's arrow writes the fixed snap step whole, though it has more decimals
/// than Length decimals and the lines on screen are far wider apart.
#[test]
fn a_sketch_moves_arrow_writes_a_fine_snap_step_whole() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    h.app.run("sketch.point", json!({"point": [10, 5]})).unwrap();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    h.app.cam.distance = 200.0;
    h.app.preferences.length_decimals = 2;
    let moved = |app: &SolveApp, by: f64| {
        let mut d = app.dialog.clone().unwrap();
        let arrow = crate::gizmo::Drag {
            handle: crate::gizmo::Handle::Axis(1),
            change: Change::Translate(Vec3::new(0.0, by, 0.0)),
            started: true,
            done: true,
        };
        let triad = crate::gizmo::Triad::world(Vec3::ZERO, true, true);
        crate::canvas::sketch_move_drag(app, &mut d, &triad, arrow, solidcraft_engine::view::GridDrawContext::default());
        let Kind::SketchModify(crate::sketch_modify_ui::Mod::Move { y, .. }) = &d.kind else { panic!("not a sketch move") };
        y.clone()
    };
    h.app.preferences.sketch_snap_step_mm = 0.025;
    assert_eq!(moved(&h.app, 0.025), "0.025 mm");
    h.app.preferences.sketch_snap_step_mm = 0.0;
    assert_eq!(moved(&h.app, 20.0), "20 mm");
}

/// #39149: the picked geometry brings up "Type a distance or an angle to move by" while the
/// distance is typed in the box in the view. In a low window the message takes the room X Distance
/// was in, and the form scrolls just enough to show it. Without a message it stays at its top.
#[test]
fn a_refusal_keeps_the_distance_typed_in_the_view_in_view() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1280, "height": 720}));
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    let point = h.app.run("sketch.point", json!({"point": [10, 5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.point", json!({"point": [-30, -20]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    h.frames(30);
    let rect = |name: &str| crate::scenario::rect_of(name);
    assert!(rect("dialog:notice").is_none(), "nothing picked yet: no message");
    assert_eq!(crate::scenario::count_of("dialog:body:scroll_y"), Some(0.0), "and no scrolling");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(30);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the box in the view has the keyboard");
    assert!(rect("dialog:notice").is_some(), "the message shows");
    let (body, field) = (rect("dialog:body:viewport").expect("the form"), rect("dialog:widget:X Distance").expect("X Distance"));
    assert!(body.contains_rect(field), "{field:?} in {body:?}");
    // Tab goes on to Y, to the angle and round to X in the box: the form keeps that value's field
    // in view, while the message stays as it is.
    for (value, label) in [(0, "X Distance"), (1, "Y Distance"), (5, "Angle"), (0, "X Distance")] {
        h.app.dialog.as_mut().unwrap().extra.insert("value_field".into(), json!(value));
        h.frames(30);
        let (_, kept) = h.ctx.data(|d| d.get_temp::<(u64, egui::Id)>(egui::Id::unique("sc_field_in_use"))).expect("the field to keep");
        let kept = h.ctx.read_response(kept).expect("a field of the form").rect;
        let named = rect(&format!("dialog:widget:{label}")).expect("the value's field");
        assert!(named.expand(1.0).contains(kept.center()), "{label} at {named:?}, not {kept:?}");
        let body = rect("dialog:body:viewport").expect("the form");
        assert!(rect("dialog:notice").is_some() && body.contains_rect(kept), "{label} at {kept:?} in {body:?}");
    }
}

/// Dragging a sketch move's ring shows its Angle in the box, the field Tab then steps from.
#[test]
fn sketch_move_ring_drag_shows_the_angle() {
    use solidcraft_engine::Sel;
    let mut h = crate::scenario::Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Flat"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.session.visibility.origin_hidden = Some(true);
    let point = h.app.run("sketch.point", json!({"point": [10, 5]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.point", json!({"point": [-30, -20]})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.call("ui.view", json!({"view": "fit"}));
    h.settle();
    h.step(&json!({"start": "sketch.move"})).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
    h.frames(3);
    let [rx, ry] = h.at(&json!({"handle": "move_rz"})).unwrap();
    h.call("ui.drag", json!({"x0": rx, "y0": ry, "x1": rx + 40.0, "y1": ry, "steps": 8}));
    h.frames(2);
    let d = h.app.dialog.as_mut().unwrap();
    let (label, kind, _) = d.primary().unwrap();
    assert_eq!((label, kind), ("Angle", ValueKind::Angle), "the box shows the dragged ring's angle");
}

/// Tab in Move/Copy of sketch geometry cycles the fields its sketch has and wraps from the last
/// back to X: X, Y, Angle in a flat sketch; X, Y, Z, Angle in a 3D sketch, where Z is also there.
#[test]
fn sketch_move_tab_cycles_the_fields_its_sketch_has() {
    use solidcraft_engine::Sel;
    for three_d in [false, true] {
        let mut h = crate::scenario::Harness::new();
        let sketch = h.app.run("sketch.create", json!({"plane": "XY", "name": "Flat"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.session.visibility.origin_hidden = Some(true);
        if three_d {
            h.app.run("sketch.options", json!({"sketch_3d": true})).unwrap();
        }
        let point = h.app.run("sketch.point", json!({"point": [10, 5]})).unwrap()["point"].as_str().unwrap().to_string();
        h.app.run("sketch.point", json!({"point": [-30, -20]})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.view", json!({"view": "fit"}));
        h.settle();
        h.step(&json!({"start": "sketch.move"})).unwrap();
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchPoint { id: format!("{sketch}:{point}") }];
        h.frames(3);
        let label = |h: &mut crate::scenario::Harness| h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0);
        let mut seen = vec![label(&mut h)];
        // Four fields in a 3D sketch, three in a flat one: the fourth Tab must land back on X.
        for _ in 0..if three_d { 4 } else { 3 } {
            h.step(&json!({"key": "Tab"})).unwrap();
            h.frames(2);
            seen.push(label(&mut h));
        }
        let expected: Vec<Option<&str>> = if three_d {
            vec![Some("X Distance"), Some("Y Distance"), Some("Z Distance"), Some("Angle"), Some("X Distance")]
        } else {
            vec![Some("X Distance"), Some("Y Distance"), Some("Angle"), Some("X Distance")]
        };
        assert_eq!(seen, expected, "three_d={three_d}: Tab order, wrapping from Angle back to X");
    }
}

fn component_selection_fixture() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    for (command, params) in [
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-30, 0, 0], "body_name": "Outside"})),
        ("component.create", json!({"name": "Part"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Inside"})),
        ("component.create", json!({"name": "Child"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "body_name": "Nested"})),
        ("component.activate", json!({"component": "root"})),
        ("component.create", json!({"name": "Sibling"})),
        ("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [60, 0, 0], "body_name": "SiblingBody"})),
        ("component.activate", json!({"component": "Part"})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.set_origin_shown(false);
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    // Keep the selection rectangle to the right of the Move dialog.
    h.step(&json!({"call": "ui.camera", "params": {"target": [0, 0, 0], "distance": 250}})).unwrap();
    h
}

fn select_component_boxes(h: &mut crate::scenario::Harness, crossing: bool, add: bool) {
    let ends = if crossing { [[75, -5, 0], [-35, 15, 0]] } else { [[-35, -5, 0], [75, 15, 0]] };
    h.step(&json!({"drag": [{"world": ends[0]}, {"world": ends[1]}], "shift": add})).unwrap();
}

#[test]
fn move_box_selection_stays_in_the_active_component_and_its_children() {
    for crossing in [false, true] {
        let mut h = component_selection_fixture();
        h.app.start("solid.move");
        h.settle();
        for add in [false, true] {
            select_component_boxes(&mut h, crossing, add);
            let names = h.app.dialog.as_ref().unwrap().inputs[0].items.body_names();
            assert_eq!(names, ["Inside", "Nested"], "crossing={crossing}, add={add}");
        }
    }
}

#[test]
fn body_box_preselection_uses_component_scope_and_root_keeps_all_bodies() {
    let mut h = component_selection_fixture();
    select_component_boxes(&mut h, false, false);
    assert_eq!(h.app.session.selection.body_names(), ["Inside", "Nested"]);
    h.app.start("solid.move");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.body_names(), ["Inside", "Nested"]);
    h.step(&json!({"key": "Escape"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.start("solid.move");
    h.settle();
    select_component_boxes(&mut h, true, false);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.body_names(), ["Outside", "Inside", "SiblingBody", "Nested"]);
}

#[test]
fn move_box_selection_uses_the_active_occurrence_path() {
    let mut h = component_selection_fixture();
    let part = h.app.session.active_component;
    let second = h.app.run("occurrence.copy", json!({"component": part, "translate": [0, 30, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component": part, "occurrence": second, "path": [second]})).unwrap();
    let mut expected = h.app.session.occurrence_bodies(&[second], true).unwrap();
    expected.sort();
    h.app.start("solid.move");
    h.settle();
    h.step(&json!({"drag": [{"world": [-35, -5, 0]}, {"world": [75, 45, 0]}]})).unwrap();
    let mut names = h.app.dialog.as_ref().unwrap().inputs[0].items.body_names();
    names.sort();
    assert_eq!(names, expected, "only the active placement and its nested child are picked");
}

#[test]
fn move_reference_box_selection_can_still_use_an_inactive_body() {
    let mut h = component_selection_fixture();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(ROTATE, &h.app.session.doc);
        d.inputs = inputs(ROTATE);
        d.inputs[0].items = vec![Sel::Body { name: "Inside".into() }];
        d.active = 1;
    }
    h.settle();
    h.step(&json!({"drag": [{"world": [-35, -5, 0]}, {"world": [-15, 15, 0]}]})).unwrap();
    let axis = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(axis.as_slice(), [Sel::Edge { body, .. }] if body == "Outside"), "{axis:?}");
}

/// The triad and the command must agree even when Free Move precomputes a pivoted rotation.
#[test]
fn inch_move_lengths_agree_in_the_triad_and_every_numeric_move_route() {
    for mode in [FREE, TRANSLATE, POINT_TO_POSITION] {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":20,"width":20,"height":20})).unwrap();
        s.execute("document.units", &json!({"units":"in"})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let mut d = move_dialog(mode);
        d.kind = kind(mode, &app.session.doc);
        if let Kind::Move { x, y, z, rz, .. } = &mut d.kind {
            *x = "0.25".into();
            *y = "2 mm".into();
            *z = "0".into();
            if mode == FREE {
                *rz = "90 deg".into();
            }
        }
        if mode == POINT_TO_POSITION {
            d.inputs[1].items = vec![Sel::Vertex { body: "Body1".into(), point: Vec3::new(10.0, 10.0, 10.0) }];
        } else {
            let center = triad(&app, &d).unwrap().center;
            assert!(center.dist(Vec3::new(16.35, 12.0, 10.0)) < 1e-9, "{center:?}");
        }
        for (id, p) in crate::dialogs::apply_commands(&app, &d).unwrap() {
            app.run(&id, p).unwrap();
        }
        let measured = app.session.execute("inspect.measure", &json!({})).unwrap();
        let center: Vec<f64> = measured["bodies"][0]["center_of_mass"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        let expected = if mode == POINT_TO_POSITION { [6.35, 2.0, 0.0] } else { [16.35, 12.0, 10.0] };
        for (got, expected) in center.into_iter().zip(expected) {
            assert!((got - expected).abs() < 1e-6, "mode {mode}: {got}, expected {expected}");
        }
    }
}

/// In an inch design with `w` at 1/8 in, `w + 1/8` is a quarter of an inch where the triad stands,
/// in the quick preview and in the model. The command gets the text as typed.
#[test]
fn a_body_moves_by_a_number_beside_a_parameter_as_shown() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length":20,"width":20,"height":20})).unwrap();
    s.execute("document.units", &json!({"units":"in"})).unwrap();
    s.execute("parameters.add", &json!({"name":"w","expression":"1/8"})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    for text in ["w + 1/8", "max(w, 1/4)"] {
        let mut d = move_dialog(TRANSLATE);
        d.kind = kind(TRANSLATE, &app.session.doc);
        if let Kind::Move { x, .. } = &mut d.kind {
            *x = text.into();
        }
        let (command, p) = crate::dialogs::apply_commands(&app, &d).unwrap().remove(0);
        assert_eq!((command.as_str(), &p["translate"][0]), ("solid.move", &json!(text)));
        let center = triad(&app, &d).unwrap().center;
        assert!(center.dist(Vec3::new(16.35, 10.0, 10.0)) < 1e-9, "{text}: {center:?}");
        assert_shown_where_ok_puts_it(&mut app, &d);
    }
}

/// A Translate after a turn in the same Move adds the turn's own shift to its lengths and keeps the
/// parameter (#42374). `w + 1/8` is a quarter of an inch there too, along a picked direction and along
/// the world's axes.
#[test]
fn a_body_moves_after_a_turn_by_a_number_beside_a_parameter_as_shown() {
    for picked in [false, true] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("parameters.add", json!({"name": "w", "expression": "1/8"})).unwrap();
        let world = |name: &str| Sel::Axis { name: name.into(), feature: None };
        let mut d = rotate_dialog(&mut h, vec![body("Body1")], world("Z"), None, None, "90 deg");
        switch_direction(&h.app, &mut d, picked);
        if picked {
            d.inputs[1].items = vec![world("Y")];
            type_distance(&mut d, "w + 1/8");
        } else if let Kind::Move { x, y, .. } = &mut d.kind {
            (*x, *y) = ("1/4".into(), "w + 1/8".into());
        }
        // The turn puts the middle of the box at x = -10 mm, y = 10 mm.
        near(triad(&h.app, &d).unwrap().center, Vec3::new(if picked { -10.0 } else { -3.65 }, 16.35, 10.0));
        assert_shown_where_ok_puts_it(&mut h.app, &d);
    }
}

/// An edited turn's saved point is read as the model reads it: in an inch design with `w` at 1/8 in,
/// one through `w + 1/8` turns about 6.35 mm in the window too, and one through `w - 1/8` is about the
/// origin. Rotate, where a turn about a tilted axis opens, leaves that one blank. Free Move, where one
/// about Z opens, shows it.
#[test]
fn an_edited_turns_saved_point_is_in_the_designs_unit() {
    for (x, mm) in [("w + 1/8", 6.35), ("w - 1/8", 0.0)] {
        for (axis, free) in [([0.0, 0.6, 0.8], false), ([0.0, 0.0, 1.0], true)] {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length":20,"width":20,"height":20})).unwrap();
            s.execute("document.units", &json!({"units":"in"})).unwrap();
            s.execute("parameters.add", &json!({"name":"w","expression":"1/8"})).unwrap();
            let turn = json!({"bodies": ["Body1"], "origin": [x, 0, 0], "axis": axis, "angle": "90 deg"});
            let id = s.execute("solid.move", &turn).unwrap()["feature"].as_u64().unwrap();
            let mut app = SolveApp::new(s, Services::default());
            let d = crate::dialogs::for_feature(&app, id, None).unwrap();
            assert_eq!(matches!(d.kind, Kind::Move { mode: FREE, .. }), free, "{x} about {axis:?}");
            if free {
                let pivot: [f64; 3] = serde_json::from_value(d.extra["pivot"].clone()).unwrap();
                near(pivot.into(), Vec3::X * mm);
            }
            let shown = free || mm != 0.0;
            assert_eq!(d.extra.contains_key("pivot_x"), shown, "{x} about {axis:?}");
            if shown {
                near(rotate_pivot(&app, &d).unwrap().unwrap().0, Vec3::X * mm);
            }
            assert_shown_where_ok_puts_it(&mut app, &d);
        }
    }
}

/// An inch design with `w` at 1/8 in and a cube of 20 mm in a component, and what is picked to move: the
/// component, or its cube in two places. With the component's placement.
fn part_in_inches(twice: bool) -> (crate::scenario::Harness, u64, Vec<Sel>) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let part = h.app.session.doc.occurrences[0].id;
    let mut picks = vec![Sel::Occurrence { path: vec![part] }];
    if twice {
        let second = h.app.run("occurrence.copy", json!({"occurrence": part, "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        picks = [part, second].map(|id| body(&h.app.session.occurrence_bodies(&[id], true).unwrap()[0])).to_vec();
    }
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "w", "expression": "1/8"})).unwrap();
    (h, part, picks)
}

/// A component, its copy and a part's bodies picked in two places are moved by the components' own
/// commands, which read `w + 1/8` another way than a Move feature. The window reads it as they do:
/// the part is drawn where OK puts it.
#[test]
fn components_move_by_a_number_beside_a_parameter_as_shown() {
    for (what, copy, twice) in [("a component", false, false), ("its copy", true, false), ("a part in two places", false, true)] {
        let (mut h, part, picks) = part_in_inches(twice);
        h.app.start("solid.move");
        let mut d = h.app.dialog.take().unwrap();
        d.kind = kind(TRANSLATE, &h.app.session.doc);
        d.inputs = inputs(TRANSLATE);
        d.inputs[0].items = picks;
        d.extra.insert("copy".into(), json!(copy));
        if let Kind::Move { x, .. } = &mut d.kind {
            *x = "w + 1/8".into();
        }
        let read = super::transform(&h.app, &d, &params(&h.app, &d).unwrap()).unwrap()[3][0];
        let cmds = crate::dialogs::preview_commands(&h.app, &d).unwrap();
        let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let preview = crate::move_preview::MovePreview::default().compute(&h.app, &cmds, colors);
        let drawn = preview.expect("the fast preview takes it").expect("drawn").bounds.min.x;
        apply_rotate(&mut h, &d);
        let moved = if copy { h.app.session.doc.occurrences.iter().map(|o| o.id).max().unwrap() } else { part };
        assert_eq!(moved != part, copy, "{what}");
        let made = placement_x(&h, moved);
        assert!(made > 1.0, "{what} moved {made} mm");
        assert!((read - made).abs() < 1e-4 && (drawn - made).abs() < 1e-4, "{what}: read as {read}, drawn at {drawn}, made at {made}");
    }
}

/// The same for a Translate after a turn in the same Move (#42374), beside a parameter and where a
/// length names none (`1 in + 1/8`).
#[test]
fn components_move_after_a_turn_by_a_number_beside_a_parameter_as_shown() {
    use solidcraft_engine::geom::Aabb3;
    for twice in [false, true] {
        let (mut h, _, picks) = part_in_inches(twice);
        let mut d = rotate_dialog(&mut h, picks, Sel::Axis { name: "Z".into(), feature: None }, None, None, "90 deg");
        switch_direction(&h.app, &mut d, false);
        let Kind::Move { x, y, .. } = &mut d.kind else { panic!("not a move") };
        (*x, *y) = ("w + 1/8".into(), "1 in + 1/8".into());
        let shown = triad(&h.app, &d).unwrap().center;
        let cmds = crate::dialogs::preview_commands(&h.app, &d).unwrap();
        let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let preview = crate::move_preview::MovePreview::default().compute(&h.app, &cmds, colors);
        let drawn = preview.expect("the fast preview takes it").expect("drawn").bounds.center();
        let names = bodies_of(&h.app, &d);
        apply_rotate(&mut h, &d);
        let world = h.app.session.world_state().unwrap();
        let made = names.iter().fold(Aabb3::EMPTY, |bb, name| bb.union(&world.body(name).unwrap().mesh().bounds())).center();
        assert!(shown.dist(made) < 1e-4 && drawn.dist(made) < 1e-4, "twice: {twice}: shown at {shown:?}, drawn at {drawn:?}, made at {made:?}");
    }
}

/// After a body is picked, Point to Point, Point to Position and Rotate go on to their empty
/// From, Point or Axis, so the next click picks that instead of another body (#6170). Free
/// Move stays on Bodies: its Pivot is optional.
#[test]
fn a_body_pick_goes_on_to_the_point_or_axis() {
    for (mode, next) in [(POINT_TO_POINT, Some(1)), (POINT_TO_POSITION, Some(1)), (ROTATE, Some(1)), (FREE, None)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
        h.app.run("select.clear", json!({})).unwrap();
        h.app.cam.distance = 160.0;
        h.settle();
        h.app.start("solid.move");
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(mode, &h.app.session.doc);
        d.inputs = inputs(mode);
        d.active = 0;
        h.step(&json!({ "click": { "world": [30, 20, 10] } })).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "Body1".into() }], "{}", TYPES[mode]);
        assert_eq!(d.active, next.unwrap_or(0), "{} goes on after the body", TYPES[mode]);
    }
    // Point to Point: the click after the body is the From point, the body stays picked.
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.active = 0;
    h.step(&json!({ "click": { "world": [30, 30, 10] } })).unwrap();
    h.step(&json!({ "click": { "world": [60, 0, 10] } })).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items.len(), 1, "the body is still picked");
    assert!(matches!(d.inputs[1].items.as_slice(), [Sel::Vertex { .. }]), "{:?}", d.inputs[1].items);
}

/// #14205: once Point to Point, Point to Position or Rotate has gone on from Bodies (#6170), a
/// Ctrl or Shift click on another body adds it to Bodies, and the window stays where it was, so
/// the next plain click still picks the From point, Point or Axis. A Ctrl/Shift click on a picked
/// body takes it out. Free Move never goes on, and plain clicks there add bodies as before.
#[test]
fn ctrl_or_shift_click_adds_bodies_after_move_has_gone_on() {
    for mode in [POINT_TO_POINT, POINT_TO_POSITION, ROTATE] {
        let mut h = three_bodies_in_move(mode);
        h.call("ui.camera", json!({"target":[40,10,0],"distance":200}));
        let body = |name: &str| Sel::Body { name: name.into() };
        let (a, b, c) = (body("A"), body("B"), body("C"));
        h.step(&json!({ "click": { "world": [10, 10, 10] } })).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "{}: a plain click goes on (#6170)", TYPES[mode]);
        h.step(&json!({ "click": { "world": [40, 10, 10] }, "ctrl": true })).unwrap();
        h.step(&json!({ "click": { "world": [70, 10, 10] }, "shift": true })).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, vec![a.clone(), b.clone(), c.clone()], "{}: Ctrl and Shift clicks add bodies", TYPES[mode]);
        assert_eq!(d.active, 1, "{}: and stay on {}", TYPES[mode], d.inputs[1].label);
        assert!(d.inputs[1].items.is_empty(), "{}: {:?}", TYPES[mode], d.inputs[1].items);
        h.step(&json!({ "click": { "world": [40, 10, 10] }, "ctrl": true })).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![a.clone(), c.clone()], "{}: a picked body comes out", TYPES[mode]);
        // The next plain click is the From point, Point or Axis, not another body.
        let edge = if mode == ROTATE { [10, 0, 10] } else { [0, 0, 10] };
        h.step(&json!({ "click": { "world": edge } })).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, vec![a, c], "{}: the plain click picked no body", TYPES[mode]);
        assert_eq!(d.inputs[1].items.len(), 1, "{}: it picked {}", TYPES[mode], d.inputs[1].label);
    }
}

/// Boxes A, B and C (20 wide, at x 0, 30 and 60) seen from the top, and Move open on `mode`
/// with Bodies active.
fn three_bodies_in_move(mode: usize) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    for (x, name) in [(0, "A"), (30, "B"), (60, "C")] {
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0], "body_name": name})).unwrap();
    }
    h.app.run("select.clear", json!({})).unwrap();
    h.call("ui.view", json!({"view": "top"}));
    h.app.fit_view();
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(mode, &h.app.session.doc);
    d.inputs = inputs(mode);
    d.active = 0;
    h
}

/// #14205: with Shift adding only (Preferences), a Shift click on a body Move has picked already
/// keeps it in Bodies, while a Ctrl click still takes it out.
#[test]
fn an_add_only_shift_click_keeps_a_picked_body_in_move() {
    let mut h = three_bodies_in_move(POINT_TO_POINT);
    h.app.preferences.selection_shift_add_only = true;
    let body = |name: &str| Sel::Body { name: name.into() };
    h.step(&json!({ "click": { "world": [10, 10, 10] } })).unwrap();
    h.step(&json!({ "click": { "world": [40, 10, 10] }, "shift": true })).unwrap();
    h.step(&json!({ "click": { "world": [40, 10, 10] }, "shift": true })).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![body("A"), body("B")], "Shift adds only");
    assert_eq!(d.active, 1, "and Move stays on {}", d.inputs[1].label);
    h.step(&json!({ "click": { "world": [40, 10, 10] }, "ctrl": true })).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![body("A")], "Ctrl still takes it out");
}

/// #14205: while OK computes, a Ctrl or Shift click leaves Bodies as it is, as other picks do.
#[test]
fn a_ctrl_or_shift_click_holds_bodies_while_move_computes() {
    let mut h = three_bodies_in_move(POINT_TO_POINT);
    h.step(&json!({ "click": { "world": [10, 10, 10] } })).unwrap();
    let (_finish, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds: Vec::new(),
        progress: Default::default(),
        quality: Default::default(),
    });
    h.step(&json!({ "click": { "world": [40, 10, 10] }, "ctrl": true })).unwrap();
    h.step(&json!({ "click": { "world": [10, 10, 10] }, "shift": true })).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Body { name: "A".into() }]);
    assert_eq!(d.active, 1);
}

#[test]
fn move_handle_increments_keep_distance_and_rotation_independent_of_zoom() {
    let (h, _) = part_harness();
    let mut d = move_dialog(FREE);
    let steps = increments(&h.app, &d);
    assert_eq!(steps.travel(2.0), 2.0);
    assert_eq!(steps.rotation(), 5f64.to_radians());
    d.extra.insert("move_steps".into(), json!(2));
    d.extra.insert("move_step_distance".into(), json!("0.125 in"));
    d.extra.insert("move_step_angle".into(), json!("7.5 deg"));
    let fixed = increments(&h.app, &d);
    for zoom_step in [0.1, 10.0] {
        assert!((fixed.travel(zoom_step) - 3.175).abs() < 1e-10);
        assert!((fixed.rotation().to_degrees() - 7.5).abs() < 1e-10);
    }
    d.extra.insert("move_steps".into(), json!(1));
    let free = increments(&h.app, &d);
    assert_eq!((free.travel(2.0), free.rotation()), (0.0, 0.0));
    assert_eq!(increments(&h.app, &move_dialog(FREE)), Increments::Automatic);
}

#[test]
fn move_handle_increments_ignore_hidden_fields_and_refuse_invalid_steps() {
    let (h, _) = part_harness();
    let mut d = move_dialog(FREE);
    d.extra.insert("move_steps".into(), json!(2));
    d.extra.insert("move_step_angle".into(), json!("15 deg"));
    for length in ["0 mm", "-5 mm", "bad(", "1e300 mm"] {
        d.extra.insert("move_step_distance".into(), json!(length));
        assert!(read_steps(&h.app, &d).is_none());
        assert_eq!(increments(&h.app, &d), Increments::Automatic);
    }
    d.kind = kind(ROTATE, &h.app.session.doc);
    assert!((increments(&h.app, &d).rotation().to_degrees() - 15.0).abs() < 1e-10);
    d.extra.insert("move_step_angle".into(), json!("361 deg"));
    assert!(read_steps(&h.app, &d).is_none());
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.extra.insert("move_step_distance".into(), json!("0.125 mm"));
    assert_eq!(increments(&h.app, &d).travel(5.0), 0.125);
}

#[test]
fn move_handle_increments_preserve_small_angle_steps_in_the_command() {
    let (h, _) = turning_box();
    for step in ["0.0001 deg", "0.00014 deg", "0.000123456789012345 deg", "7.5 deg", "30 deg"] {
        let mut d = move_dialog(FREE);
        d.extra.insert("move_steps".into(), json!(2));
        d.extra.insert("move_step_distance".into(), json!("1 mm"));
        d.extra.insert("move_step_angle".into(), json!(step));
        let angle = read_steps(&h.app, &d).unwrap().rotation();
        let change = Change::Rotate { axis: 0, angle };
        let ring = gizmo::Drag { handle: gizmo::Handle::Ring(0), change, started: true, done: true };
        drag(&h.app, &mut d, ring, solidcraft_engine::view::GridDrawContext::default());
        assert_eq!(params(&h.app, &d).unwrap()["angle"], step);
        // Rotate converts the snapped degrees back to radians before writing the field.
        assert_eq!(step_degrees(-angle.to_degrees().to_radians()), format!("-{step}"));
    }
    assert_eq!(step_degrees(-0.0), "0 deg");
}

#[test]
fn move_handle_increments_snap_real_arrow_and_ring_drags() {
    fn fixed(h: &mut crate::scenario::Harness) {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("move_steps".into(), json!(2));
        d.extra.insert("move_step_distance".into(), json!("2.5 mm"));
        d.extra.insert("move_step_angle".into(), json!("7.5 deg"));
        h.frames(2);
    }
    let mut h = move_triad_fixture();
    fixed(&mut h);
    let start = h.at(&json!({"gizmo":"x"})).unwrap();
    let end = h.at(&json!({"gizmo":"x","by":[8.,0.,0.]})).unwrap();
    h.frame_with(vec![pointer_at(start)]);
    h.frame_with(vec![pointer_button(start, true)]);
    h.frame_with(vec![pointer_at(end)]);
    h.frame_with(vec![pointer_button(end, false)]);
    assert!((whole_move(&h)[3][0] - 7.5).abs() < 1e-8);
    let (mut h, _) = turning_box();
    fixed(&mut h);
    turn_ring(&mut h, 1, 23.);
    assert_eq!(shown_angles(&h), ["0 deg", "22.5 deg", "0 deg"]);
    let (mut h, _) = turning_box();
    h.app.dialog.as_mut().unwrap().extra.insert("move_steps".into(), json!(1));
    turn_ring(&mut h, 1, 23.);
    assert!((ang(&h.app, &shown_angles(&h)[1]).unwrap().to_degrees() - 23.).abs() < 0.01);
}

/// #8265: input queued while the window is busy arrives together, so one frame can carry the
/// button let go and the mouse already moving on. The drag must end where the button was
/// released, not jump the value to where the mouse has since got to.
#[test]
fn triad_drag_ends_where_the_button_was_released() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    }
    h.frames(3);
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let button = |p: [f64; 2], pressed: bool| egui::Event::PointerButton {
        pos: pos(p),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let released = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
    let later = h.at(&json!({"gizmo": "x", "by": [30.0, 0.0, 0.0]})).unwrap();
    let value = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Move { x, .. } => x.clone(),
        other => panic!("not a move: {other:?}"),
    };
    // Hover the arrow, press it, then drag 20 mm along it.
    h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
    h.frame_with(vec![button(grip, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(pos(released))]);
    assert_eq!(value(&h), "20 mm", "the drag follows the pointer");
    // The button is let go and the mouse already moves on: one frame carries both.
    h.frame_with(vec![button(released, false), egui::Event::PointerMoved(pos(later))]);
    assert_eq!(value(&h), "20 mm", "the drag ends where the button was released");
}

/// #25765: the value box takes the keyboard as a drag of the triad begins, and not again at each
/// step: every request makes the window restart the input method.
#[test]
fn a_triad_drag_leaves_the_input_method_alone() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    h.frames(3);
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let button = |p: [f64; 2], pressed| egui::Event::PointerButton {
        pos: pos(p),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let steps: Vec<_> = (1..=8).map(|k| h.at(&json!({"gizmo": "x", "by": [10.0 + 2.0 * f64::from(k), 0.0, 0.0]})).unwrap()).collect();
    h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
    h.frame_with(vec![button(grip, true)]);
    let mut restarts = Vec::new();
    for at in &steps {
        h.frame_with(vec![egui::Event::PointerMoved(pos(*at))]);
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the box has the keyboard");
        restarts.push(h.output.ime.expect("a focused box keeps the input method on").should_interrupt_composition);
    }
    assert!(!restarts[1..].contains(&true), "restarted at {restarts:?}");
    h.frame_with(vec![button(steps[7], false)]);
    h.frames(2);
    h.step(&json!({"text": "7"})).unwrap();
    h.frames(2);
    let Kind::Move { x, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("not a move") };
    assert_eq!(x, "7", "a number typed after the drag replaces the dragged value");
}

/// Only the primary button drags the triad (owner, 12-04: a right click on a handle must never
/// move it). A right click, a right drag and a middle drag on its X arrow leave the move at zero;
/// the middle drag pans the view instead. A left drag after them still moves it.
#[test]
fn only_the_primary_button_drags_the_triad() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    }
    h.frames(3);
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let press = |button, p: [f64; 2], pressed: bool| egui::Event::PointerButton { pos: pos(p), button, pressed, modifiers: Default::default() };
    let value = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Move { x, .. } => x.clone(),
        other => panic!("not a move: {other:?}"),
    };
    let start = value(&h);
    // A right click on the arrow, press and release in place.
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
    h.frame_with(vec![press(egui::PointerButton::Secondary, grip, true)]);
    h.frame_with(vec![press(egui::PointerButton::Secondary, grip, false)]);
    h.frames(2);
    assert_eq!(value(&h), start, "a right click moved the triad");
    h.app.viewport.context_menu = None;
    h.frames(2);
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let cam = h.app.cam;
        let grip = h.at(&json!({"gizmo": "x"})).unwrap();
        let to = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
        h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
        h.frame_with(vec![press(button, grip, true)]);
        for k in 1..=8 {
            let t = k as f64 / 8.0;
            h.frame_with(vec![egui::Event::PointerMoved(pos([grip[0] + (to[0] - grip[0]) * t, grip[1] + (to[1] - grip[1]) * t]))]);
        }
        assert_eq!(value(&h), start, "{button:?} drag moved the triad");
        h.frame_with(vec![press(button, to, false)]);
        h.frames(2);
        assert_eq!(value(&h), start, "{button:?} drag moved the triad on release");
        h.app.viewport.context_menu = None;
        if button == egui::PointerButton::Middle {
            assert_ne!(h.app.cam, cam, "the middle drag pans the view");
        }
    }
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let to = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
    h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
    h.frame_with(vec![press(egui::PointerButton::Primary, grip, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(pos(to))]);
    h.frame_with(vec![press(egui::PointerButton::Primary, to, false)]);
    assert_eq!(value(&h), "20 mm", "a left drag still moves it");
}

/// On a GPU a Move's bodies are a layer: a step of the triad's drag changes its motion alone, and
/// the scenes go to the renderer once. Building and uploading every moved triangle again at each
/// step, with the ghost of where the bodies were, took a large assembly to ten frames a second.
/// A view that draws no layer (isocurves shown) builds them where they land again.
#[test]
fn a_triad_drag_on_a_gpu_moves_its_layer_and_uploads_nothing() {
    let mut h = crate::scenario::Harness::new();
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    });
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    }
    h.frames(3);
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let first = h.at(&json!({"gizmo": "x", "by": [10.0, 0.0, 0.0]})).unwrap();
    let second = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
    h.frame_with(vec![egui::Event::PointerMoved(pos(grip))]);
    h.frame_with(vec![egui::Event::PointerButton {
        pos: pos(grip),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    }]);
    h.frame_with(vec![egui::Event::PointerMoved(pos(first))]);
    h.frames(1);
    let layer = h.app.preview.moving_layer().expect("the moved body is a layer");
    let still = h.app.preview.key;
    assert!((layer.transform[3][0] - 10.0).abs() < 1e-4, "{:?}", layer.transform);
    assert_eq!(h.app.preview.replaced, ["Body1"]);
    assert!((h.app.preview.bounds.min.x - 10.0).abs() < 1e-6 && (h.app.preview.bounds.max.x - 30.0).abs() < 1e-6, "{:?}", h.app.preview.bounds);
    h.frame_with(vec![egui::Event::PointerMoved(pos(second))]);
    h.frames(1);
    let moved = h.app.preview.moving_layer().expect("still a layer");
    assert!((moved.transform[3][0] - 20.0).abs() < 1e-4, "{:?}", moved.transform);
    assert_eq!((h.app.preview.key, moved.key), (still, layer.key), "a step of the drag hands the renderer no scene");
    assert!((h.app.preview.bounds.min.x - 20.0).abs() < 1e-6, "{:?}", h.app.preview.bounds);
    // Isocurves follow the bodies' places, which a layer moves on the GPU alone: built whole.
    h.app.session.isocurves.push(solidcraft_engine::IsoPick { body: "Body1".into(), at: cad_values::Vec3::new(10.0, 15.0, 10.0), count: 3 });
    h.frames(2);
    assert!(h.app.preview.moving_layer().is_none() && h.app.preview.active, "drawn where it lands, in the preview's own scene");
    assert_ne!(h.app.preview.key, still);
    h.app.session.isocurves.clear();
    h.frames(2);
    assert!(h.app.preview.moving_layer().is_some(), "a layer again");
}

/// A frame that draws no layer makes the renderer let the moved bodies' scene go: Primary held
/// to pick through the preview hides it. The preview is then computed again and hands its scenes
/// over under a new key. Left with the old key and no scene, the renderer drew nothing, and the
/// body stayed away until something else rebuilt the scenes. A scene the renderer has not taken
/// yet is kept instead.
#[test]
fn a_move_layer_hidden_for_a_pick_is_handed_over_again() {
    let mut h = translated_box();
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    });
    h.frames(3);
    let layer = h.app.preview.moving_layer().expect("the moved body is a layer");
    let still = h.app.preview.key;
    // What a frame with Primary held asks of the preview, before the renderer took the scene.
    let hidden_frame = |h: &mut crate::scenario::Harness| {
        h.app.preview.rolled_back = true;
        assert!(h.app.preview.moving_layer().is_none(), "hidden for the pick");
        h.app.preview.rolled_back = false;
    };
    hidden_frame(&mut h);
    h.frames(2);
    let kept = h.app.preview.moving_layer().expect("still a layer");
    assert_eq!((kept.key, h.app.preview.key), (layer.key, still), "nothing was taken, so nothing is built again");
    // The renderer draws a frame of it, then one without it.
    assert!(h.app.preview.renderer_takes_layer_for_tests());
    h.frames(2);
    assert_eq!(h.app.preview.moving_layer().expect("drawn at every frame").key, layer.key, "handed over once while it is drawn");
    hidden_frame(&mut h);
    h.frames(2);
    let again = h.app.preview.moving_layer().expect("a layer again");
    assert_ne!(again.key, layer.key, "under a new key, which the renderer takes a scene for");
    assert!((again.transform[3][0] - 10.0).abs() < 1e-4, "{:?}", again.transform);
    assert_eq!(h.app.preview.replaced, ["Body1"]);
    assert!(h.app.preview.renderer_takes_layer_for_tests(), "the moved body's scene waits for the renderer");
}

/// #17804: a change of a Move drawn as a layer builds no triangles. The layer draws the moved
/// bodies in their own look, outlined as picked, so the highlight does not copy and light their
/// every triangle again at each keystroke, which froze the browser for seconds a change on a
/// large assembly. With or without a layer the highlight only outlines a body Move/Copy moves.
#[test]
fn a_typed_move_drawn_as_a_layer_lights_no_moved_triangles() {
    let mut h = translated_box();
    let lit = |h: &crate::scenario::Harness| crate::viewport::build_highlight(&h.app).merged().tris.len();
    h.frames(3);
    assert_eq!(lit(&h), 0, "without a layer the moved body is outlined, not lit whole");
    h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
        format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
        depth: None,
        samples: 1,
        tess: false,
        oit: false,
        edges: false,
    });
    h.frames(3);
    let layer = h.app.preview.moving_layer().expect("the moved body is a layer").key;
    assert!(drawn_as_layer(&h.app));
    assert_eq!(lit(&h), 0, "the layer draws the moved body");
    let moving = h.app.preview.waiting_layer_for_tests().expect("the layer's moving scene");
    let own = crate::viewport::c4(solidcraft_theme::Tokens::get().body);
    let fills: Vec<[u8; 4]> = moving
        .tris
        .chunks(crate::gpu::TRI_SIZE)
        .filter_map(|v| moving.palette.entries().get(u32::from_le_bytes(v.get(24..28)?.try_into().ok()?) as usize).copied())
        .collect();
    assert!(!fills.is_empty() && fills.iter().all(|c| *c == own), "in the body's own look: {:?}", fills.first());
    for x in ["25 mm", "40 mm"] {
        if let Some(Kind::Move { x: field, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *field = x.into();
        }
        h.frames(2);
        let moved = h.app.preview.moving_layer().expect("still a layer");
        assert_eq!(moved.key, layer, "{x}: the motion alone changes");
        assert_eq!(lit(&h), 0, "{x}: nothing is lit whole");
    }
}

/// A Move dialog on the 20 × 30 × 10 box, translated 10 mm along X.
fn translated_box() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    if let Kind::Move { x, .. } = &mut d.kind {
        *x = "10 mm".into();
    }
    h
}

#[test]
fn select_other_returns_crossings_in_the_move_previews_frame() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, ROTATE);
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    let Kind::Move { angle, .. } = &mut d.kind else { panic!("expected Move") };
    *angle = "90 deg".into();
    h.app.dialog = Some(d);
    h.call("ui.view", json!({"view":"top"}));
    h.settle();

    // The original X end faces at 0 and 20 now lie at Z = -10 and -30.
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let pos = proj.to_screen(Vec3::new(5.0, 15.0, -10.0)).unwrap();
    let faces: Vec<_> = crate::viewport::pick_through(&h.app, &proj, pos)
        .into_iter()
        .filter_map(|hit| match hit {
            crate::viewport::Hit::Face { body, point, .. } if body == "Body1" => Some(point),
            _ => None,
        })
        .collect();
    assert_eq!(faces.len(), 2, "{faces:?}");
    for (point, z) in faces.into_iter().zip([-10.0, -30.0]) {
        assert!((point - Vec3::new(5.0, 15.0, z)).len() < 1e-4, "{point:?}");
    }
}

/// #8746: changing the Move Type keeps the move made so far, and the new type moves the body
/// on from there; one solid.move holds the chain.
#[test]
fn changing_the_move_type_keeps_the_move_made_so_far() {
    let mut h = translated_box();
    let corners = |b: solidcraft_engine::geom::Aabb3| [b.min, b.max];
    let before = corners(crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds());
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, ROTATE);
    // No axis yet: the translation alone is made.
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["translate"], json!(["10 mm", "0 mm", "0 mm"]), "{p}");
    assert!(p.get("angle").is_none(), "{p}");
    // A quarter turn about Z, after the translation.
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    if let Kind::Move { angle, .. } = &mut d.kind {
        *angle = "90 deg".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds();
    let turn = |p: Vec3| Vec3::new(-p.y, p.x + 10.0, p.z);
    let mut want = solidcraft_engine::geom::Aabb3::EMPTY;
    for c in before {
        want.add(turn(c));
    }
    assert!((after.min - want.min).len() < 1e-6 && (after.max - want.max).len() < 1e-6, "{after:?} != {want:?}");
}

/// A free turn about an off-origin pivot survives a switch to Translate: Translate saves no
/// `origin` of its own, yet the applied move keeps that turn and adds the later translation.
#[test]
fn changing_move_types_keeps_an_off_origin_rotation() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, FREE);
    // Free Move keeps Translate's 10 mm along X (owner, 2026-12-17) and turns before it, so the
    // turn about the box's centre as it stood, (10, 15, 5), lands where a turn about the moved
    // box's centre (20, 15, 5) after the translation did.
    assert!(matches!(&d.kind, Kind::Move { x, .. } if x == "10 mm"), "{:?}", d.kind);
    d.extra.insert("pivot".into(), json!([10.0, 15.0, 5.0]));
    d.extra.insert("origin".into(), json!(["10 mm", "15 mm", "5 mm"]));
    if let Kind::Move { rz, .. } = &mut d.kind {
        *rz = "90 deg".into();
    }
    let p = params(&h.app, &d).unwrap();
    let m = transform(&h.app, &p).unwrap();
    assert!(apply_point(&m, Vec3::ZERO).dist(Vec3::new(35.0, 5.0, 0.0)) < 1e-6, "{p}");
    switch_type(&h.app, &mut d, TRANSLATE);
    assert!(!d.extra.contains_key("origin"));
    if let Kind::Move { z, .. } = &mut d.kind {
        *z = "7 mm".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    assert!(after.min.dist(Vec3::new(5.0, 5.0, 7.0)) < 1e-6 && after.max.dist(Vec3::new(35.0, 25.0, 17.0)) < 1e-6, "{after:?}");
}

/// How many lines the view's highlight draws along the straight edge from `a` to `b`.
fn lit_lines(h: &crate::scenario::Harness, [a, b]: [Vec3; 2]) -> usize {
    let lines = crate::viewport::build_highlight(&h.app).merged().lines;
    let along = |line: &&[u8; crate::gpu::LINE_SIZE]| {
        let at = |i: usize| f64::from(f32::from_le_bytes(line[4 * i..4 * i + 4].try_into().unwrap()));
        let ends = [Vec3::new(at(0), at(1), at(2)), Vec3::new(at(3), at(4), at(5))];
        [[a, b], [b, a]].iter().any(|e| e[0].dist(ends[0]) < 1e-3 && e[1].dist(ends[1]) < 1e-3)
    };
    lines.as_chunks::<{ crate::gpu::LINE_SIZE }>().0.iter().filter(along).count()
}

/// Sets values of the open Move window, as typed.
fn type_values(h: &mut crate::scenario::Harness, values: &[(&str, &str)]) {
    let Some(Kind::Move { x, y, rx, angle, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no Move window") };
    for (field, value) in values {
        *match *field {
            "x" => &mut *x,
            "y" => &mut *y,
            "rx" => &mut *rx,
            "angle" => &mut *angle,
            other => panic!("{other}"),
        } = (*value).into();
    }
}

/// Changes the open Move window as its rows do.
fn change_move(h: &mut crate::scenario::Harness, change: impl FnOnce(&SolveApp, &mut Dialog)) {
    let mut d = h.app.dialog.take().unwrap();
    change(&h.app, &mut d);
    h.app.dialog = Some(d);
}

/// Picks `sel`, whose point is where the view shows it, into input `input`, as a click in the view does.
fn pick_shown(h: &mut crate::scenario::Harness, input: usize, sel: Sel) {
    h.app.dialog.as_mut().unwrap().active = input;
    let hit = crate::viewport::sel_hit(&h.app, &sel).unwrap();
    crate::viewport::dialog_pick_with_add(&mut h.app, &hit, sel, false);
    assert_eq!(items(h.app.dialog.as_ref().unwrap(), input).len(), 1, "input {input} took the pick");
}

/// #45987: with 15 mm typed in Free Move first, the edge picked as Rotate's axis is lit where the
/// preview shows the plate, before and after the angle is typed.
#[test]
fn the_axis_edge_is_lit_after_a_distance_typed_in_free_move() {
    for distance in ["", "15 mm"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 70, "width": 36, "height": 6})).unwrap();
        let edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(35.0, 36.0, 6.0)).unwrap();
        h.app.start("solid.move");
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![body("Body1")];
        type_values(&mut h, &[("y", distance)]);
        change_move(&mut h, |app, d| switch_type(app, d, ROTATE));
        let y = if distance.is_empty() { 36.0 } else { 51.0 };
        let Sel::Edge { body, index, .. } = edge else { panic!("{edge:?}") };
        pick_shown(&mut h, 1, Sel::Edge { body, index, point: Vec3::new(35.0, y, 6.0) });
        for angle in ["", "20 deg"] {
            type_values(&mut h, &[("angle", angle)]);
            h.frames_after_preview(2);
            assert!(lit_lines(&h, [Vec3::new(0.0, y, 6.0), Vec3::new(70.0, y, 6.0)]) > 0, "distance {distance:?}, angle {angle:?}");
        }
    }
}

/// #45987: after several changes of Move Type, an edge or face of the moved part picked into any
/// input is lit where OK puts it, also on a part in a moved and turned component. The edge's row
/// under the pointer lights it there too.
#[test]
fn picks_on_the_moved_part_are_lit_where_every_move_type_puts_them() {
    fn along(app: &SolveApp, d: &mut Dialog) {
        switch_type(app, d, TRANSLATE);
        switch_direction(app, d, true);
    }
    fn turned_to_an_edge(app: &SolveApp, d: &mut Dialog) {
        switch_type(app, d, ROTATE);
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
        begin_directions(app, d);
        d.inputs[4].items = vec![crate::dialogs::edge_sel(&app.session, Vec3::new(200.0, 5.0, 0.0)).unwrap()];
    }
    fn about_z(app: &SolveApp, d: &mut Dialog) {
        switch_type(app, d, ROTATE);
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    }
    fn to_a_point(app: &SolveApp, d: &mut Dialog) {
        switch_type(app, d, POINT_TO_POINT);
        d.inputs[2].items = vec![Sel::Vertex { body: "Post".into(), point: Vec3::new(200.0, 0.0, 0.0) }];
    }
    type Change = fn(&SolveApp, &mut Dialog);
    // The change, the input that takes the pick, the value typed after it, and whether it takes a face.
    let cases: [(&str, Change, usize, (&str, &str), bool); 7] = [
        ("Free Move's Pivot", |app, d| switch_type(app, d, FREE), 1, ("rx", "25 deg"), true),
        ("Translate's Along", along, 1, ("x", "7 mm"), true),
        ("Rotate's Axis", |app, d| switch_type(app, d, ROTATE), 1, ("angle", "20 deg"), false),
        ("Rotate's Pivot", about_z, 2, ("angle", "20 deg"), true),
        ("Rotate's From edge", turned_to_an_edge, 3, ("x", ""), false),
        ("Point to Point's From", to_a_point, 1, ("x", ""), true),
        ("Point to Position's Point", |app, d| switch_type(app, d, POINT_TO_POSITION), 1, ("x", "40 mm"), true),
    ];
    let mut wrong = Vec::new();
    for placed in [false, true] {
        for (name, change, input, value, takes_face) in &cases {
            for face in [false, true].into_iter().filter(|face| !face || *takes_face) {
                let what = format!(
                    "{name}, {} of a part {}",
                    if face { "face" } else { "edge" },
                    if placed { "in a placed component" } else { "in the design" }
                );
                let mut h = crate::scenario::Harness::new();
                h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [200, 0, 0], "body_name": "Post"})).unwrap();
                let moved = if placed {
                    let part = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
                    h.app.run("solid.box", json!({"length": 70, "width": 36, "height": 6, "body_name": "Plate"})).unwrap();
                    h.app.run("component.activate", json!({"component": "root"})).unwrap();
                    let at = json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "35 deg", "translate": [30, 20, 10]});
                    h.app.run("occurrence.move", at).unwrap();
                    occurrence(&[part])
                } else {
                    h.app.run("solid.box", json!({"length": 70, "width": 36, "height": 6, "body_name": "Plate"})).unwrap();
                    body("Plate")
                };
                let plate = |s: &solidcraft_engine::Session| {
                    let world = s.world_state().unwrap();
                    let b = world.bodies.iter().find(|b| b.name.starts_with("Plate")).unwrap();
                    (b.name.clone(), b.mesh())
                };
                let (on, mesh) = plate(&h.app.session);
                let length = |e: &[Vec3]| e[0].dist(*e.last().unwrap());
                let edge = mesh.edges.iter().position(|e| (length(e) - 70.0).abs() < 1e-6).unwrap();
                let side = mesh.edge_faces[edge][0] as usize;
                h.app.start("solid.move");
                h.app.dialog.as_mut().unwrap().inputs[0].items = vec![moved];
                type_values(&mut h, &[("y", "15 mm")]);
                change_move(&mut h, about_z);
                type_values(&mut h, &[("angle", "30 deg")]);
                change_move(&mut h, |app, d| switch_type(app, d, TRANSLATE));
                type_values(&mut h, &[("x", "5 mm")]);
                change_move(&mut h, change);
                let (_, so_far) = chained(&h.app).expect("the moves made so far");
                let mid = apply_point(&so_far, (mesh.edges[edge][0] + *mesh.edges[edge].last().unwrap()) * 0.5);
                let picked = if face { Sel::Face { body: on, index: side, point: mid } } else { Sel::Edge { body: on, index: edge, point: mid } };
                pick_shown(&mut h, *input, picked);
                if !value.1.is_empty() {
                    type_values(&mut h, &[*value]);
                }
                h.frames_after_preview(2);
                let d = h.app.dialog.clone().unwrap();
                let (_, whole) = chained(&h.app).expect("the whole move");
                assert!(whole != so_far, "{what}: the type makes a move of its own");
                let mut ok = h.app.session.scratch();
                for (command, params) in crate::dialogs::preview_commands(&h.app, &d).unwrap() {
                    ok.execute(&command, &params).unwrap();
                }
                let (_, after) = plate(&ok);
                if face {
                    let tris = crate::viewport::build_highlight(&h.app).merged().tris;
                    let at = |v: &[u8], i: usize| f64::from(f32::from_le_bytes(v[4 * i..4 * i + 4].try_into().unwrap()));
                    let lit: Vec<Vec3> = tris.chunks(crate::gpu::TRI_SIZE).map(|v| Vec3::new(at(v, 0), at(v, 1), at(v, 2))).collect();
                    let corners = after.triangles.iter().zip(&after.tri_face).filter(|(_, f)| **f as usize == side);
                    let corners: Vec<Vec3> = corners.flat_map(|(t, _)| after.tri(t).unwrap()).collect();
                    if corners.iter().any(|c| !lit.iter().any(|p| p.dist(*c) < 1e-3)) || lit.len() != corners.len() {
                        wrong.push(what);
                    }
                    continue;
                }
                let line = [after.edges[edge][0], *after.edges[edge].last().unwrap()];
                if lit_lines(&h, line) == 0 {
                    wrong.push(format!("{what}: not lit"));
                }
                // Under the pointer, the row's own highlight stands in for that of the pick.
                let kept = items(&d, *input)[0].clone();
                h.app.viewport.hover = crate::viewport::sel_hit(&h.app, &kept);
                h.app.dialog.as_mut().unwrap().list_hover = Some((*input, kept));
                if lit_lines(&h, line) == 0 {
                    wrong.push(format!("{what}: not lit from its row"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #8746: a pick on the moving body is made where the preview draws it, and is kept where the
/// current type's move starts from.
#[test]
fn a_pick_on_the_moved_body_is_taken_back_by_the_current_move() {
    let h = translated_box();
    let shown = Sel::Vertex { body: "Body1".into(), point: Vec3::new(30.0, 30.0, 10.0) };
    let kept = from_shown(&h.app, shown);
    assert_eq!(kept, Sel::Vertex { body: "Body1".into(), point: Vec3::new(20.0, 30.0, 10.0) });
    assert_eq!(shown_point(&h.app, "Body1", Vec3::new(20.0, 30.0, 10.0)), Vec3::new(30.0, 30.0, 10.0));
    let elsewhere = Sel::Vertex { body: "Other".into(), point: Vec3::new(30.0, 30.0, 10.0) };
    assert_eq!(from_shown(&h.app, elsewhere.clone()), elsewhere, "a pick on another body stays where it was made");
}

/// A woken point of the moved body shows and is picked where the preview draws the body, not
/// where the design keeps it.
#[test]
fn woken_points_of_the_moved_body_follow_the_preview() {
    let mut h = translated_box();
    let kept = Vec3::new(20.0, 30.0, 10.0);
    h.app.viewport.woken.points =
        vec![solidcraft_engine::snap::SnapPoint { at: kept, kind: solidcraft_engine::snap::SnapKind::Middle, body: "Body1".into() }];
    let shown: Vec<Vec3> = crate::snap_wake::shown(&h.app).into_iter().map(|(at, _)| at).collect();
    assert_eq!(shown, vec![Vec3::new(30.0, 30.0, 10.0)]);
    h.app.viewport.woken.points[0].body = "Other".into();
    let shown: Vec<Vec3> = crate::snap_wake::shown(&h.app).into_iter().map(|(at, _)| at).collect();
    assert_eq!(shown, vec![kept], "another body's point stays put");
}

/// The prefilled Free Move angles must re-make the turn the feature stored, whatever the axis:
/// recomposing them the way `step` does (Z, then Y, then X) gives the same rotation matrix.
#[test]
fn the_prefilled_angles_remake_the_stored_turn() {
    let cases = [
        // #9696: the turn a Free Move of 10 deg on each axis stores.
        (Vec3::new(0.5407162030609368, 0.6444004775717719, 0.5407162030609368), 16.7865_f64.to_radians()),
        (Vec3::X, std::f64::consts::PI),
        (Vec3::Y, std::f64::consts::FRAC_PI_2),
        (Vec3::new(0.0, 0.0, -1.0), 0.5),
        (Vec3::new(1.0, 2.0, 3.0).normalized().unwrap(), 0.7),
        (Vec3::new(-0.3, 0.8, -0.5).normalized().unwrap(), -1.2),
    ];
    for (axis, th) in cases {
        let (rx, ry, rz) = euler_from_axis_angle(axis, th);
        let r = gizmo::mul(&gizmo::mul(&gizmo::rotation(Vec3::Z, rz), &gizmo::rotation(Vec3::Y, ry)), &gizmo::rotation(Vec3::X, rx));
        let o = gizmo::rotation(axis, th);
        for i in 0..3 {
            for j in 0..3 {
                assert!((r[i][j] - o[i][j]).abs() < 1e-9, "axis {axis:?} angle {th}: {r:?} != {o:?}");
            }
        }
    }
}

/// The #9696 repro: a Free Move of 10 mm and 10 deg on each axis stores one turn about a
/// slanted axis; editing shows the stored translation and angles that make that turn again,
/// re-saving unchanged does not move the body, and zeroing every value brings it back.
#[test]
fn editing_a_free_move_shows_the_values_it_was_made_with() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let id = h
        .app
        .run(
            "solid.move",
            json!({
                "bodies": ["Body1"],
                "translate": ["9.729024 mm", "9.95222 mm", "10.327918 mm"],
                "axis": [0.5407162030609368, 0.6444004775717719, 0.5407162030609368],
                "angle": "16.7865 deg",
            }),
        )
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let bounds = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds();
    let before = bounds(&h);
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { x, y, z, rx, ry, rz, .. } = &d.kind else { panic!("not a move") };
    let shown = [len(&h.app, x).unwrap(), len(&h.app, y).unwrap(), len(&h.app, z).unwrap()];
    let want = [9.729024, 9.95222, 10.327918];
    assert!((Vec3::new(shown[0], shown[1], shown[2]) - Vec3::new(want[0], want[1], want[2])).len() < 1e-6, "translation {shown:?}");
    let angles = [ang(&h.app, rx).unwrap().to_degrees(), ang(&h.app, ry).unwrap().to_degrees(), ang(&h.app, rz).unwrap().to_degrees()];
    for a in angles {
        assert!((a - 10.0).abs() < 1e-3, "the stored turn shows as the angles it was made with, not {angles:?}");
    }
    assert!(d.extra.get("axis").is_none() && d.extra.get("angle").is_none(), "the turn is shown, not hidden in extra");
    // Re-saving the dialog unchanged must not move the body.
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = bounds(&h);
    assert!(
        (after.min - before.min).len() < 1e-4 && (after.max - before.max).len() < 1e-4,
        "re-saving unchanged must not move: {before:?} -> {after:?}"
    );
    // Zeroing every value brings the body back where it was before the move.
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    if let Kind::Move { x, y, z, rx, ry, rz, .. } = &mut d.kind {
        *x = "0".into();
        *y = "0".into();
        *z = "0".into();
        *rx = "0 deg".into();
        *ry = "0 deg".into();
        *rz = "0 deg".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let back = bounds(&h);
    assert!(
        (back.min - Vec3::ZERO).len() < 1e-6 && (back.max - Vec3::new(20.0, 20.0, 20.0)).len() < 1e-6,
        "zeroed values must undo the move: {back:?}"
    );
}

/// A move that only translates reopens in Translate with its expressions as typed, and saved
/// unchanged it still follows the parameter they name. It used to reopen in Free Move.
#[test]
fn editing_a_translation_reopens_in_translate_and_keeps_its_parameter() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.change", json!({"name": "gap", "expression": "10 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let id = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["gap", "0 mm", "0 mm"]})).unwrap()["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { mode, x, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((TYPES[*mode], x.as_str()), (TYPES[TRANSLATE], "gap"));
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    h.app.run("parameters.change", json!({"name": "gap", "expression": "25 mm"})).unwrap();
    let min_x = crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds().min.x;
    assert!((min_x - 25.0).abs() < 1e-6, "the move follows gap: {min_x}");
}

/// #32161: an edited move switched to Point to Point starts again from the body's original
/// place, so its From point is picked where the body stood before the move. A new Move window
/// switched the same way keeps the move made so far.
#[test]
fn an_edited_move_switched_to_point_to_point_starts_from_the_original_place() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let id = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["30 mm", "0 mm", "0 mm"]})).unwrap()["feature"].as_u64().unwrap();
    // A new window with a translation typed keeps it when it switches.
    let mut fresh = move_dialog(TRANSLATE);
    if let Kind::Move { x, .. } = &mut fresh.kind {
        *x = "30 mm".into();
    }
    switch_type(&h.app, &mut fresh, POINT_TO_POINT);
    assert!(chain(&fresh).is_some(), "a new window keeps the move made so far");
    // The edited move drops it, for Point to Point and for Point to Position.
    h.app.edit_feature(id);
    h.settle();
    let mut d = h.app.dialog.clone().unwrap();
    assert!(d.editing.is_some());
    let mut to_position = d.clone();
    switch_type(&h.app, &mut to_position, POINT_TO_POSITION);
    assert!(chain(&to_position).is_none(), "Point to Position starts from the original place too");
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    assert!(chain(&d).is_none(), "the edited move starts again from the original place");
    // A click on the body's corner where it stood before the move picks From there.
    h.app.dialog = Some(d);
    h.app.cam.distance = 200.0;
    h.settle();
    let corner = h.call("ui.at", json!({ "world": [20, 20, 20] }))["result"].clone();
    h.step(&json!({ "click": corner })).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    let from = &d.inputs[1].items;
    assert!(
        matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(Vec3::new(20.0, 20.0, 20.0)) < 1e-6),
        "From is the corner of the body in its original place: {from:?}"
    );
    // The corner goes to (70, 20, 20): 50 mm from the original place, not 50 mm further than the old move.
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(70.0, 20.0, 20.0) }];
    h.settle();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK closes the edit: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let min_x = crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds().min.x;
    assert!((min_x - 50.0).abs() < 1e-6, "the body is moved 50 mm from where it was made: {min_x}");
}

/// One Undo after OK on an edited move puts the old distance back and nothing else: the move and the
/// shell after it stay in the model, as History's marker is back where it was. So does an edit that
/// also gives the move a new name, for which OK runs two commands.
#[test]
fn undo_after_an_edited_move_keeps_the_features_after_it() {
    for name in [None, Some("Push")] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let id = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["5 mm", "0 mm", "0 mm"]})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("solid.shell", json!({"faces": [[25, 5, 20]], "thickness": "2 mm"})).unwrap();
        let before = serde_json::to_value(&*h.app.session.doc).unwrap();
        // 40 × 30 × 20 less the 36 × 26 × 18 hollow is 7,152 mm³, wherever the box stands.
        let stands_at = |h: &mut crate::scenario::Harness, x: f64| {
            let (min, max) = world_bounds(h, "Body1");
            near(min, Vec3::new(x, 0.0, 0.0));
            near(max, Vec3::new(x + 40.0, 30.0, 20.0));
            h.step(&json!({"expect": {"bodies": 1, "volume": 7152}})).unwrap();
        };
        stands_at(&mut h, 5.0);
        h.app.edit_feature(id);
        h.settle();
        if let Some(name) = name {
            h.app.dialog.as_mut().unwrap().extra.insert("feature_edit_name".into(), json!(name));
        }
        type_x(&mut h, "15 mm");
        press_ok(&mut h);
        assert!(h.app.dialog.is_none());
        stands_at(&mut h, 15.0);
        h.app.run("edit.undo", json!({})).unwrap();
        stands_at(&mut h, 5.0);
        assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before, "{name:?}: one Undo restores the design");
        h.app.run("edit.redo", json!({})).unwrap();
        stands_at(&mut h, 15.0);
    }
}

/// Free Move without a turn switched to Translate keeps X, Y and Z as typed: a parameter in them
/// still drives the move. They were folded into numbers, so the move stopped following it.
#[test]
fn free_move_to_translate_keeps_the_typed_expressions() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.change", json!({"name": "gap", "expression": "10 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut d = move_dialog(FREE);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    if let Kind::Move { x, y, .. } = &mut d.kind {
        *x = "gap".into();
        *y = "gap / 2".into();
    }
    switch_type(&h.app, &mut d, TRANSLATE);
    let Kind::Move { mode, x, y, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((TYPES[*mode], x.as_str(), y.as_str()), (TYPES[TRANSLATE], "gap", "gap / 2"));
    assert!(chain(&d).is_none(), "nothing folded into numbers");
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    h.app.run("parameters.change", json!({"name": "gap", "expression": "30 mm"})).unwrap();
    let min = crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds().min;
    assert!((min.x - 30.0).abs() < 1e-6 && (min.y - 15.0).abs() < 1e-6, "the move follows gap: {min:?}");
}

/// A move about a world axis keeps its angle expression in that axis's field.
#[test]
fn editing_a_move_about_a_world_axis_keeps_the_angle_expression() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let id = h
        .app
        .run("solid.move", json!({"bodies": ["Body1"], "translate": ["0", "0", "5 mm"], "axis": [0.0, 0.0, 1.0], "angle": "45 deg"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { rx, ry, rz, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((rx.as_str(), ry.as_str(), rz.as_str()), ("0 deg", "0 deg", "45 deg"));
}

/// #41684: an origin axis needs no picked edge to reopen in Rotate.
#[test]
fn editing_a_turn_about_an_origin_axis_reopens_in_rotate() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.change", json!({"name": "tent", "expression": "30 deg"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let origin = ["0 mm", "0 mm", "0 mm"];
    for axis in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
        let turn = json!({"bodies": ["Body1"], "axis": axis, "origin": origin, "angle": "-tent"});
        let id = h.app.run("solid.move", turn).unwrap()["feature"].as_u64().unwrap();
        let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        let Kind::Move { mode, angle, .. } = &d.kind else { panic!("not a move") };
        assert_eq!((*mode, angle.as_str()), (ROTATE, "-tent"), "axis {axis:?}");
        let p = edited(&h, &d);
        assert_eq!((&p["axis"], &p["origin"], &p["angle"]), (&json!(axis), &json!(origin), &json!("-tent")));
    }
}

/// A parameter can move a world-axis turn away from the origin after the edit.
#[test]
fn editing_a_world_axis_turn_keeps_a_zero_parameter_in_free_move() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.change", json!({"name": "gap", "expression": "0 mm"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    for field in ["translate", "origin"] {
        let mut turn = json!({"bodies": ["Body1"], "axis": [1, 0, 0], "origin": ["0 mm", "0 mm", "0 mm"], "angle": "30 deg"});
        turn[field] = json!(["gap", "0 mm", "0 mm"]);
        let id = h.app.run("solid.move", turn).unwrap()["feature"].as_u64().unwrap();
        let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
        assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }), "{field}");
        assert_eq!(edited(&h, &d)[field], json!(["gap", "0 mm", "0 mm"]));
    }
}

/// #17560: a turn about an edge's axis (not X, Y or Z) by a parameter reopens in Rotate with the
/// angle as typed and the stored axis and pivot, so saving it unchanged keeps the parameter and
/// the axis exactly; switching to another type then keeps the turn once.
#[test]
fn editing_a_turn_about_a_slanted_axis_keeps_its_axis_and_angle_expression() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.change", json!({"name": "tent", "expression": "30 deg"})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let axis = [0.1908089984809346, -0.9816271828442318, 0.0];
    let origin = ["133.69015 mm", "-0.32 mm", "0 mm"];
    let id =
        h.app.run("solid.move", json!({"bodies": ["Body1"], "origin": origin, "axis": axis, "angle": "-tent"})).unwrap()["feature"].as_u64().unwrap();
    let bounds = |h: &crate::scenario::Harness| crate::open_meshing::session_world(&h.app.session).body("Body1").unwrap().mesh().bounds();
    let moved = bounds(&h);
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { mode, angle, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((*mode, angle.as_str()), (ROTATE, "-tent"), "reopens in Rotate with the angle as typed");
    assert!(items(&d, 1).is_empty(), "no axis pick: the stored axis is kept");
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let [(_, redefine)] = commands.as_slice() else { panic!("one command: {commands:?}") };
    let p = &redefine["params"];
    assert_eq!((&p["angle"], &p["axis"], &p["origin"]), (&json!("-tent"), &json!(axis), &json!(origin)), "saved unchanged: {p}");
    // Switching to Translate keeps the turn made so far, once.
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    switch_type(&h.app, &mut d, TRANSLATE);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = bounds(&h);
    assert!((after.min - moved.min).len() < 1e-6 && (after.max - moved.max).len() < 1e-6, "turned once: {moved:?} -> {after:?}");
    // A translation that is zero only for now (a parameter) stays in Free Move, which keeps it.
    h.app.run("parameters.change", json!({"name": "gap", "expression": "0 mm"})).unwrap();
    let id = h
        .app
        .run("solid.move", json!({"bodies": ["Body1"], "translate": ["gap", "0 mm", "0 mm"], "origin": origin, "axis": axis, "angle": "-tent"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { mode, x, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((*mode, x.as_str()), (FREE, "gap"), "a translation a parameter drives is kept");
}

/// #17560 with #17974: a turn about a picked edge reopens in Rotate with the edge kept, even when
/// the edge runs along X, Y or Z, so saving it unchanged keeps the edge and the turn still follows
/// it when a move is dragged before it. Free Move dropped the edge.
#[test]
fn editing_a_turn_about_a_picked_edge_keeps_the_edge() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let about = json!({"edge": [40.0, 15.0, 10.0], "body": "Body1"});
    let turn = json!({"bodies": ["Body1"], "origin": ["40 mm", "0 mm", "10 mm"], "axis": [0.0, 1.0, 0.0], "angle": "10 deg", "about": about});
    let id = h.app.run("solid.move", turn).unwrap()["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let Kind::Move { mode, angle, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((*mode, angle.as_str()), (ROTATE, "10 deg"), "reopens in Rotate with the angle as typed");
    assert!(items(&d, 1).is_empty(), "no axis pick: the stored axis and edge are kept");
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let [(_, redefine)] = commands.as_slice() else { panic!("one command: {commands:?}") };
    assert_eq!(redefine["params"]["about"]["type"], "edge", "the edge goes back with the turn: {redefine}");
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    h.settle();
    let saved = serde_json::to_value(&h.app.session.doc.features.last().unwrap().kind).unwrap();
    assert_eq!(saved["rotate_about"]["type"], "edge", "saved unchanged, the edge is kept: {saved}");
    let turned = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    // A move along X dragged before the turn: the turn still follows the edge.
    h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [20, 0, 0]})).unwrap();
    let last = h.app.session.doc.features.last().unwrap().name.clone();
    h.app.run("timeline.reorder", json!({"feature": last, "position": 1})).unwrap();
    h.settle();
    let b = h.app.session.model.state().body("Body1").unwrap().mesh().bounds();
    assert!((b.min - (turned.min + Vec3::new(20.0, 0.0, 0.0))).len() < 1e-6, "{b:?} vs {turned:?}");
    assert!((b.max - (turned.max + Vec3::new(20.0, 0.0, 0.0))).len() < 1e-6, "{b:?} vs {turned:?}");
}

/// A design with a component `Part` holding a 20 mm cube at the origin, seen from above, with no
/// dialog open. Returns the harness and the part's placement.
fn part_harness() -> (crate::scenario::Harness, u64) {
    let mut h = crate::scenario::Harness::new();
    let made = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Peg"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.ui.show_browser = false;
    h.app.ui.show_timeline = false;
    h.app.set_origin_shown(false);
    h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
    (h, made["occurrence"].as_u64().unwrap())
}

/// Opens Move/Copy with the viewport in the Parts (`components`) or Bodies selection mode, Create
/// Copy ticked or not, then clicks the top of the cube. The mode is set first: Move/Copy's Object
/// starts from it, and then decides what a click picks.
fn click_cube_in_move(components: bool, copy: bool) -> (crate::scenario::Harness, u64) {
    let (mut h, occurrence) = part_harness();
    h.app.ui.pick_mode = if components { PickMode::Parts } else { PickMode::Bodies };
    h.app.start("solid.move");
    h.settle();
    if copy {
        h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
    }
    h.step(&json!({"click": {"world": [10, 10, 20]}})).unwrap();
    (h, occurrence)
}

#[test]
fn a_component_picked_with_create_copy_is_moved_as_a_component_copy() {
    let (h, occurrence) = click_cube_in_move(true, true);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![occurrence] }]);
    let p = crate::dialogs_move::params(&h.app, d).unwrap();
    assert_eq!(p["occurrences"], json!([[occurrence]]));
    assert_eq!(p["bodies"], json!([]));
    assert_eq!(p["copy"], json!(true));
}

#[test]
fn a_body_picked_with_create_copy_is_still_a_body_copy() {
    let (h, _) = click_cube_in_move(false, true);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Body { .. }]), "{:?}", d.inputs[0].items);
    let p = crate::dialogs_move::params(&h.app, d).unwrap();
    assert_eq!(p["bodies"].as_array().map(Vec::len), Some(1));
    assert!(p.get("occurrences").is_none());
    assert_eq!(p["copy"], json!(true));
}

/// Types `x` into the open Move/Copy dialog's X distance.
fn type_x(h: &mut crate::scenario::Harness, value: &str) {
    if let Some(Kind::Move { x, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = value.into();
    }
}

/// Clicks OK and waits for the move to be made.
fn press_ok(h: &mut crate::scenario::Harness) {
    // The form is drawn, so its OK is on screen.
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
    h.settle();
}

/// #32956: switching move types builds one transform. Apply must not carry it
/// over to the next move, even when the same body is picked again.
#[test]
fn apply_keeps_move_open_and_starts_a_separate_move() {
    let mut h = translated_box();
    let left = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap().min.x;
    let start = left(&h);
    let mut d = h.app.dialog.take().unwrap();
    // Translate to Free Move carries the 10 mm in X. By way of Rotate it is folded into the
    // move so far, so the 5 mm typed below is added to it.
    switch_type(&h.app, &mut d, ROTATE);
    switch_type(&h.app, &mut d, FREE);
    h.app.dialog = Some(d);
    type_x(&mut h, "5 mm");
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
    h.settle();
    assert!((left(&h) - start - 15.0).abs() < 1e-6);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }));
    assert_eq!(d.active, 0);
    assert!(d.inputs.iter().all(|input| input.items.is_empty()));
    d.inputs[0].items.push(body("Body1"));
    type_x(&mut h, "3 mm");
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert!((left(&h) - start - 18.0).abs() < 1e-6);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((left(&h) - start - 15.0).abs() < 1e-6);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!((left(&h) - start).abs() < 1e-6);
}

#[test]
fn apply_keeps_create_copy_and_cancel_leaves_the_copy_in_place() {
    let mut h = translated_box();
    h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
    h.settle();
    assert!(copies(h.app.dialog.as_ref().unwrap()));
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 2);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
}

/// Where the placement of `occurrence` is along X: the pending one while it is not captured.
fn placement_x(h: &crate::scenario::Harness, occurrence: u64) -> f64 {
    let captured = h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.transform).unwrap();
    h.app.session.pending_moves.get(&occurrence).copied().unwrap_or(captured)[3][0]
}

fn command_ids(h: &crate::scenario::Harness) -> Vec<String> {
    commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().into_iter().map(|(id, _)| id).collect()
}

#[test]
fn a_component_picked_without_create_copy_moves_its_placement() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::Occurrence { path: vec![occurrence] }]);
    assert_eq!(placements(d), vec![vec![occurrence]]);
    let p = params(&h.app, d).unwrap();
    assert_eq!(p["bodies"], json!([]), "its bodies don't move by a Move feature");
    assert!(p.get("occurrences").is_none() && p.get("copy").is_none());
    type_x(&mut h, "15 mm");
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(command_ids(&h), ["occurrence.move", "component.capture_position"], "Capture All Positions captures to timeline");
    assert_eq!(cmds[0].1["capture"], json!(false), "staged pending move then captured into CapturePosition");
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert!(h.app.session.pending_moves.is_empty(), "captured");
    assert!((placement_x(&h, occurrence) - 15.0).abs() < 1e-6, "{}", placement_x(&h, occurrence));
    assert_eq!(h.app.session.doc.features.len(), features + 1, "CapturePosition feature added to the timeline");
    assert!(matches!(h.app.session.doc.features.last().map(|f| &f.kind), Some(solidcraft_engine::doc::FeatureKind::CapturePosition { .. })));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.pending_moves.is_empty(), "one Undo takes the move back, not to a pending move");
    assert_eq!(h.app.session.doc.features.len(), features, "one Undo removes the CapturePosition feature");
    assert!(placement_x(&h, occurrence).abs() < 1e-9, "back where it was: {}", placement_x(&h, occurrence));
}

/// #42112: with Add to Timeline off a moved component keeps its new place and the timeline gets no entry. The tool
/// remembers the choice for the next move and for the Capture Position question, and one Undo takes the move back.
#[test]
fn a_move_is_kept_without_a_timeline_entry_when_add_to_timeline_is_off() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.frames(2);
    let option = |h: &crate::scenario::Harness| h.app.dialog.as_ref().unwrap().extra.get("capture_in_timeline").cloned();
    assert_eq!(option(&h), Some(json!(true)), "an entry by default, as before");
    h.step(&json!({"click": {"handle": "dialog:Add to Timeline"}})).unwrap();
    h.frames(2);
    assert_eq!((option(&h), h.app.preferences.capture_in_timeline), (Some(json!(false)), false), "the click is remembered");
    type_x(&mut h, "15 mm");
    assert_eq!(command_ids(&h), ["occurrence.move", "component.capture_position"]);
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    let stored = |h: &crate::scenario::Harness| h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform[3][0];
    assert!(h.app.dialog.is_none() && h.app.session.pending_moves.is_empty(), "nothing is left to ask about");
    assert!((stored(&h) - 15.0).abs() < 1e-9, "the design holds the new place: {}", stored(&h));
    assert_eq!(h.app.session.doc.features.len(), features, "no entry");

    // The question before a save or a joint keeps to the same choice.
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [5, 0, 0], "capture": false})).unwrap();
    h.app.start("solid.extrude");
    crate::browser::answer_capture(&mut h.app, "capture").unwrap();
    assert!(h.app.session.pending_moves.is_empty() && (stored(&h) - 20.0).abs() < 1e-9, "{}", stored(&h));
    assert_eq!(h.app.session.doc.features.len(), features, "no entry from the question either");
}

#[test]
fn unticking_capture_all_positions_leaves_the_component_move_pending() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.dialog.as_mut().unwrap().extra.insert("capture".into(), json!(false));
    type_x(&mut h, "15 mm");
    assert_eq!(command_ids(&h), ["occurrence.move"]);
    assert_eq!(commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1["capture"], json!(false));
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert!(h.app.session.pending_moves.contains_key(&occurrence), "pending until Capture Position");
    assert!((placement_x(&h, occurrence) - 15.0).abs() < 1e-6);
    let captured = h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
    assert!(captured[3][0].abs() < 1e-9, "the design keeps its placement until captured");
}

#[test]
fn a_component_neither_moved_nor_captured_just_closes() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.dialog.as_mut().unwrap().extra.insert("capture".into(), json!(false));
    assert!(nothing_to_run(&h.app, h.app.dialog.as_ref().unwrap()));
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "OK closes");
    assert!(h.app.session.pending_moves.is_empty() && placement_x(&h, occurrence).abs() < 1e-9);
}

#[test]
fn cancel_leaves_a_moved_component_where_it_was() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    type_x(&mut h, "15 mm");
    h.frames(2);
    assert!(h.app.session.pending_moves.is_empty(), "nothing moves until OK: the preview draws it");
    crate::dialogs::cancel(&mut h.app);
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert!(h.app.session.pending_moves.is_empty() && placement_x(&h, occurrence).abs() < 1e-9);
}

#[test]
fn the_preview_draws_a_moved_component_as_its_bodies_moved() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    type_x(&mut h, "15 mm");
    let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let [(id, p)] = cmds.as_slice() else { panic!("one solid.move: {cmds:?}") };
    assert_eq!(id, "solid.move", "the fast move preview draws it");
    let owned = h.app.session.occurrence_bodies(&[occurrence], true).unwrap();
    assert_eq!(p["bodies"], json!(owned));
    assert_eq!(p["translate"], json!(["15 mm", "0 mm", "0 mm"]));
}

/// [`part_harness`] with a second component `Other` (body `Pin`) and a body `Plate` at the root:
/// the harness, the part's placement and the other's.
fn two_parts_and_a_root_body() -> (crate::scenario::Harness, u64, u64) {
    let (mut h, part) = part_harness();
    let other = h.app.run("component.create", json!({"name": "Other", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [50, 0, 0], "body_name": "Pin"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Plate"})).unwrap();
    (h, part, other)
}

/// A pick into the open Move/Copy dialog, as a click in the view or the Browser makes it, then
/// a frame or two for the form.
fn pick(h: &mut crate::scenario::Harness, sel: Sel) {
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, sel);
    h.app.dialog = Some(d);
    h.frames(2);
}

fn picks(h: &crate::scenario::Harness) -> Vec<Sel> {
    h.app.dialog.as_ref().unwrap().inputs[0].items.clone()
}

fn object_of(h: &crate::scenario::Harness) -> usize {
    object(h.app.dialog.as_ref().unwrap())
}

fn occurrence(path: &[u64]) -> Sel {
    Sel::Occurrence { path: path.to_vec() }
}

fn body(name: &str) -> Sel {
    Sel::Body { name: name.into() }
}

#[test]
fn point_to_point_accepts_a_component_origin_from_the_browser() {
    let (mut h, _, other) = two_parts_and_a_root_body();
    h.app.run("occurrence.move", json!({"occurrence": other, "translate": [5, 7, 9]})).unwrap();
    h.app.run("component.capture_position", json!({})).unwrap();
    h.app.session.selection = vec![occurrence(&[other])];
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
        d.inputs = inputs(POINT_TO_POINT);
        d.inputs[0].items = vec![occurrence(&[other])];
        d.active = 1;
    }
    let name = solidcraft_engine::origins::key(&[other], "O");
    pick(&mut h, Sel::ConstructionPoint { name: name.clone(), feature: None });
    h.app.dialog.as_mut().unwrap().active = 2;
    pick(&mut h, Sel::Vertex { body: "Peg".into(), point: Vec3::new(20.0, 20.0, 20.0) });
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(sel_point(&h.app, d, d.inputs[1].items.first()), Some(Vec3::new(5.0, 7.0, 9.0)));
    let p = params(&h.app, d).expect("both points enable OK");
    let translate: [String; 3] = serde_json::from_value(p["translate"].clone()).unwrap();
    assert_eq!(translate.map(|v| len(&h.app, &v).unwrap()), [15.0, 13.0, 11.0]);
    assert_eq!(command_ids(&h), ["occurrence.move", "component.capture_position"]);
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.origin_point(&name), Some(Vec3::new(20.0, 20.0, 20.0)));
}

#[test]
fn opened_on_components_and_bodies_together_the_components_win() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    // A component, a body inside the other component, and a body at the root.
    h.app.session.selection = vec![occurrence(&[part]), body("Pin"), body("Plate")];
    h.app.start("solid.move");
    h.frames(2);
    assert_eq!(object_of(&h), OBJECT_COMPONENTS);
    assert_eq!(picks(&h), vec![occurrence(&[part]), occurrence(&[other])], "Pin stands for its component; the root body drops out");
    type_x(&mut h, "10 mm");
    assert_eq!(command_ids(&h), ["occurrence.move", "occurrence.move", "component.capture_position"], "no Move feature for a body");
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!((placement_x(&h, part) - 10.0).abs() < 1e-6 && (placement_x(&h, other) - 10.0).abs() < 1e-6);
    assert_eq!(h.app.session.doc.features.len(), features + 1, "one CapturePosition feature for the components; no Move feature for the root body");
    assert!(matches!(h.app.session.doc.features.last().map(|f| &f.kind), Some(solidcraft_engine::doc::FeatureKind::CapturePosition { .. })));
}

#[test]
fn the_first_input_is_selection_and_object_follows_what_is_picked() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    h.app.start("solid.move");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Selection");
    pick(&mut h, body("Plate"));
    assert_eq!(object_of(&h), OBJECT_BODIES);
    pick(&mut h, body("Plate"));
    assert!(picks(&h).is_empty(), "a second click takes it out");
    pick(&mut h, occurrence(&[part]));
    assert_eq!(object_of(&h), OBJECT_COMPONENTS, "with nothing picked, a component switches Object to Components");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Selection", "the label stays");
}

#[test]
fn with_bodies_picked_another_component_is_refused() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    h.app.start("solid.move");
    h.frames(2);
    pick(&mut h, body("Plate"));
    pick(&mut h, occurrence(&[part]));
    assert_eq!(picks(&h), vec![body("Plate")], "a component never joins a root body");
    assert_eq!(object_of(&h), OBJECT_BODIES);
    // Any body may join, a body inside a component too; the component that holds none of them
    // is still refused.
    pick(&mut h, body("Pin"));
    assert_eq!(picks(&h), vec![body("Plate"), body("Pin")]);
    pick(&mut h, occurrence(&[part]));
    assert_eq!(picks(&h), vec![body("Plate"), body("Pin")], "Part holds neither body");
    assert!(picks(&h).iter().all(|s| *s != occurrence(&[other])));
}

#[test]
fn picking_the_component_that_holds_a_picked_body_picks_the_whole_component() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    h.app.start("solid.move");
    h.frames(2);
    pick(&mut h, body("Peg"));
    assert_eq!(object_of(&h), OBJECT_BODIES);
    pick(&mut h, occurrence(&[part]));
    assert_eq!(picks(&h), vec![occurrence(&[part])], "the body gives way to its whole component");
    assert_eq!(object_of(&h), OBJECT_COMPONENTS);
}

#[test]
fn picking_a_nested_component_that_holds_a_picked_body_picks_it() {
    // A body two components deep: the click on its own component, not only the outer one, takes
    // the whole component.
    let mut h = crate::scenario::Harness::new();
    let outer = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Peg"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.start("solid.move");
    h.frames(2);
    pick(&mut h, body("Peg"));
    pick(&mut h, occurrence(&[outer, inner]));
    assert_eq!(picks(&h), vec![occurrence(&[outer, inner])]);
    assert_eq!(object_of(&h), OBJECT_COMPONENTS);
}

#[test]
fn a_shared_child_picked_through_two_copies_of_its_parent_moves_once() {
    // One occurrence (9) placed by two copies (1 and 2) of its parent: one placement move.
    let picked = [occurrence(&[1, 9]), occurrence(&[2, 9]), occurrence(&[3])];
    assert_eq!(placement_paths(&picked, false, false), vec![vec![1, 9], vec![3]]);
}

#[test]
fn with_components_picked_a_body_stands_for_its_component_and_a_root_body_is_refused() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    h.app.start("solid.move");
    h.frames(2);
    pick(&mut h, occurrence(&[part]));
    pick(&mut h, body("Plate"));
    assert_eq!(picks(&h), vec![occurrence(&[part])], "a root body never joins a component");
    pick(&mut h, body("Pin"));
    assert_eq!(picks(&h), vec![occurrence(&[part]), occurrence(&[other])], "Pin picks the component it is in");
    pick(&mut h, body("Pin"));
    assert_eq!(picks(&h), vec![occurrence(&[part])], "a click on a picked component's body takes the component out");
}

#[test]
fn choosing_the_object_turns_the_picks_into_that_kind() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    h.app.start("solid.move");
    h.frames(2);
    pick(&mut h, occurrence(&[part]));
    let mut d = h.app.dialog.take().unwrap();
    switch_object(&h.app, &mut d, OBJECT_BODIES);
    assert_eq!(d.inputs[0].items, vec![body("Peg")], "a component becomes the bodies it places");
    assert_eq!(object(&d), OBJECT_BODIES);
    switch_object(&h.app, &mut d, OBJECT_COMPONENTS);
    assert_eq!(d.inputs[0].items, vec![occurrence(&[part])], "and back to the component");
    d.inputs[0].items.push(body("Plate"));
    switch_object(&h.app, &mut d, OBJECT_COMPONENTS);
    assert_eq!(d.inputs[0].items, vec![occurrence(&[part])], "a root body has no component to become");
}

#[test]
fn move_copy_opens_on_selection() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    h.app.session.selection = vec![body("Plate")];
    h.app.start("solid.move");
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "a preselection keeps Selection active");
    crate::dialogs::cancel(&mut h.app);
    open_on_occurrence(&mut h.app, vec![part], false);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!((d.active, object(d)), (0, OBJECT_COMPONENTS), "opened on a component: Selection, Components");
}

#[test]
fn a_pasted_component_is_placed_not_copied() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    open_on_occurrence(&mut h.app, vec![part], true);
    let d = h.app.dialog.as_mut().unwrap();
    assert!(pasted(d));
    d.extra.insert("copy".into(), json!(true));
    assert!(!copies(d), "Create Copy has no say over a pasted component");
    assert_eq!(placements(d), vec![vec![part]], "it moves by its placement");
}

#[test]
fn revert_position_offers_and_puts_back_only_the_picked_components() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    for id in [part, other] {
        h.app.run("occurrence.move", json!({"occurrence": id, "translate": [5, 0, 0], "capture": false})).unwrap();
    }
    open_on_occurrence(&mut h.app, vec![part], false);
    assert_eq!(revertible(&h.app, h.app.dialog.as_ref().unwrap()), vec![part]);
    h.app.run("component.revert_position", json!({"occurrences": revertible(&h.app, h.app.dialog.as_ref().unwrap())})).unwrap();
    assert!(
        !h.app.session.pending_moves.contains_key(&part) && h.app.session.pending_moves.contains_key(&other),
        "the other component stays pending"
    );
    assert!(revertible(&h.app, h.app.dialog.as_ref().unwrap()).is_empty(), "nothing left to revert hides the button");
    open_on_occurrence(&mut h.app, vec![other], false);
    assert_eq!(revertible(&h.app, h.app.dialog.as_ref().unwrap()), vec![other]);
    let mut d = h.app.dialog.take().unwrap();
    switch_object(&h.app, &mut d, OBJECT_BODIES);
    assert!(revertible(&h.app, &d).is_empty(), "bodies have no position to revert");
}

#[test]
fn capture_all_positions_also_captures_the_components_moved_before() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    h.app.run("parameters.add", json!({"name": "dx", "expression": "5 mm"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": other, "translate": ["dx", 0, 0], "capture": false})).unwrap();
    open_on_occurrence(&mut h.app, vec![part], false);
    type_x(&mut h, "10 mm");
    assert_eq!(command_ids(&h), ["occurrence.move", "component.capture_position"]);
    press_ok(&mut h);
    assert!(h.app.session.pending_moves.is_empty(), "both captured");
    assert!((placement_x(&h, part) - 10.0).abs() < 1e-6 && (placement_x(&h, other) - 5.0).abs() < 1e-6);
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.features.last().unwrap().kind else {
        panic!("expected CapturePosition");
    };
    let other_move = moves.iter().find(|m| m.occurrence == other).expect("pre-existing pending move captured");
    assert_eq!(other_move.translate[0].as_ref(), "dx", "Capture All Positions must preserve pre-existing pending expr");
    // Ticked with nothing typed, OK still captures what is pending; with nothing pending it just
    // closes.
    h.app.run("occurrence.move", json!({"occurrence": other, "translate": [5, 0, 0], "capture": false})).unwrap();
    open_on_occurrence(&mut h.app, vec![part], false);
    assert_eq!(command_ids(&h), ["component.capture_position"]);
    press_ok(&mut h);
    assert!(h.app.session.pending_moves.is_empty());
    open_on_occurrence(&mut h.app, vec![part], false);
    assert!(nothing_to_run(&h.app, h.app.dialog.as_ref().unwrap()));
}

#[test]
fn a_body_hidden_while_it_moves_leaves_the_preview_but_still_moves() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    open_on_occurrence(&mut h.app, vec![part], false);
    type_x(&mut h, "15 mm");
    let drawn = |h: &crate::scenario::Harness| crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(drawn(&h)[0].1["bodies"], json!(["Peg"]));
    h.app.run("browser.visibility", json!({"visible": false, "items": ["Peg"]})).unwrap();
    assert!(drawn(&h).is_empty(), "nothing shown is left to preview");
    assert_eq!(command_ids(&h), ["occurrence.move", "component.capture_position"], "OK still moves it");
}

#[test]
fn the_browser_shows_what_moves_as_selected_and_a_click_takes_it_out() {
    let (mut h, part, _) = two_parts_and_a_root_body();
    h.app.ui.show_browser = true;
    open_on_occurrence(&mut h.app, vec![part], false);
    h.frames(3);
    assert!(picked(&h.app, &occurrence(&[part])), "its Browser row shows selected");
    assert!(h.app.session.selection.is_empty(), "the move holds the pick, not the selection");
    h.step(&json!({"click": {"handle": format!("row:occurrence:{part}")}})).unwrap();
    h.frames(2);
    assert!(picks(&h).is_empty(), "a click on the selected row takes it out of the move");
    assert!(!picked(&h.app, &occurrence(&[part])));
}

#[test]
fn move_coordinates_world_local_and_mass_keep_one_preview_and_undo() {
    use coordinates::*;
    let (mut h, part) = part_harness();
    h.app.run("occurrence.move", json!({"occurrence":part,"space":"world","to":{"position":[3,-1,8],"axis":[0,0,1],"angle":"90 deg"}})).unwrap();
    let start = h.app.session.occurrence_placement(&[part]).unwrap().world;
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, WORLD, ORIGIN_PIVOT);
    let t = super::triad(&h.app, &d).unwrap();
    assert!((t.center - Vec3::new(3., -1., 8.)).len() < 1e-8);
    assert!((t.frame[0] - Vec3::X).len() < 1e-8);
    assert!((angles(&h.app, &d).unwrap()[2].to_degrees() - 90.).abs() < 1e-8);
    set(&mut h.app, &mut d, LOCAL, ORIGIN_PIVOT);
    assert_eq!(d.primary().unwrap().0, "U");
    let t = super::triad(&h.app, &d).unwrap();
    assert!((t.frame[0] - Vec3::Y).len() < 1e-8);
    *d.primary().unwrap().2 = "10 mm".into();
    let moved = made(&h.app, &d).unwrap();
    assert!((apply_point(&moved, Vec3::ZERO) - Vec3::Y * 10.).len() < 1e-8);
    set(&mut h.app, &mut d, WORLD, MASS);
    assert!(!waiting(&d));
    let now = made(&h.app, &d).unwrap();
    assert!(!joints::placement_moved(&now, &moved));
    assert!((super::triad(&h.app, &d).unwrap().center - Vec3::new(-7., 19., 18.)).len() < 1e-6);
    h.app.dialog = Some(d);
    press_ok(&mut h);
    let placed = h.app.session.occurrence_placement(&[part]).unwrap().world;
    assert!(!joints::placement_moved(&placed, &mat_mul(&moved, &start)));
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(!joints::placement_moved(&start, &h.app.session.occurrence_placement(&[part]).unwrap().world));
}

#[test]
fn move_coordinates_reference_tracks_the_picked_occurrence_and_rejects_stale_values() {
    use coordinates::*;
    let (mut h, part, other) = two_parts_and_a_root_body();
    h.app.run("occurrence.move", json!({"occurrence":other,"space":"world","to":{"position":[4,8,2],"axis":[0,0,1],"angle":"90 deg"}})).unwrap();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, REFERENCE, ORIGIN_PIVOT);
    assert!(waiting(&d) && !can_edit_values(&h.app, &d));
    assert!(commands(&h.app, &d).is_err());
    d.pick(&h.app.session, occurrence(&[other]));
    set(&mut h.app, &mut d, REFERENCE, ORIGIN_PIVOT);
    assert!(!waiting(&d));
    assert_eq!(items(&d, 0), &[occurrence(&[part])]);
    assert_eq!(d.primary().unwrap().0, "X′");
    assert!((len(&h.app, d.primary().unwrap().2).unwrap() + 8.).abs() < 1e-8);
    *d.primary().unwrap().2 = "0 mm".into();
    assert!((super::triad(&h.app, &d).unwrap().center - Vec3::Y * 8.).len() < 1e-8);
    let before = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    assert!((commands(&h.app, &d).unwrap()[0].1["to_matrix"][7].as_f64().unwrap() - 8.).abs() < 1e-8);
    d.inputs[2].items.clear();
    assert!(commands(&h.app, &d).is_err());
    set(&mut h.app, &mut d, REFERENCE, ORIGIN_PIVOT);
    assert!(commands(&h.app, &d).is_err());
    assert_eq!(crate::dialogs::preview_commands(&h.app, &d).unwrap(), before);
    set(&mut h.app, &mut d, WORLD, ORIGIN_PIVOT);
    assert!((super::triad(&h.app, &d).unwrap().center - Vec3::Y * 8.).len() < 1e-8);
    d.inputs[0].items = vec![occurrence(&[other])];
    assert!(commands(&h.app, &d).is_err());
}

#[test]
fn move_coordinates_browser_origins_preserve_orientation_and_prior_steps() {
    use coordinates::*;
    let (mut h, part, other) = two_parts_and_a_root_body();
    h.app.run("joint.origin", json!({"name":"Seat","occurrence":0,"frame":{"origin":[30,10,5],"x":[0,1,0],"z":[0,0,1]}})).unwrap();
    h.app
        .run("occurrence.move", json!({"occurrence":other,"space":"world","to":{"position":[4,8,2],"axis":[0,0,1],"angle":"90 deg"},"capture":false}))
        .unwrap();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    let origin = |id| Sel::ConstructionPoint { name: solidcraft_engine::origins::key(&[id], "O"), feature: None };
    let placement = h.app.session.occurrence_placement(&[other]).unwrap().world;
    assert!(!joints::placement_moved(&picked_frame(&h.app, &d, &origin(other)).unwrap(), &placement));
    *d.primary().unwrap().2 = "12 mm".into();
    // Translate keeps the editable offsets. Switching to Rotate completes the translation.
    switch_type(&h.app, &mut d, ROTATE);
    switch_type(&h.app, &mut d, FREE);
    assert!(chain(&d).is_some());
    for pick in [origin(part), occurrence(&[part]), body("Peg")] {
        let m = picked_frame(&h.app, &d, &pick).unwrap();
        assert!((apply_point(&m, Vec3::ZERO) - Vec3::X * 12.).len() < 1e-8);
    }
    set(&mut h.app, &mut d, REFERENCE, ORIGIN_PIVOT);
    d.pick(&h.app.session, Sel::JointOrigin { name: "Seat".into() });
    set(&mut h.app, &mut d, REFERENCE, ORIGIN_PIVOT);
    assert!(!waiting(&d));
    assert_eq!(items(&d, 0), &[occurrence(&[part])]);
    assert!((len(&h.app, d.primary().unwrap().2).unwrap() + 10.).abs() < 1e-8);
    *d.primary().unwrap().2 = "0 mm".into();
    let target = commands(&h.app, &d).unwrap()[0].1["to_matrix"].clone();
    assert!((target[3].as_f64().unwrap() - 12.).abs() < 1e-8);
    assert!((target[7].as_f64().unwrap() - 10.).abs() < 1e-8);
}

#[test]
fn move_coordinates_independent_handles_focus_only_a_parallel_field() {
    use coordinates::*;
    use gizmo::Handle;
    for angle in [90, 30] {
        let (mut h, part) = part_harness();
        h.app
            .run(
                "occurrence.move",
                json!({"occurrence":part,"space":"world","to":{"position":[0,0,0],"axis":[0,0,1],"angle":format!("{angle} deg")}}),
            )
            .unwrap();
        open_on_occurrence(&mut h.app, vec![part], false);
        let mut d = h.app.dialog.take().unwrap();
        set(&mut h.app, &mut d, LOCAL, ORIGIN_PIVOT);
        d.extra.insert("move_handles".into(), json!(2));
        assert_eq!(handle_value_field(&h.app, &d, Handle::Axis(0)), (angle == 90).then_some(1));
        assert_eq!(handle_value_field(&h.app, &d, Handle::Ring(1)), (angle == 90).then_some(3));
        assert_eq!(handle_value_field(&h.app, &d, Handle::Ring(2)), Some(5));
        coordinates::drag(&h.app, &mut d, Drag { handle: Handle::Axis(0), change: Change::Translate(Vec3::X * 6.), started: true, done: true });
        let m = motion(&h.app, &d).unwrap();
        assert!((apply_point(&m, Vec3::ZERO) - Vec3::X * 6.).len() < 1e-8);
    }
}

#[test]
fn move_coordinates_follow_part_arrow_moves_along_y_in_the_original_fields() {
    use coordinates::*;
    use gizmo::Handle;
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, LOCAL, ORIGIN_PIVOT);
    let Kind::Move { rz, .. } = &mut d.kind else { panic!() };
    *rz = "90 deg".into();
    assert!((super::triad(&h.app, &d).unwrap().frame[0] - Vec3::X).len() < 1e-8);
    d.extra.insert("move_handles".into(), json!(3));
    let u = super::triad(&h.app, &d).unwrap().frame[0];
    assert!((u - Vec3::Y).len() < 1e-8);
    assert_eq!(handle_value_field(&h.app, &d, Handle::Axis(0)), Some(1));
    coordinates::drag(&h.app, &mut d, Drag { handle: Handle::Axis(0), change: Change::Translate(u * 10.), started: true, done: true });
    let Kind::Move { x, y, z, .. } = &d.kind else { panic!() };
    let uvw = [x, y, z].map(|v| len(&h.app, v).unwrap());
    assert!((Vec3::from(uvw) - Vec3::Y * 10.).len() < 1e-8);
    assert!((apply_point(&motion(&h.app, &d).unwrap(), Vec3::ZERO) - Vec3::Y * 10.).len() < 1e-8);
}

#[test]
fn move_coordinates_follow_part_ring_turns_about_the_rotated_u_axis() {
    use coordinates::*;
    use gizmo::Handle;
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, LOCAL, ORIGIN_PIVOT);
    d.extra.insert("move_handles".into(), json!(3));
    let turn = |axis, degrees: f64, started, done| Drag {
        handle: Handle::Ring(axis),
        change: Change::Rotate { axis, angle: degrees.to_radians() },
        started,
        done,
    };
    coordinates::drag(&h.app, &mut d, turn(2, 90., true, true));
    assert_eq!(handle_value_field(&h.app, &d, Handle::Ring(0)), Some(4));
    coordinates::drag(&h.app, &mut d, turn(0, 30., true, false));
    coordinates::drag(&h.app, &mut d, turn(0, 90., false, true));
    // W sent U to +Y. Turning about that axis sends W to +X and leaves U on +Y.
    let m = motion(&h.app, &d).unwrap();
    assert!((apply_vector(&m, Vec3::Z) - Vec3::X).len() < 1e-8);
    assert!((apply_vector(&m, Vec3::X) - Vec3::Y).len() < 1e-8);
    assert!((super::triad(&h.app, &d).unwrap().frame[2] - Vec3::X).len() < 1e-8);
}

#[test]
fn move_coordinates_repeated_ring_drags_start_at_the_unrounded_pose() {
    use coordinates::*;
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, LOCAL, ORIGIN_PIVOT);
    let step = 0.000123456789012345_f64.to_radians();
    for _ in 0..10 {
        coordinates::drag(
            &h.app,
            &mut d,
            Drag { handle: gizmo::Handle::Ring(2), change: Change::Rotate { axis: 2, angle: step }, started: true, done: true },
        );
    }
    set(&mut h.app, &mut d, WORLD, ORIGIN_PIVOT);
    let m = motion(&h.app, &d).unwrap();
    assert!((m[0][1] - (10. * step).det_sin()).abs() < 1e-15);
    if let Kind::Move { rz, .. } = &mut d.kind {
        *rz = "0 deg".into();
    }
    assert!(is_identity(&motion(&h.app, &d).unwrap()));
}

#[test]
fn move_coordinates_picked_edge_pivot_keeps_the_exact_end_fixed_through_a_ring_drag() {
    use coordinates::*;
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    let mut edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(10., 0., 0.)).unwrap();
    let middle = picked_frame(&h.app, &d, &edge).unwrap();
    assert!((apply_point(&middle, Vec3::ZERO) - Vec3::X * 10.).len() < 1e-7);
    if let Sel::Edge { point, .. } = &mut edge {
        *point = Vec3::new(19., 0., 0.);
    }
    set(&mut h.app, &mut d, WORLD, CUSTOM);
    d.pick(&h.app.session, edge);
    set(&mut h.app, &mut d, WORLD, CUSTOM);
    let pivot = Vec3::X * 20.;
    assert!((super::triad(&h.app, &d).unwrap().center - pivot).len() < 1e-7);
    for angle in [30_f64, 90.] {
        coordinates::drag(
            &h.app,
            &mut d,
            Drag {
                handle: gizmo::Handle::Ring(2),
                change: Change::Rotate { axis: 2, angle: angle.to_radians() },
                started: angle == 30.,
                done: angle == 90.,
            },
        );
    }
    let turn = made(&h.app, &d).unwrap();
    assert!((apply_point(&turn, pivot) - pivot).len() < 1e-7);
    assert!((apply_vector(&turn, Vec3::X) - Vec3::Y).len() < 1e-7);
    switch_type(&h.app, &mut d, TRANSLATE);
    assert!(!active(&d));
    assert!(!joints::placement_moved(&turn, &chain(&d).unwrap()));
}

#[test]
fn move_coordinates_pending_body_and_history_use_the_shown_placement() {
    let (mut h, part) = part_harness();
    h.app.run("occurrence.move", json!({"occurrence":part,"translate":[15,0,0],"capture":false})).unwrap();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    let frame = coordinates::picked_frame(&h.app, &d, &body("Peg")).unwrap();
    assert!((frame[3][0] - 15.).abs() < 1e-8);
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
    *d.primary().unwrap().2 = "22 mm".into();
    assert!((commands(&h.app, &d).unwrap()[0].1["to_matrix"][3].as_f64().unwrap() - 22.).abs() < 1e-8);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(commands(&h.app, &d).is_err());
    h.app.dialog = Some(d);
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(!coordinates::active(d));
    assert!(commands(&h.app, d).unwrap().is_empty());
}

#[test]
fn move_coordinates_repeat_and_abandoned_picks_cannot_replay_absolute_values() {
    let (mut h, part, other) = two_parts_and_a_root_body();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
    *d.primary().unwrap().2 = "30 mm".into();
    let mut abandoned = d.clone();
    coordinates::set(&mut h.app, &mut abandoned, coordinates::REFERENCE, coordinates::ORIGIN_PIVOT);
    assert!(coordinates::waiting(&abandoned));
    switch_type(&h.app, &mut abandoned, TRANSLATE);
    assert!(commands(&h.app, &abandoned).unwrap().is_empty());
    h.app.dialog = Some(d);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
    h.settle();
    assert!((placement_x(&h, part) - 30.).abs() < 1e-8);
    pick(&mut h, occurrence(&[other]));
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(items(d, 0), &[occurrence(&[other])]);
    assert!(commands(&h.app, d).unwrap().is_empty());
}

#[test]
fn move_coordinates_edge_endpoint_is_resolved_after_earlier_and_current_travel() {
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    d.extra.insert("chain".into(), json!(rigid(Vec3::X * 100., Vec3::ZERO, Vec3::Z, 0.)));
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
    *d.primary().unwrap().2 = "107 mm".into();
    h.app.dialog = Some(d);
    let mut edge = crate::dialogs::edge_sel(&h.app.session, Vec3::new(10., 0., 0.)).unwrap();
    if let Sel::Edge { point, .. } = &mut edge {
        *point = Vec3::X * 126.;
    }
    let stored = from_shown(&h.app, edge);
    let mut d = h.app.dialog.take().unwrap();
    let frame = coordinates::picked_frame(&h.app, &d, &stored).unwrap();
    assert!((apply_point(&frame, Vec3::ZERO) - Vec3::X * 120.).len() < 1e-8);
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::CUSTOM);
    d.pick(&h.app.session, stored);
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::CUSTOM);
    assert!((triad(&h.app, &d).unwrap().center - Vec3::X * 127.).len() < 1e-8);
}

#[test]
fn move_coordinates_world_keeps_xyz_rotation_order_and_translation() {
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
    if let Kind::Move { x, y, z, rx, ry, rz, .. } = &mut d.kind {
        [*x, *y, *z] = ["4 mm", "5 mm", "6 mm"].map(str::to_owned);
        [*rx, *ry, *rz] = ["17 deg", "-35 deg", "51 deg"].map(str::to_owned);
    }
    let expected = gizmo::turn_of([17.0f64, -35., 51.].map(f64::to_radians), gizmo::ANGLE_ORDER);
    let m = made(&h.app, &d).unwrap();
    assert_turn(&m, &expected);
    assert!((apply_point(&m, Vec3::ZERO) - Vec3::new(4., 5., 6.)).len() < 1e-8);
}

#[test]
fn move_coordinates_parent_compensates_a_turned_container() {
    use coordinates::*;
    let mut h = crate::scenario::Harness::new();
    let outer = h.app.run("component.create", json!({"name":"Frame","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Peg"})).unwrap();
    h.app.run("component.activate", json!({"component":"root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":outer,"axis":[0,0,1],"angle":"90 deg"})).unwrap();
    open_on_occurrence(&mut h.app, vec![outer, inner], false);
    let mut d = h.app.dialog.take().unwrap();
    set(&mut h.app, &mut d, PARENT, ORIGIN_PIVOT);
    *d.primary().unwrap().2 = "10 mm".into();
    h.app.dialog = Some(d);
    press_ok(&mut h);
    let world = h.app.session.occurrence_placement(&[outer, inner]).unwrap().world;
    assert!((apply_point(&world, Vec3::ZERO) - Vec3::Y * 10.).len() < 1e-7);
}

#[test]
fn a_child_in_a_turned_component_moves_along_the_worlds_axes() {
    let mut h = crate::scenario::Harness::new();
    let outer = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    let inner = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Peg"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": outer, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    let path = vec![outer, inner];
    let centre = |h: &crate::scenario::Harness| {
        let world = crate::open_meshing::session_world(&h.app.session);
        let names = h.app.session.occurrence_bodies(&path, true).unwrap();
        names.iter().filter_map(|n| world.body(n)).fold(solidcraft_engine::geom::Aabb3::EMPTY, |bb, b| bb.union(&b.mesh().bounds())).center()
    };
    let before = centre(&h);
    open_on_occurrence(&mut h.app, path.clone(), false);
    assert_eq!(placements(h.app.dialog.as_ref().unwrap()), vec![path.clone()]);
    type_x(&mut h, "10 mm");
    press_ok(&mut h);
    let moved = centre(&h) - before;
    assert!((moved.x - 10.0).abs() < 1e-6 && moved.y.abs() < 1e-6 && moved.z.abs() < 1e-6, "moved by {moved:?}, not along world X");
}

#[test]
fn the_browser_move_opens_move_copy_on_the_component() {
    let (mut h, occurrence) = part_harness();
    let target = crate::context_menu::Target::Occurrence { path: vec![occurrence] };
    let item = crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "ui.moveOccurrence").expect("the Browser offers Move/Copy");
    crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
    let d = h.app.dialog.as_ref().expect("Move/Copy opens");
    assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }));
    assert_eq!(placements(d), vec![vec![occurrence]]);
}

#[test]
fn move_copy_moves_selected_placements_from_ribbon() {
    assert_move_copy_moves_selected_placements(|app, _| app.start("solid.move"));
}

#[test]
fn move_copy_moves_selected_placements_from_browser() {
    assert_move_copy_moves_selected_placements(|app, clicked| {
        let target = crate::context_menu::Target::Occurrence { path: vec![clicked] };
        let item = crate::context_menu::items(app, &target).into_iter().find(|item| item.id == "ui.moveOccurrence").unwrap();
        crate::context_menu::run_item(app, &item, egui::Pos2::ZERO);
    });
}

fn assert_move_copy_moves_selected_placements(open: impl Fn(&mut crate::SolveApp, u64)) {
    let (mut h, first) = part_harness();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[50,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    let third = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[100,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":first,"translate":[5,0,0],"capture":false})).unwrap();

    let selected = vec![occurrence(&[first]), occurrence(&[second])];
    h.app.run("select.set", json!({"items":selected})).unwrap();
    open(&mut h.app, second);
    assert!(h.app.tree.capture_prompt.is_none(), "Move/Copy can continue from a pending position");
    assert_eq!(picks(&h), selected);
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(h.app.session.selection, selected);

    open(&mut h.app, second);
    type_x(&mut h, "10 mm");
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert!((placement_x(&h, first) - 15.0).abs() < 1e-6);
    assert!((placement_x(&h, second) - 60.0).abs() < 1e-6);
    assert!((placement_x(&h, third) - 100.0).abs() < 1e-6);
}

#[test]
fn a_component_picked_before_create_copy_is_ticked_is_copied_as_a_component() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
    let p = crate::dialogs_move::params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(p["occurrences"], json!([[occurrence]]));
    let placements = h.app.session.doc.occurrences.len();
    h.app.session.execute("solid.move", &p).unwrap();
    assert_eq!(h.app.session.doc.occurrences.len(), placements + 1, "OK copies the component");
}

#[test]
fn editing_a_move_never_takes_a_component_pick() {
    // An existing move of another body is edited, and the component is clicked in the Parts mode.
    let (mut h, _) = part_harness();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "Plate"})).unwrap();
    let moved = h.app.run("solid.move", json!({"bodies": ["Plate"], "translate": [0, 0, 5]})).unwrap()["feature"].as_u64().unwrap();
    h.app.dialog = Some(crate::dialogs::for_feature(&h.app, moved, None).unwrap());
    h.settle();
    h.app.ui.pick_mode = PickMode::Parts;
    h.step(&json!({"click": {"world": [10, 10, 20]}})).unwrap();
    let items = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert!(items.iter().any(|s| matches!(s, Sel::Body { name } if name == "Peg")), "the click picks the body: {items:?}");
    assert!(!items.iter().any(|s| matches!(s, Sel::Occurrence { .. })), "an edited move's picks stay bodies: {items:?}");
}

#[test]
fn selected_components_are_copied_when_create_copy_is_ticked_after_them() {
    // One selected placement opens Move/Copy on it (`open_on_occurrence`), so two are selected here.
    let (mut h, first) = part_harness();
    let second = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [50, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.session.selection = vec![Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }];
    h.app.start("solid.move");
    let picked = vec![Sel::Occurrence { path: vec![first] }, Sel::Occurrence { path: vec![second] }];
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
    let p = crate::dialogs_move::params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(p["bodies"], json!([]), "without a copy the components move by their placements");
    assert!(p.get("occurrences").is_none());
    assert_eq!(placements(h.app.dialog.as_ref().unwrap()), vec![vec![first], vec![second]]);
    h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
    let p = crate::dialogs_move::params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(p["occurrences"], json!([[first], [second]]));
}

/// A 60 × 40 × 10 plate with a Ø8 hole at (45, 20), Point to Point picking From.
fn holed_plate_picking_from() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"})).unwrap();
    h.app.cam.distance = 160.0;
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h
}

/// Hovering a hole's rim wakes its centre (#5912): a click there, in the hole's empty middle,
/// picks the centre exactly.
#[test]
fn hovering_a_rim_wakes_its_centre_for_a_click() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    let centre = Vec3::new(45.0, 20.0, 10.0);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(centre) < 1e-6), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [45, 20, 10] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { body, point }] if body == "Body1" && point.dist(centre) < 1e-6), "{from:?}");
}

/// Hovering another edge puts the woken points to sleep and wakes its own: a straight edge's
/// middle is picked from further away than the edge itself is.
#[test]
fn another_edge_wakes_its_own_points_and_the_rest_sleep() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    h.step(&json!({ "move": { "world": [20, 0, 10] } })).unwrap();
    let woken: Vec<Vec3> = h.app.viewport.woken.points.iter().map(|p| p.at).collect();
    assert!(!woken.iter().any(|p| p.dist(Vec3::new(45.0, 20.0, 10.0)) < 1e-6), "the rim's centre sleeps: {woken:?}");
    let middle = Vec3::new(30.0, 0.0, 10.0);
    assert!(woken.iter().any(|p| p.dist(middle) < 1e-6), "{woken:?}");
    // 12 points below the middle: past an edge's reach, within a woken point's.
    let at = h.call("ui.at", json!({ "world": [30, 0, 10] }))["result"].clone();
    let below = json!([at[0].as_f64().unwrap(), at[1].as_f64().unwrap() + 12.0]);
    h.step(&json!({ "click": below })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(middle) < 1e-6), "{from:?}");
}

/// A woken point hidden behind a face is not picked, like a vertex there: the click takes the
/// face in front of it.
#[test]
fn a_woken_point_behind_a_face_is_not_picked() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    let hidden = Vec3::new(20.0, 20.0, 0.0);
    h.app.viewport.woken.points.push(solidcraft_engine::snap::SnapPoint {
        at: hidden,
        kind: solidcraft_engine::snap::SnapKind::Middle,
        body: String::new(),
    });
    h.step(&json!({ "click": { "world": [20, 20, 0] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(!matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(hidden) < 1e-6), "{from:?}");
}

/// A woken point of a body hidden since it woke is neither shown nor picked.
#[test]
fn woken_points_of_a_hidden_body_sleep() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(!crate::snap_wake::shown(&h.app).is_empty(), "{:?}", h.app.viewport.woken);
    h.app.session.visibility.hidden_bodies.push("Body1".into());
    assert!(crate::snap_wake::shown(&h.app).is_empty(), "{:?}", h.app.viewport.woken);
}

/// Move's points don't take a sketch line, but hovering one wakes its middle, which they take.
#[test]
fn a_sketch_line_wakes_its_middle_for_move() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[60, 0], [80, 0]], "ids": ["l"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h.step(&json!({ "move": { "world": [65, 0, 0] } })).unwrap();
    let middle = Vec3::new(70.0, 0.0, 0.0);
    assert!(
        h.app.viewport.woken.points.iter().any(|p| p.at.dist(middle) < 1e-6),
        "hover {:?} woken {:?}",
        h.app.viewport.hover,
        h.app.viewport.woken
    );
    h.step(&json!({ "click": { "world": [70, 0, 0] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(middle) < 1e-6), "{from:?}");
}

/// Crossing a face on the way from a rim to its centre keeps the centre awake: only another
/// edge or curve puts a rim's points to sleep.
#[test]
fn crossing_a_face_keeps_a_rims_centre_awake() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    h.step(&json!({ "move": { "world": [53, 24, 10] } })).unwrap();
    assert!(matches!(h.app.viewport.hover, Some(crate::viewport::Hit::Face { .. })), "{:?}", h.app.viewport.hover);
    let centre = Vec3::new(45.0, 20.0, 10.0);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(centre) < 1e-6), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [45, 20, 10] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(centre) < 1e-6), "{from:?}");
}

/// Crossing a second face of the rim's body replaces all the first face's points; the rim's
/// stay.
#[test]
fn a_second_crossed_face_replaces_the_firsts_points() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(matches!(h.app.viewport.woken.item, Some(Sel::Edge { .. })), "{:?}", h.app.viewport.woken);
    let rim_centre = Vec3::new(45.0, 20.0, 10.0);
    let st = h.app.session.world_state().unwrap();
    let b = st.body("Body1").unwrap();
    let tol = (b.body.size() * 2e-3).max(1e-3);
    let flat: Vec<_> = b.body.faces(tol).unwrap().into_iter().filter(|f| f.plane_normal.is_some()).collect();
    let top = flat.iter().find(|f| (f.centroid.z - 10.0).abs() < 1e-6).unwrap();
    let side = flat.iter().find(|f| f.centroid.x.abs() < 1e-6).unwrap();
    let has = |h: &crate::scenario::Harness, at: Vec3| h.app.viewport.woken.points.iter().any(|p| p.at.dist(at) < 1e-6);
    // A face's snap centre is its area centre from the snap's own tessellation, so it is only
    // near the centroid of `faces` (a holed face differs by a few thousandths).
    let has_centre = |h: &crate::scenario::Harness, at: Vec3| {
        h.app.viewport.woken.points.iter().any(|p| p.kind == solidcraft_engine::snap::SnapKind::FaceCentre && p.at.dist(at) < 0.05)
    };
    for (face, gone) in [(top, None), (side, Some(top.centroid))] {
        h.app.viewport.hover = Some(crate::viewport::Hit::Face { body: "Body1".into(), index: face.index, point: face.centroid });
        crate::snap_wake::update(&mut h.app, &[], false, None);
        assert!(has(&h, rim_centre), "the rim's centre stays: {:?}", h.app.viewport.woken);
        assert!(has_centre(&h, face.centroid), "the face's centre wakes: {:?}", h.app.viewport.woken);
        if let Some(at) = gone {
            assert!(!has_centre(&h, at), "the first face's centre sleeps: {:?}", h.app.viewport.woken);
        }
    }
}

/// A face of another body is not on the way to the rim's centre: it sleeps the rim's points
/// and wakes its own centre.
#[test]
fn a_face_of_another_body_sleeps_a_rims_points() {
    let mut h = holed_plate_picking_from();
    h.app.run("solid.box", json!({"corner": [70, 0, 0], "length": 20, "width": 20, "height": 10})).unwrap();
    h.settle();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(matches!(h.app.viewport.woken.item, Some(Sel::Edge { .. })), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "move": { "world": [76, 6, 10] } })).unwrap();
    assert!(matches!(&h.app.viewport.woken.item, Some(Sel::Face { body, .. }) if body != "Body1"), "{:?}", h.app.viewport.woken);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(Vec3::new(80.0, 10.0, 10.0)) < 1e-6), "{:?}", h.app.viewport.woken);
}

/// A woken point of a sketch hidden since it woke is neither shown nor picked.
#[test]
fn woken_points_of_a_hidden_sketch_sleep() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[60, 0], [80, 0]], "ids": ["l"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h.step(&json!({ "move": { "world": [65, 0, 0] } })).unwrap();
    let Some(Sel::ExternalSketchCurve { sketch, .. }) = h.app.viewport.woken.item.clone() else { panic!("{:?}", h.app.viewport.woken) };
    assert!(!crate::snap_wake::shown(&h.app).is_empty());
    h.app.session.visibility.hidden_sketches.push(sketch);
    assert!(crate::snap_wake::shown(&h.app).is_empty(), "{:?}", h.app.viewport.woken);
}

/// An edit sleeps the woken points, even with nothing under the pointer: a point the design no
/// longer offers is not shown or picked.
#[test]
fn an_edit_sleeps_the_woken_points() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(!h.app.viewport.woken.points.is_empty(), "{:?}", h.app.viewport.woken);
    h.app.run("solid.box", json!({"corner": [200, 200, 0], "length": 5, "width": 5, "height": 5})).unwrap();
    // Nothing under the pointer now: the points woken before the edit sleep all the same.
    h.app.viewport.hover = None;
    crate::snap_wake::update(&mut h.app, &[], false, None);
    assert!(h.app.viewport.woken.points.is_empty(), "{:?}", h.app.viewport.woken);
}

/// A move dialog with a sketch line off the box: its middle is woken by hovering the line.
fn box_and_sketch_line(point: Option<[f64; 2]>) -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[60, 0], [80, 0]], "ids": ["l"]})).unwrap();
    if let Some(p) = point {
        h.app.run("sketch.point", json!({"point": p, "id": "q"})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.cam.distance = 200.0;
    h.settle();
    h
}

/// Free Move's Pivot doesn't take a sketch point (Point to Point's From and To do, #14473): one
/// beside a line's woken middle no longer hides the middle, which a click there picks.
#[test]
fn a_point_the_input_doesnt_take_leaves_the_woken_middle() {
    let mut h = box_and_sketch_line(Some([70.3, 0.0]));
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(FREE, &h.app.session.doc);
    d.inputs = inputs(FREE);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h.step(&json!({ "move": { "world": [65, 0, 0] } })).unwrap();
    let middle = Vec3::new(70.0, 0.0, 0.0);
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(middle) < 1e-6), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [70.2, 0, 0] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(middle) < 1e-6), "{from:?}");
}

/// Align takes sketch points: a sketch point on a line's woken middle stays the sketch point.
#[test]
fn a_sketch_point_on_a_woken_middle_stays_the_sketch_point() {
    let mut h = box_and_sketch_line(Some([70.0, 0.0]));
    h.app.start("solid.align");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.active = 1;
    }
    h.step(&json!({ "move": { "world": [65, 0, 0] } })).unwrap();
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(Vec3::new(70.0, 0.0, 0.0)) < 1e-6), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [70, 0, 0] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::SketchPoint { .. }]), "{from:?}");
}

/// On a body the Move dialog has already moved (30 mm along X by Translate, then Point to Point),
/// the woken points show and are picked where the preview draws the body, not where the model
/// has it; a click on one is kept where Point to Point starts from, as a pick of the body is.
#[test]
fn a_moved_bodys_woken_points_show_where_it_is_drawn() {
    let mut h = holed_plate_picking_from();
    let mut d = h.app.dialog.take().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    if let Kind::Move { x, .. } = &mut d.kind {
        *x = "30 mm".into();
    }
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    h.app.dialog = Some(d);
    let (model, drawn) = (Vec3::new(45.0, 20.0, 10.0), Vec3::new(75.0, 20.0, 10.0));
    h.step(&json!({ "move": { "world": [79, 20, 10] } })).unwrap();
    assert!(h.app.viewport.woken.points.iter().any(|p| p.at.dist(model) < 1e-6), "the moved rim wakes the centre: {:?}", h.app.viewport.woken);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let screen = |p: Vec3| proj.to_screen(p).unwrap();
    let hits = crate::snap_wake::hits(&h.app, &proj, screen(drawn));
    assert!(matches!(hits.first(), Some((_, crate::viewport::Hit::Vertex { point, .. }, _)) if point.dist(drawn) < 1e-6), "{hits:?}");
    assert!(crate::snap_wake::hits(&h.app, &proj, screen(model)).is_empty(), "nothing where the model has the plate");
    // The selection distance that is set decides how near the pointer must be (#42042).
    for (distance, reach) in [(3.0, 8.0), (6.0, 16.0), (12.0, 32.0_f32)] {
        h.app.preferences.selection_distance = distance;
        let near = |pixels: f32| {
            let hits = crate::snap_wake::hits(&h.app, &proj, screen(drawn) + egui::vec2(pixels, 0.0));
            hits.iter().any(|(_, hit, _)| matches!(hit, crate::viewport::Hit::Vertex { point, .. } if point.dist(drawn) < 1e-6))
        };
        assert_eq!((near(reach - 0.5), near(reach + 0.5)), (true, false), "a woken point at {distance} pixels");
    }
    h.app.preferences.selection_distance = 6.0;
    h.step(&json!({ "click": { "world": [75, 20, 10] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { body, point }] if body == "Body1" && point.dist(drawn) < 1e-6), "{from:?}");
}
/// A vertex of another body nearer the pointer than a woken point is the one hovered and picked,
/// and puts the woken points to sleep, even within the few pixels where a woken point wins over
/// the edge it lies on.
#[test]
fn another_bodys_vertex_nearer_than_a_woken_point_wins() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    let centre = Vec3::new(45.0, 20.0, 10.0);
    assert!(woken_has(&h, centre), "the rim wakes its centre: {:?}", h.app.viewport.woken);
    // A small box in the hole, the corner of its top two pixels from the woken centre on screen.
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let screen = |p: Vec3| proj.to_screen(p).unwrap();
    let per_mm = f64::from(screen(centre + Vec3::X).distance(screen(centre)));
    let corner = centre + Vec3::X * (2.0 / per_mm);
    assert!(f64::from(screen(corner).distance(screen(centre))) < f64::from(crate::snap_wake::ON), "within a woken point's own reach");
    h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [corner.x, corner.y, 9], "operation": "new"})).unwrap();
    h.step(&json!({ "move": { "world": [corner.x, corner.y, corner.z] } })).unwrap();
    assert!(
        matches!(&h.app.viewport.hover, Some(crate::viewport::Hit::Vertex { body, point }) if body == "Body2" && point.dist(corner) < 1e-6),
        "{:?}",
        h.app.viewport.hover
    );
    assert!(h.app.viewport.woken.points.is_empty(), "the other body's vertex puts them to sleep: {:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [corner.x, corner.y, corner.z] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { body, point }] if body == "Body2" && point.dist(corner) < 1e-6), "{from:?}");
}

/// Snap points are on by default; with the preference off, hovering a rim wakes nothing and a
/// click in the hole's middle picks nothing there, as before (#5912).
#[test]
fn snap_points_are_on_by_default_and_sleep_with_the_preference_off() {
    assert!(crate::prefs::Prefs::default().snap_points, "on by default");
    let mut h = holed_plate_picking_from();
    h.app.preferences.snap_points = false;
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(h.app.viewport.woken.points.is_empty(), "{:?}", h.app.viewport.woken);
    h.step(&json!({ "click": { "world": [45, 20, 10] } })).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    let centre = Vec3::new(45.0, 20.0, 10.0);
    assert!(!from.iter().any(|s| matches!(s, Sel::Vertex { point, .. } if point.dist(centre) < 1e-6)), "{from:?}");
}

/// An input that doesn't take snap points (Rotate's axis) wakes none.
#[test]
fn an_axis_input_wakes_no_points() {
    let mut h = holed_plate_picking_from();
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(ROTATE, &h.app.session.doc);
    d.inputs = inputs(ROTATE);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    assert!(h.app.viewport.woken.points.is_empty(), "{:?}", h.app.viewport.woken);
}

/// Construct Point takes snap points (#11228): a hole's centre, clicked in its empty middle,
/// is saved as the centre of the hole's rim, not as the nearest vertex.
#[test]
fn construct_point_saves_a_snapped_centre_as_a_reference() {
    let mut h = holed_plate_picking_from();
    h.app.dialog = None;
    h.app.start("construct.point.vertex");
    h.step(&json!({ "move": { "world": [49, 20, 10] } })).unwrap();
    h.step(&json!({ "click": { "world": [45, 20, 10] } })).unwrap();
    h.step(&json!({ "click": { "handle": "dialog:OK" } })).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let f = h.app.session.doc.features.last().unwrap();
    let saved = serde_json::to_value(&f.kind).unwrap();
    assert_eq!(saved["def"]["point"]["type"], "snap", "{saved}");
    assert_eq!(saved["def"]["point"]["kind"], "centre", "{saved}");
    let at = solidcraft_engine::view::construction_points(&h.app.session).into_iter().map(|p| p.2).next().unwrap();
    assert!(at.dist(Vec3::new(45.0, 20.0, 10.0)) < 1e-6, "{at:?}");
}

/// Offset Plane's Through point takes an edge's middle (#11228); reopened, OK keeps the saved
/// reference, and with the point removed the plane goes back to its distance.
#[test]
fn offset_plane_through_a_snapped_middle_keeps_it_when_edited() {
    use solidcraft_engine::snap::{SnapKind, SnapPoint};
    let mut h = holed_plate_picking_from();
    h.app.dialog = None;
    h.app.start("construct.plane.offset");
    h.frames(1);
    let middle = Vec3::new(30.0, 0.0, 10.0);
    let edge = Sel::Edge { body: "Body1".into(), index: 0, point: Vec3::new(20.0, 0.0, 10.0) };
    h.app.viewport.snapped = vec![(edge, SnapPoint { at: middle, kind: SnapKind::Middle, body: "Body1".into() })];
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Plane { name: "XY".into(), feature: None }];
    d.inputs[1].items = vec![Sel::Vertex { body: "Body1".into(), point: middle }];
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["through"]["type"], "snap", "{:?}", commands);
    h.step(&json!({ "key": "Enter" })).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    h.frames(3);
    let (id, _, pl) = solidcraft_engine::view::construction_planes(&h.app.session).into_iter().next().expect("the plane");
    assert!((pl.origin.z - 10.0).abs() < 1e-6, "{pl:?}");
    let saved = serde_json::to_value(&h.app.session.doc.feature(id).unwrap().kind).unwrap();
    assert_eq!(saved["plane"]["point"]["kind"], "middle", "{saved}");
    // Reopened, nothing remembered: the saved reference is kept as it is.
    h.app.viewport.snapped.clear();
    let mut reopened = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let commands = crate::dialogs::apply_commands(&h.app, &reopened).unwrap();
    assert_eq!(commands[0].1["params"]["through"]["kind"], "middle", "{:?}", commands);
    reopened.inputs[1].items.clear();
    let commands = crate::dialogs::apply_commands(&h.app, &reopened).unwrap();
    assert!(commands[0].1["params"]["through"].is_null(), "{:?}", commands);
}

/// A pointer hover of the plate's face at `p`, as the viewport finds it.
fn face_hit(h: &crate::scenario::Harness, p: Vec3) -> crate::viewport::Hit {
    let Some(Sel::Face { body, index, point }) = crate::dialogs::face_sel(&h.app.session, p) else { panic!("no face at {p:?}") };
    crate::viewport::Hit::Face { body, index, point }
}

/// Whether a point is among the woken ones.
fn woken_has(h: &crate::scenario::Harness, p: Vec3) -> bool {
    h.app.viewport.woken.points.iter().any(|w| w.at.dist(p) < 1e-6)
}

/// An item that offers nothing the woken points lack keeps them: a hole's rim, hovered after the
/// hole's wall, keeps the wall's two centres, and a centre picked there is still recorded as the
/// wall's (#11233's record of the item that woke each point).
#[test]
fn an_item_that_offers_nothing_new_keeps_the_points() {
    let mut h = holed_plate_picking_from();
    h.app.viewport.hover = Some(face_hit(&h, Vec3::new(41.0, 20.0, 5.0)));
    crate::snap_wake::update(&mut h.app, &[], false, None);
    let (top, bottom) = (Vec3::new(45.0, 20.0, 10.0), Vec3::new(45.0, 20.0, 0.0));
    assert!(woken_has(&h, top) && woken_has(&h, bottom), "{:?}", h.app.viewport.woken);
    let Some(Sel::Edge { body, index, point }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(49.0, 20.0, 10.0)) else { panic!("the rim") };
    h.app.viewport.hover = Some(crate::viewport::Hit::Edge { body, index, mid: point, point });
    crate::snap_wake::update(&mut h.app, &[], false, None);
    assert!(matches!(h.app.viewport.woken.item, Some(Sel::Face { .. })) && woken_has(&h, bottom), "{:?}", h.app.viewport.woken);
    let at = h.app.viewport.woken.points.iter().find(|w| w.at.dist(top) < 1e-6).map(|w| w.at).unwrap();
    assert!(matches!(crate::snap_wake::snapped(&h.app, at), Some((Sel::Face { .. }, _))), "{:?}", h.app.viewport.snapped);
}

/// On the way to a woken point (within reach of it, or inside a woken rim's circle), another edge
/// under the pointer doesn't take over: a rim seen through a hole doesn't replace the rim being
/// travelled across.
#[test]
fn another_edge_within_reach_of_a_woken_point_keeps_them() {
    let mut h = holed_plate_picking_from();
    let rim = crate::dialogs::edge_sel(&h.app.session, Vec3::new(49.0, 20.0, 10.0)).unwrap();
    let centre = Vec3::new(45.0, 20.0, 10.0);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let screen = |p: Vec3| proj.to_screen(p).unwrap();
    let Some(Sel::Edge { body, index, point }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(49.0, 20.0, 0.0)) else { panic!("the far rim") };
    h.app.viewport.hover = Some(crate::viewport::Hit::Edge { body, index, mid: point, point });
    let points = solidcraft_engine::snap::snap_points(&h.app.session, &rim);
    h.app.viewport.woken = crate::snap_wake::Woken { item: Some(rim), points, revision: h.app.session.revision, ..Default::default() };
    crate::snap_wake::update(&mut h.app, &[], false, Some((&proj, screen(centre))));
    assert!(woken_has(&h, centre), "at the centre: {:?}", h.app.viewport.woken);
    crate::snap_wake::update(&mut h.app, &[], false, Some((&proj, screen(Vec3::new(10.0, 10.0, 10.0)))));
    assert!(!woken_has(&h, centre), "far from it the far rim takes over: {:?}", h.app.viewport.woken);
}

/// Held Shift (Keep Snap Points) keeps the woken points over another body's face; let go, that
/// face wakes its own. A vertex of another body puts woken points to sleep.
#[test]
fn shift_keeps_the_points_and_another_bodys_vertex_puts_them_to_sleep() {
    let mut h = holed_plate_picking_from();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [80, 0, 0], "operation": "new"})).unwrap();
    h.app.viewport.hover = Some(face_hit(&h, Vec3::new(20.0, 10.0, 10.0)));
    crate::snap_wake::update(&mut h.app, &[], false, None);
    let plate = h.app.viewport.woken.clone();
    assert!(plate.points.iter().any(|p| p.body == "Body1"), "{plate:?}");

    h.app.viewport.hover = Some(face_hit(&h, Vec3::new(85.0, 5.0, 10.0)));
    crate::snap_wake::update(&mut h.app, &[], true, None);
    assert_eq!(h.app.viewport.woken, plate, "Shift held");
    crate::snap_wake::update(&mut h.app, &[], false, None);
    assert!(h.app.viewport.woken.points.iter().all(|p| p.body != "Body1") && woken_has(&h, Vec3::new(85.0, 5.0, 10.0)), "{:?}", h.app.viewport.woken);

    h.app.viewport.woken = plate;
    h.app.viewport.hover = Some(crate::viewport::Hit::Vertex { body: "Body2".into(), point: Vec3::new(80.0, 0.0, 10.0) });
    crate::snap_wake::update(&mut h.app, &[], false, None);
    assert!(h.app.viewport.woken.points.is_empty(), "{:?}", h.app.viewport.woken);
}

/// The Move dialog on the 20 × 30 × 10 box with the triad drawn, and the screen point of a handle.
fn move_triad_fixture() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    h.app.start("solid.move");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    h.frames(3);
    h
}

fn pointer_button(p: [f64; 2], pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos: egui::pos2(p[0] as f32, p[1] as f32),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

fn pointer_at(p: [f64; 2]) -> egui::Event {
    egui::Event::PointerMoved(egui::pos2(p[0] as f32, p[1] as f32))
}

/// A drag cut short, by the picks that have the handles going or by the dialog closing, ends there:
/// the handles that come back leave the values alone until they are pressed again.
#[test]
fn a_drag_cut_short_leaves_later_values_alone() {
    let pick = |h: &mut crate::scenario::Harness, x_mm: &str| {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        let Kind::Move { x, .. } = &mut d.kind else { panic!("not a move") };
        *x = x_mm.into();
    };
    let value = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Move { x, .. } => x.clone(),
        other => panic!("not a move: {other:?}"),
    };
    for closes in [false, true] {
        let mut h = move_triad_fixture();
        let grip = h.at(&json!({"gizmo": "x"})).unwrap();
        let [to, later] = [20.0, 30.0].map(|by| h.at(&json!({"gizmo": "x", "by": [by, 0.0, 0.0]})).unwrap());
        h.frame_with(vec![pointer_at(grip)]);
        h.frame_with(vec![pointer_button(grip, true)]);
        h.frame_with(vec![pointer_at(to)]);
        assert_eq!(value(&h), "20 mm", "the drag is under way");
        if closes {
            h.app.dialog = None;
        } else {
            h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
        }
        h.frame_with(vec![]);
        h.frame_with(vec![pointer_button(to, false)]);
        if closes {
            h.app.start("solid.move");
        }
        pick(&mut h, "3 mm");
        h.frame_with(vec![pointer_at(later)]);
        h.frames(3);
        assert_eq!(value(&h), "3 mm", "closes: {closes}");
        // Pressed again, they drag from there.
        let grip = h.at(&json!({"gizmo": "x"})).unwrap();
        let to = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
        h.frame_with(vec![pointer_at(grip)]);
        h.frame_with(vec![pointer_button(grip, true)]);
        h.frame_with(vec![pointer_at(to)]);
        h.frame_with(vec![pointer_button(to, false)]);
        assert_eq!(value(&h), "23 mm", "closes: {closes}");
    }
}

/// OK pressed during a drag takes the handles away while it computes. When it fails, the dialog comes
/// back with the values it had, and the handles leave them alone until they are pressed again.
#[test]
fn a_drag_cut_short_by_ok_leaves_the_values_alone() {
    let value = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Move { x, .. } => x.clone(),
        other => panic!("not a move: {other:?}"),
    };
    let mut h = move_triad_fixture();
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let [to, later] = [20.0, 30.0].map(|by| h.at(&json!({"gizmo": "x", "by": [by, 0.0, 0.0]})).unwrap());
    h.frame_with(vec![pointer_at(grip)]);
    h.frame_with(vec![pointer_button(grip, true)]);
    h.frame_with(vec![pointer_at(to)]);
    assert_eq!(value(&h), "20 mm", "the drag is under way");
    let computing = crate::apply_off_thread_tests::hold_result(&mut h, false);
    h.frame_with(vec![]);
    h.frame_with(vec![pointer_button(to, false)]);
    drop(computing);
    h.frame_with(vec![pointer_at(later)]);
    h.frames(3);
    assert!(h.app.applying.is_none(), "OK failed");
    assert_eq!(value(&h), "20 mm", "the handles moved it with no press");
}

/// The same with the position shown in a chosen frame: handles that go while a frame is picked end
/// their drag.
#[test]
fn a_coordinate_drag_cut_short_leaves_later_values_alone() {
    let frame = |h: &mut crate::scenario::Harness, mode| {
        let mut d = h.app.dialog.take().unwrap();
        coordinates::set(&mut h.app, &mut d, mode, coordinates::ORIGIN_PIVOT);
        h.app.dialog = Some(d);
        h.frames(2);
    };
    let value = |h: &crate::scenario::Harness| match &h.app.dialog.as_ref().unwrap().kind {
        Kind::Move { x, .. } => x.clone(),
        other => panic!("not a move: {other:?}"),
    };
    let mut h = move_triad_fixture();
    frame(&mut h, coordinates::WORLD);
    let before = value(&h);
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let [to, later] = [20.0, 30.0].map(|by| h.at(&json!({"gizmo": "x", "by": [by, 0.0, 0.0]})).unwrap());
    h.frame_with(vec![pointer_at(grip)]);
    h.frame_with(vec![pointer_button(grip, true)]);
    h.frame_with(vec![pointer_at(to)]);
    let dragged = value(&h);
    assert_ne!(dragged, before, "the drag is under way");
    frame(&mut h, coordinates::REFERENCE);
    assert!(coordinates::waiting(h.app.dialog.as_ref().unwrap()), "no frame is picked yet");
    assert!(!dragging(&h.app), "the drag ended with the handles");
    h.frame_with(vec![pointer_button(to, false)]);
    frame(&mut h, coordinates::WORLD);
    assert_eq!(value(&h), dragged);
    h.frame_with(vec![pointer_at(later)]);
    h.frames(3);
    assert_eq!(value(&h), dragged, "the handles moved it with no press");
    // Pressed again, they drag from there.
    let grip = h.at(&json!({"gizmo": "x"})).unwrap();
    let to = h.at(&json!({"gizmo": "x", "by": [20.0, 0.0, 0.0]})).unwrap();
    h.frame_with(vec![pointer_at(grip)]);
    h.frame_with(vec![pointer_button(grip, true)]);
    h.frame_with(vec![pointer_at(to)]);
    h.frame_with(vec![pointer_button(to, false)]);
    assert_ne!(value(&h), dragged);
}

fn box_label(h: &mut crate::scenario::Harness) -> Option<&'static str> {
    h.app.dialog.as_mut().and_then(|d| d.primary()).map(|p| p.0)
}

/// A press and release on an arrow, with no drag between, puts the canvas box on that arrow's value,
/// and moves nothing.
#[test]
fn a_click_on_an_arrow_puts_the_box_on_its_axis() {
    // The press and the release in frames of their own, and both in one frame (input queued while
    // the window is busy arrives together, #8265), there with the pointer then moved off the triad.
    for (handle, label, one_frame, off) in [
        ("y", "Y", false, false),
        ("z", "Z", false, false),
        ("x", "X", false, false),
        ("y", "Y", true, false),
        ("z", "Z", true, false),
        ("y", "Y", true, true),
    ] {
        let mut h = move_triad_fixture();
        assert_eq!(box_label(&mut h), Some("X"), "the box starts on X");
        let at = h.at(&json!({"gizmo": handle})).unwrap();
        h.frame_with(vec![pointer_at(at)]);
        if off {
            let away = h.at(&json!({"gizmo": "ball"})).map(|b| [b[0] - 3.0 * (at[0] - b[0]), b[1] - 3.0 * (at[1] - b[1])]).unwrap();
            h.frame_with(vec![pointer_button(at, true), pointer_button(at, false), pointer_at(away)]);
        } else if one_frame {
            h.frame_with(vec![pointer_button(at, true), pointer_button(at, false)]);
        } else {
            h.frame_with(vec![pointer_button(at, true)]);
            h.frame_with(vec![pointer_button(at, false)]);
        }
        h.frames(2);
        assert_eq!(box_label(&mut h), Some(label), "a click on the {label} arrow (one frame: {one_frame}, off: {off})");
        let Kind::Move { x, y, z, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("not a move") };
        assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("0 mm", "0 mm", "0 mm"), "a click moves nothing");
    }
}

/// After a body picked in the view, a click on an arrow gives the canvas box the keyboard for
/// that arrow's distance: a number typed straight after moves along it, as after a drag (#31989).
#[test]
fn a_click_on_an_arrow_gives_the_box_the_keyboard_for_its_distance() {
    // The press and the release in frames of their own after the pointer came to rest on the
    // arrow, as a hand clicks, and both in one frame (input queued while the window is busy,
    // #8265). The pointer is over the arrow a frame first, as a hand's always is.
    for (handle, axis, one_frame) in [("y", 1, false), ("z", 2, false), ("x", 0, false), ("y", 1, true), ("z", 2, true)] {
        let mut h = crate::scenario::Harness::new();
        h.run(&json!([
            {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 20, "width": 30, "height": 10}}},
            {"call": "ui.view", "params": {"view": "iso"}},
            {"start": "solid.move"},
            {"click": {"world": [10, 15, 10]}}
        ]))
        .unwrap();
        h.frames(4);
        let at = h.at(&json!({"gizmo": handle})).unwrap();
        h.frame_with(vec![pointer_at(at)]);
        if one_frame {
            h.frame_with(vec![pointer_at(at), pointer_button(at, true), pointer_button(at, false)]);
        } else {
            h.frame_with(vec![pointer_button(at, true)]);
            h.frame_with(vec![pointer_button(at, false)]);
        }
        h.frames(4);
        let case = format!("the {handle} arrow (one frame: {one_frame})");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the box has the keyboard after a click on {case}");
        h.step(&json!({"text": "15 mm"})).unwrap();
        h.frames(4);
        let Kind::Move { x, y, z, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("not a move") };
        let mut want = ["0 mm"; 3];
        want[axis] = "15 mm";
        assert_eq!([x.as_str(), y.as_str(), z.as_str()], want, "typed after a click on {case}");
    }
}

/// A click on the ball or a plane square, which drive no one value, leaves the keyboard where it
/// was: with press and release in one frame, and in frames of their own, where the press starts a
/// drag of the handle.
#[test]
fn a_click_on_the_ball_or_a_plane_square_leaves_the_keyboard_where_it_was() {
    for (handle, one_frame) in [("ball", true), ("ball", false), ("xy", true), ("xy", false)] {
        let mut h = crate::scenario::Harness::new();
        h.run(&json!([
            {"call": "engine.execute", "params": {"command": "solid.box", "params": {"length": 20, "width": 30, "height": 10}}},
            {"call": "ui.view", "params": {"view": "iso"}},
            {"start": "solid.move"},
            {"click": {"world": [10, 15, 10]}},
            {"click": {"handle": "dialog:Z Distance"}}
        ]))
        .unwrap();
        h.frames(4);
        let field = h.ctx.memory(|m| m.focused());
        assert!(field.is_some() && field != Some(egui::Id::unique("sc_canvas_value")), "Z Distance has the keyboard: {field:?}");
        let at = h.at(&json!({"gizmo": handle})).unwrap();
        h.frame_with(vec![pointer_at(at)]);
        if one_frame {
            h.frame_with(vec![pointer_at(at), pointer_button(at, true), pointer_button(at, false)]);
        } else {
            h.frame_with(vec![pointer_button(at, true)]);
            h.frame_with(vec![pointer_button(at, false)]);
        }
        h.frames(4);
        assert_eq!(h.ctx.memory(|m| m.focused()), field, "a click on {handle} keeps Z Distance's keyboard (one frame: {one_frame})");
    }
}

/// Reopening a Move with a parametric origin keeps the origin's expressions and the angle.
#[test]
fn editing_a_move_keeps_its_parametric_origin() {
    for axis in [[0, 0, 1], [1, 1, 0]] {
        let mut s = solidcraft_engine_app::session();
        s.execute("parameters.change", &json!({"name": "pivot", "expression": "10 mm"})).unwrap();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "B"})).unwrap();
        let result = s.execute("solid.move", &json!({"bodies": ["B"], "origin": ["pivot", "10 mm", 0], "axis": axis, "angle": "90 deg"})).unwrap();
        let feature = s.doc.feature(result["feature"].as_u64().unwrap()).unwrap().kind.clone();
        let app = SolveApp::new(s, Services::default());
        let mut d = move_dialog(FREE);
        for_feature(&app.session.doc, &mut d, &feature, &solidcraft_engine::doc::IDENTITY, None);
        let p = params(&app, &d).unwrap();
        assert_eq!(p["origin"], json!(["pivot", "10 mm", "0"]));
        assert_eq!(p["angle"], "90 deg");
    }
}

/// Reopening and applying a Move of a body in a turned placement leaves the body where it was.
#[test]
fn editing_a_placed_body_move_preserves_its_world_transform() {
    let mut s = solidcraft_engine_app::session();
    let part = s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 8, "corner": [100,0,0], "body_name": "B"})).unwrap();
    s.execute("occurrence.move", &json!({"occurrence": part["occurrence"], "axis": [1,0,0], "angle": "90 deg", "translate": [10,20,30]})).unwrap();
    s.execute("component.activate", &json!({"component": 0})).unwrap();
    let result =
        s.execute("solid.move", &json!({"bodies": ["B"], "origin": ["120 mm", "16 mm", "35 mm"], "angle": "90 deg", "translate": [0,0,7]})).unwrap();
    let id = result["feature"].as_u64().unwrap();
    let before = s.world_state().unwrap().body("B").unwrap().mesh().bounds();
    let mut app = SolveApp::new(s, Services::default());
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    for (command, params) in crate::dialogs::apply_commands(&app, &d).unwrap() {
        app.run(&command, params).unwrap();
    }
    let after = app.session.world_state().unwrap().body("B").unwrap().mesh().bounds();
    assert!(before.min.dist(after.min) < 1e-6 && before.max.dist(after.max) < 1e-6, "{before:?} -> {after:?}");
}

#[test]
fn editing_a_copy_of_a_turned_instance_keeps_its_captured_frame() {
    let mut s = solidcraft_engine_app::session();
    s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 8, "body_name": "B"})).unwrap();
    s.execute("component.activate", &json!({"component": "root"})).unwrap();
    let occurrence = s.execute("occurrence.copy", &json!({"component": "Part", "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    s.execute("occurrence.move", &json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"})).unwrap();
    let name = s.occurrence_bodies(&[occurrence], true).unwrap().remove(0);
    let reply = s.execute("solid.move", &json!({"bodies": [name], "copy": true, "translate": [5, 0, 0]})).unwrap();
    let id = reply["feature"].as_u64().unwrap();
    let copy = reply["created_bodies"][0].as_str().unwrap();
    let before = s.world_state().unwrap().body(copy).unwrap().body.exact_bounds().unwrap();
    let mut app = SolveApp::new(s, Services::default());
    let d = crate::dialogs::for_feature(&app, id, None).unwrap();
    let Kind::Move { x, y, z, .. } = &d.kind else { panic!("not a move") };
    let shown = Vec3::new(len(&app, x).unwrap(), len(&app, y).unwrap(), len(&app, z).unwrap());
    assert!(shown.dist(Vec3::new(5.0, 0.0, 0.0)) < 1e-7, "{shown:?}");
    let commands = crate::dialogs::preview_commands(&app, &d).unwrap();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    assert!(crate::move_preview::MovePreview::default().compute(&app, &commands, colors).is_none(), "captured copies use the evaluated preview");
    for (command, params) in crate::dialogs::apply_commands(&app, &d).unwrap() {
        app.run(&command, params).unwrap();
    }
    let after = app.session.world_state().unwrap().body(copy).unwrap().body.exact_bounds().unwrap();
    assert!(before.min.dist(after.min) < 1e-7 && before.max.dist(after.max) < 1e-7, "{before:?} -> {after:?}");
}

/// The rings stay on the world axes, so a turn dragged on one goes about the axis it shows, on
/// top of the turns already made. It went about that axis as the earlier turn had left it, when
/// the angles always applied about X, then Y, then Z. The body's centre stays where it is.
#[test]
fn a_ring_turns_about_the_axis_it_shows_after_another_turn() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    let centre = Vec3::new(10.0, 15.0, 5.0);
    h.app.cam = h.app.cam.looking_from(Vec3::X);
    h.app.cam.target = centre;
    h.app.cam.distance = 180.0;
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Body1".into() }]})).unwrap();
    h.app.start("solid.move");
    if let Some(Kind::Move { ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *ry = "40 deg".into();
    }
    h.frames(3);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let radius = gizmo::ring_radius(&proj, centre).unwrap();
    // The scenario handle sits 60 degrees round the ring: turn it on by 35.
    let th = 95_f64.to_radians();
    let target = centre + (Vec3::Y * th.det_cos() + Vec3::Z * th.det_sin()) * radius;
    h.step(&json!({"drag": [{"handle": "move_rx"}, {"world": [target.x, target.y, target.z]}], "steps": 12})).unwrap();
    let want = gizmo::mul(&gizmo::rotation(Vec3::X, 35_f64.to_radians()), &gizmo::rotation(Vec3::Y, 40_f64.to_radians()));
    let mut d = h.app.dialog.clone().unwrap();
    assert_eq!(d.primary().map(|p| p.0), Some("X Angle"));
    let p = params(&h.app, &d).unwrap();
    let m = transform(&h.app, &p).unwrap();
    assert_turn(&m, &want);
    assert!((apply_point(&m, centre) - centre).len() < 1e-4, "{p}");
}

/// A Move dialog on the 20 × 30 × 10 box, seen from a corner so every ring has width on screen.
fn turning_box() -> (crate::scenario::Harness, Vec3) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 30, "height": 10})).unwrap();
    let centre = Vec3::new(10.0, 15.0, 5.0);
    h.app.cam = h.app.cam.looking_from(Vec3::new(1.0, 0.8, 0.6));
    h.app.cam.target = centre;
    h.app.cam.distance = 220.0;
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Body1".into() }]})).unwrap();
    h.app.start("solid.move");
    h.frames(3);
    (h, centre)
}

/// Drag ring `ring` (0 to 2) of the triad on by `by` degrees.
fn turn_ring(h: &mut crate::scenario::Harness, ring: usize, by: f64) {
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
    let t = triad(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let grip = gizmo::ring_grip(&proj, &t, ring).unwrap();
    let [start, end] = [grip, grip + by].map(|a| gizmo::handle_point(["rx", "ry", "rz"][ring], Vec3::ZERO, a).unwrap());
    h.step(&json!({"drag": [{"world": [start.x, start.y, start.z]}, {"world": [end.x, end.y, end.z]}], "steps": 12})).unwrap();
    h.frames(2);
}

/// Type the three Free Move angles into the open dialog.
fn set_angles(h: &mut crate::scenario::Harness, a: [&str; 3]) {
    if let Some(Kind::Move { rx, ry, rz, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        [*rx, *ry, *rz] = a.map(String::from);
    }
    h.frames(3);
}

/// The three angles the open Move dialog shows.
fn shown_angles(h: &crate::scenario::Harness) -> [String; 3] {
    let Kind::Move { rx, ry, rz, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("not a move") };
    [rx.clone(), ry.clone(), rz.clone()]
}

/// The whole move the dialog makes, in the world.
fn whole_move(h: &crate::scenario::Harness) -> Mat {
    let d = h.app.dialog.as_ref().unwrap();
    let p = params(&h.app, d).unwrap();
    transform(&h.app, &p).unwrap()
}

/// What Move shows is what OK makes: the commands the dialog previews, drawn by the fast move
/// preview and run as OK runs them, put the picked bodies in the same place, and the dialog's own
/// reading of its move (`transform`, which places the triad) takes them there too. A dialog that
/// sends a value one of them reads differently draws the body somewhere it doesn't land. An edit
/// is checked as the app opens it, rolled back to before the move.
fn assert_shown_where_ok_puts_it(app: &mut SolveApp, d: &Dialog) {
    use solidcraft_engine::geom::Aabb3;
    let mut ok = app.session.scratch();
    let back = app.session.doc.marker;
    if let Some((id, _)) = d.editing {
        let at = app.session.doc.feature_index(id).unwrap();
        crate::dialogs::roll_marker(app, Some(at)).unwrap();
    }
    let cmds = crate::dialogs::preview_commands(app, d).unwrap();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    let drawn = crate::move_preview::MovePreview::default().compute(app, &cmds, colors).expect("the fast preview takes it").expect("drawn").bounds;
    let m = super::transform(app, d, &params(app, d).unwrap()).unwrap();
    let names = bodies_of(app, d);
    let before = app.session.world_state().unwrap();
    let mut read = Aabb3::EMPTY;
    for name in &names {
        for p in &before.body(name).unwrap().mesh().positions {
            read.add(apply_point(&m, *p));
        }
    }
    if d.editing.is_some() {
        crate::dialogs::roll_marker(app, back).unwrap();
    }
    for (command, params) in &cmds {
        ok.execute(command, params).unwrap();
    }
    let after = ok.world_state().unwrap();
    let mut made = Aabb3::EMPTY;
    for name in &names {
        made = made.union(&after.body(name).unwrap().mesh().bounds());
    }
    let near = |a: &Aabb3, b: &Aabb3| a.min.dist(b.min) < 1e-4 && a.max.dist(b.max) < 1e-4;
    assert!(near(&drawn, &made), "{cmds:?}: drawn at {drawn:?}, OK puts it at {made:?}");
    assert!(near(&read, &made), "{cmds:?}: the dialog reads its move to {read:?}, OK puts it at {made:?}");
}

/// Assert that `m` turns as `want` does (its rotation part only).
fn assert_turn(m: &Mat, want: &[[f64; 3]; 3]) {
    let rows = [0, 1, 2].map(|r| [m[0][r], m[1][r], m[2][r]]);
    for (got, want) in rows.iter().flatten().zip(want.iter().flatten()) {
        assert!((got - want).abs() < 1e-5, "{rows:?} != {want:?}");
    }
}

/// After a turn, the next ring's box reads what was dragged and the first angle stays. It read
/// "Y Angle 0 deg" while one set of angles in a fixed order described the combined turn: after a
/// quarter turn about Z, a turn about Y is all X in that form.
#[test]
fn the_second_angle_reads_what_was_dragged() {
    let rot = |a: Vec3, th: f64| gizmo::rotation(a, th.to_radians());
    let (mut h, centre) = turning_box();
    set_angles(&mut h, ["0 deg", "0 deg", "90 deg"]);
    turn_ring(&mut h, 1, 35.0);
    assert_eq!(shown_angles(&h), ["0 deg", "35 deg", "90 deg"]);
    let mut d = h.app.dialog.clone().unwrap();
    assert_eq!(d.primary().map(|p| (p.0, p.2.clone())), Some(("Y Angle", "35 deg".to_string())));
    let m = whole_move(&h);
    assert_turn(&m, &gizmo::mul(&rot(Vec3::Y, 35.0), &rot(Vec3::Z, 90.0)));
    assert!((apply_point(&m, centre) - centre).len() < 1e-4, "the body turns on the spot");
}

/// Going back to an angle with a later turn on top keeps every turn made and counts that angle
/// from zero, because no sum of angles makes the turn.
#[test]
fn going_back_to_an_earlier_ring_starts_its_angle_over_and_keeps_the_turns() {
    let rot = |a: Vec3, th: f64| gizmo::rotation(a, th.to_radians());
    let (mut h, centre) = turning_box();
    set_angles(&mut h, ["30 deg", "0 deg", "0 deg"]);
    turn_ring(&mut h, 1, 20.0);
    assert_eq!(shown_angles(&h), ["30 deg", "20 deg", "0 deg"]);
    turn_ring(&mut h, 0, 10.0);
    assert_eq!(shown_angles(&h), ["10 deg", "0 deg", "0 deg"]);
    let m = whole_move(&h);
    assert_turn(&m, &gizmo::mul(&gizmo::mul(&rot(Vec3::X, 10.0), &rot(Vec3::Y, 20.0)), &rot(Vec3::X, 30.0)));
    assert!((apply_point(&m, centre) - centre).len() < 1e-4);
}

/// A dragged angle stays within one turn: a full turn is back at 0, not 360 (or -580).
#[test]
fn a_dragged_angle_stays_within_one_turn() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let app = SolveApp::new(s, Services::default());
    for (from, by, want) in [
        ("0 deg", 360.0, "0 deg"),
        ("355 deg", 5.0, "0 deg"),
        ("0 deg", -360.0, "0 deg"),
        ("0 deg", 380.0, "20 deg"),
        ("-220 deg", -360.0, "-220 deg"),
        ("-300 deg", -280.0, "-220 deg"),
        ("0 deg", 355.0, "355 deg"),
    ] {
        let mut d = move_dialog(FREE);
        if let Kind::Move { rx, .. } = &mut d.kind {
            *rx = from.into();
        }
        let change = Change::Rotate { axis: 0, angle: f64::to_radians(by) };
        drag(
            &app,
            &mut d,
            crate::gizmo::Drag { handle: crate::gizmo::Handle::Ring(0), change, started: true, done: true },
            solidcraft_engine::view::GridDrawContext::default(),
        );
        let Kind::Move { rx, .. } = &d.kind else { panic!("not a move") };
        assert_eq!(rx, want, "{from} turned by {by}");
    }
}

/// A ring dragged out and back to where it started is back at its angle: the snapped angle
/// reaches exactly zero on the way back. A click on a ring changes nothing.
#[test]
fn a_ring_dragged_back_to_its_start_is_back_at_its_angle() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let rx_of = |d: &Dialog| match &d.kind {
        Kind::Move { rx, .. } => rx.clone(),
        _ => panic!("not a move"),
    };
    let ring = |d: &mut Dialog, by: f64, started: bool, done: bool| {
        let change = Change::Rotate { axis: 0, angle: f64::to_radians(by) };
        drag(
            &app,
            d,
            crate::gizmo::Drag { handle: crate::gizmo::Handle::Ring(0), change, started, done },
            solidcraft_engine::view::GridDrawContext::default(),
        );
    };
    let mut d = move_dialog(FREE);
    if let Kind::Move { rx, .. } = &mut d.kind {
        *rx = "12 deg".into();
    }
    ring(&mut d, 10.0, true, false);
    assert_eq!(rx_of(&d), "22 deg");
    ring(&mut d, 5.0, false, false);
    assert_eq!(rx_of(&d), "17 deg");
    ring(&mut d, 0.0, false, true);
    assert_eq!(rx_of(&d), "12 deg", "back where the drag began");

    if let Kind::Move { rx, .. } = &mut d.kind {
        *rx = "12.50 deg".into();
    }
    ring(&mut d, 0.0, true, true);
    assert_eq!(rx_of(&d), "12.50 deg", "a click leaves the typed angle as it is");
}

/// Move works in the world, so the triad of a body in a placed component sits on the body where
/// it is placed, not where it was modelled, and a turn leaves the body's centre there.
#[test]
fn the_triad_sits_on_a_body_where_its_component_places_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [1, 0, 0], "angle": "90 deg", "translate": [50, 10, 20]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    let world = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds().center();
    let at = triad(&h.app, &d).unwrap().center;
    assert!((at - world).len() < 1e-6, "triad at {at:?}, body at {world:?}");
    if let Kind::Move { rz, .. } = &mut d.kind {
        *rz = "90 deg".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let turned = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds().center();
    assert!((turned - world).len() < 1e-6, "turned from {world:?} to {turned:?}");
    // Editing a later move finds the body the same way, where it stands before that move.
    let moved = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": ["5 mm", "0 mm", "0 mm"]})).unwrap()["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&h.app, moved, None).unwrap();
    let at = triad(&h.app, &d).unwrap().center;
    assert!((at - turned - Vec3::X * 5.0).len() < 1e-6, "triad at {at:?}, body was at {turned:?}");
}

/// Rotate holds the picked axis still, and a move's type can change on the way, in a placed
/// component too: the dialog names the world point it turns about, which a turn with no origin
/// would take as the component's origin.
#[test]
fn a_placed_body_turns_about_the_picked_axis_through_a_type_change() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 10, 20]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let world = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds().center();
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    if let Kind::Move { rz, .. } = &mut d.kind {
        *rz = "90 deg".into();
    }
    switch_type(&h.app, &mut d, ROTATE);
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    if let Kind::Move { angle, .. } = &mut d.kind {
        *angle = "90 deg".into();
    }
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    // A quarter turn on the spot, then a quarter turn about the world's Z through the origin.
    let want = gizmo::apply(&gizmo::rotation(Vec3::Z, std::f64::consts::FRAC_PI_2), world);
    let got = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds().center();
    assert!((got - want).len() < 1e-5, "{got:?} != {want:?}");
}

/// In a turned component the stored axis is the component's, like the distances: read as the
/// world's, the reopened move drew the body elsewhere, and OK would have moved it there.
#[test]
fn reopening_a_move_in_a_turned_component_changes_nothing() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "axis": [0, 0, 1], "angle": "30 deg", "translate": [130, 20, 20]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let id = h
        .app
        .run("solid.move", json!({"bodies": ["Body1"], "translate": ["10 mm", "-5 mm", "0 mm"], "axis": [1.0, 0.0, 0.0], "angle": "25 deg"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let bounds = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    let before = bounds(&h);
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let at = triad(&h.app, &d).unwrap().center;
    assert!((at - before.center()).len() < 1e-4, "triad at {at:?}, body at {:?}", before.center());
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = bounds(&h);
    assert!((after.min - before.min).len() < 1e-3 && (after.max - before.max).len() < 1e-3, "{before:?} -> {after:?}");
}

/// A stored turn is about the origin, but its triad sits on the body where the move leaves it,
/// not at the origin plus the stored distance. The stored values stay until a ring is dragged,
/// which then turns the body on the spot.
#[test]
fn a_reopened_turned_move_has_its_triad_on_the_body() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let id = h
        .app
        .run("solid.move", json!({"bodies": ["Body1"], "translate": ["30 mm", "0 mm", "0 mm"], "axis": [0.0, 0.0, 1.0], "angle": "90 deg"}))
        .unwrap()["feature"]
        .as_u64()
        .unwrap();
    let body = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds().center();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    let at = triad(&h.app, &d).unwrap().center;
    assert!((at - body).len() < 1e-6, "triad at {at:?}, body at {body:?}");
    let p = params(&h.app, &d).unwrap();
    assert_eq!((&p["translate"][0], &p["angle"]), (&json!("30 mm"), &json!("90 deg")), "the stored values stay: {p}");

    let change = Change::Rotate { axis: 2, angle: 10_f64.to_radians() };
    drag(
        &h.app,
        &mut d,
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Ring(2), change, started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let Kind::Move { rz, .. } = &d.kind else { panic!("not a move") };
    assert_eq!(rz, "100 deg");
    let at = triad(&h.app, &d).unwrap().center;
    assert!((at - body).len() < 1e-4, "a ring turns the body on the spot: {at:?}, body at {body:?}");
    assert_shown_where_ok_puts_it(&mut h.app, &d);
    let p = params(&h.app, &d).unwrap();
    let m = transform(&h.app, &p).unwrap();
    assert!((apply_point(&m, Vec3::new(10.0, 10.0, 10.0)) - body).len() < 1e-4, "{p}");
}

/// A component copied with Create Copy turns about the world origin (`occurrence.move`), not about
/// its frame's like a body of it: the copy of a placed part turned a quarter on its centre stays on
/// the part, where it landed 100 mm off when the move was given for the frame's origin.
#[test]
fn a_turned_copy_of_a_placed_component_turns_on_its_centre() {
    let (mut h, occurrence) = part_harness();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]})).unwrap();
    h.app.start("solid.move");
    h.settle();
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Occurrence { path: vec![occurrence] }];
    d.extra.insert("copy".into(), json!(true));
    set_angles(&mut h, ["0 deg", "0 deg", "90 deg"]);
    let p = params(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(p["occurrences"] == json!([[occurrence]]) && p.get("angle").is_some(), "{p}");
    let copy = h.app.session.execute("solid.move", &p).unwrap()["occurrences"][0].as_u64().unwrap();
    let mut landed = solidcraft_engine::geom::Aabb3::EMPTY;
    for name in h.app.session.occurrence_bodies(&[copy], true).unwrap() {
        landed = landed.union(&h.app.session.world_state().unwrap().body(&name).unwrap().mesh().bounds());
    }
    assert!(landed.center().dist(Vec3::new(110.0, 10.0, 10.0)) < 1e-6, "{landed:?}");
}

/// A woken face keeps its points while the pointer crosses its own edges and hole rims, which
/// offer nothing it lacks, on the way to its corners (#11476).
#[test]
fn a_faces_own_edges_and_rims_keep_its_points() {
    let mut h = holed_plate_picking_from();
    h.step(&json!({ "move": { "world": [20, 10, 10] } })).unwrap();
    assert!(matches!(h.app.viewport.woken.item, Some(Sel::Face { .. })), "{:?}", h.app.viewport.woken.item);
    let (corner, centre) = (Vec3::new(60.0, 40.0, 10.0), Vec3::new(45.0, 20.0, 10.0));
    assert!(woken_has(&h, corner) && woken_has(&h, centre), "{:?}", h.app.viewport.woken.points);
    // Points on its edges and on the hole's rim, away from the points they offer (a pointer
    // right on a woken point hovers that point, not the edge).
    for edge in [[15, 0, 10], [49, 20, 10], [60, 30, 10]] {
        h.step(&json!({ "move": { "world": edge } })).unwrap();
        assert!(matches!(h.app.viewport.hover, Some(crate::viewport::Hit::Edge { .. })), "{edge:?}: {:?}", h.app.viewport.hover);
        assert!(matches!(h.app.viewport.woken.item, Some(Sel::Face { .. })) && woken_has(&h, corner), "{edge:?}: {:?}", h.app.viewport.woken);
    }
}
/// A Free Move that turns the bodies turns them about the bodies' own centre and saves that
/// pivot, so the X/Y/Z distances it shows are the ones the feature stores, and the edit shows
/// them again (#10656).
#[test]
fn a_free_move_keeps_the_pivot_it_turns_about() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        if let Kind::Move { rx, ry, rz, .. } = &mut d.kind {
            (*rx, *ry, *rz) = ("10 deg".into(), "10 deg".into(), "10 deg".into());
        }
    }
    h.settle();
    let d = h.app.dialog.clone().unwrap();
    let p = params(&h.app, &d).unwrap();
    // The turn is about the bodies' centre, and the distances are the ones that were typed:
    // the feature stores a turn about a point, not a turn about the world origin and a shift.
    assert_eq!(p["origin"], json!(["10 mm", "10 mm", "10 mm"]), "the pivot is saved: {p}");
    assert_eq!(p["translate"], json!(["0 mm", "0 mm", "0 mm"]), "the distances are the ones typed: {p}");
    // The bodies turn on the spot: their centre does not move.
    let m = transform(&h.app, &p).unwrap();
    let centre = Vec3::new(10.0, 10.0, 10.0);
    assert!((apply_point(&m, centre) - centre).len() < 1e-6, "the bodies turn on the spot: {m:?}");
    // The edit shows the same distances, and saving it again does not move the bodies.
    let id = h.app.run("solid.move", p.clone()).unwrap()["feature"].as_u64().unwrap();
    let before = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    if let Kind::Move { x, y, z, .. } = &d.kind {
        assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("0 mm", "0 mm", "0 mm"), "the edit shows the stored distances");
    }
    for (command, params) in crate::dialogs::apply_commands(&h.app, &d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
    let after = h.app.session.world_state().unwrap().body("Body1").unwrap().mesh().bounds();
    assert!(
        (after.min - before.min).len() < 1e-6 && (after.max - before.max).len() < 1e-6,
        "saving the edit again does not move the bodies: {before:?} -> {after:?}"
    );
}

#[test]
fn component_move_with_capture_false_forwards_translate_expressions_to_capture_position() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "gap", "expression": "15 mm"})).unwrap();
    h.app.run("parameters.add", json!({"name": "dy", "expression": "5 mm"})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("capture".into(), json!(false));
    if let Kind::Move { x, y, .. } = &mut d.kind {
        *x = "gap + 10 mm".into();
        *y = "dy".into();
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "occurrence.move");
    assert_eq!(cmds[0].1["translate"], json!(["gap + 10 mm", "dy", "0 mm"]));
    assert_eq!(cmds[0].1["space"], json!("world"));
    assert_eq!(cmds[0].1["capture"], json!(false));
    for forbidden in ["matrix", "about", "bodies", "occurrences", "copy"] {
        assert!(cmds[0].1.get(forbidden).is_none(), "unexpected key {forbidden}: {}", cmds[0].1);
    }
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), features);
    assert!(h.app.session.pending_moves.contains_key(&occurrence));
    assert!((placement_x(&h, occurrence) - 25.0).abs() < 1e-6);

    let cap = h.app.run("component.capture_position", json!({})).unwrap();
    let cp_id = cap["feature"].as_u64().unwrap();
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].translate, ["gap + 10 mm", "dy", "0 mm"]);

    h.app.run("parameters.change", json!({"name": "gap", "expression": "30 mm"})).unwrap();
    h.app.run("parameters.change", json!({"name": "dy", "expression": "12 mm"})).unwrap();
    let t = h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
    assert!((t[3][0] - 40.0).abs() < 1e-6 && (t[3][1] - 12.0).abs() < 1e-6, "{t:?}");
}

#[test]
fn component_move_forwards_single_axis_free_and_rotate_angle_expressions() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "theta", "expression": "90 deg"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { x, rz, .. } = &mut d.kind {
            *x = "10 mm".into();
            *rz = "theta".into();
        }
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "occurrence.move");
    assert_eq!(cmds[0].1["translate"], json!(["10 mm", "0 mm", "0 mm"]));
    assert_eq!(cmds[0].1["axis"], json!([0, 0, 1]));
    assert_eq!(cmds[0].1["angle"], json!("theta"));
    assert!(cmds[0].1.get("origin").is_some() && cmds[0].1.get("about").is_none() && cmds[0].1.get("bodies").is_none());

    // Also test ROTATE mode with a picked edge (which sets `about` in `step()`, stripped for occurrence.move).
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(ROTATE, &h.app.session.doc);
        d.inputs = inputs(ROTATE);
        d.inputs[0].items = vec![Sel::Occurrence { path: vec![occurrence] }];
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { angle, .. } = &mut d.kind {
            *angle = "theta".into();
        }
    }
    let rotate_cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(rotate_cmds[0].0, "occurrence.move");
    assert_eq!(rotate_cmds[0].1["angle"], json!("theta"));
    assert_eq!(rotate_cmds[0].1["axis"], json!([0.0, 0.0, 1.0]));
    assert!(rotate_cmds[0].1.get("about").is_none() && rotate_cmds[0].1.get("matrix").is_none());

    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    let cap = h.app.run("component.capture_position", json!({})).unwrap();
    let cp_id = cap["feature"].as_u64().unwrap();
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].angle.as_deref(), Some("theta"));
    h.app.run("parameters.change", json!({"name": "theta", "expression": "180 deg"})).unwrap();
    let bounds = h.app.session.world_state().unwrap().body("Peg").unwrap().mesh().bounds();
    assert!((bounds.max.x - 0.0).abs() < 1e-5 && (bounds.min.x + 20.0).abs() < 1e-5, "{bounds:?}");
}

#[test]
fn component_move_multi_axis_free_rotate_preserves_translate_expr() {
    let (mut h, _) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "gap", "expression": "12 mm"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { x, rx, ry, .. } = &mut d.kind {
            *x = "gap".into();
            *rx = "10 deg".into();
            *ry = "20 deg".into();
        }
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "occurrence.move");
    assert_eq!(cmds[0].1["translate"], json!(["gap", "0 mm", "0 mm"]));
    assert!(cmds[0].1.get("angle").is_some() && cmds[0].1.get("axis").is_some() && cmds[0].1.get("matrix").is_none());
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
}

#[test]
fn component_move_chained_type_switch_keeps_matrix_fallback() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    type_x(&mut h, "10 mm");
    {
        let mut d = h.app.dialog.take().unwrap();
        switch_type(&h.app, &mut d, ROTATE);
        d.inputs[0].items = vec![Sel::Occurrence { path: vec![occurrence] }];
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
        if let Kind::Move { angle, .. } = &mut d.kind {
            *angle = "90 deg".into();
        }
        h.app.dialog = Some(d);
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "occurrence.move");
    assert!(cmds[0].1.get("matrix").is_some());
    assert_eq!(cmds[0].1["tolerance"], json!(1e-6));
    assert!(cmds[0].1.get("translate").is_none() && cmds[0].1.get("angle").is_none());
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
}

#[test]
fn component_move_zero_valued_param_expr_is_emitted_and_follows_change() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "gap", "expression": "0 mm"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { x, .. } = &mut d.kind {
            *x = "gap".into();
        }
    }
    assert!(!nothing_to_run(&h.app, h.app.dialog.as_ref().unwrap()), "zero-valued parameter expression must emit occurrence.move");
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "occurrence.move");
    assert_eq!(cmds[0].1["translate"], json!(["gap", "0 mm", "0 mm"]));
    press_ok(&mut h);
    assert!(h.app.session.pending_moves.contains_key(&occurrence));
    h.app.run("component.capture_position", json!({})).unwrap();
    h.app.run("parameters.change", json!({"name": "gap", "expression": "25 mm"})).unwrap();
    let t = h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
    assert!((t[3][0] - 25.0).abs() < 1e-6, "{t:?}");
}

#[test]
fn component_move_with_capture_true_preserves_translate_expr_in_timeline_capture_position() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "gap", "expression": "20 mm"})).unwrap();
    type_x(&mut h, "gap");
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), features + 1, "Capture All Positions creates a CapturePosition timeline feature");
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.features.last().unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].translate[0].as_ref(), "gap");
    assert!(h.app.session.pending_moves.is_empty());
    assert!((placement_x(&h, occurrence) - 20.0).abs() < 1e-6);
    h.app.run("parameters.change", json!({"name": "gap", "expression": "35 mm"})).unwrap();
    assert!((placement_x(&h, occurrence) - 35.0).abs() < 1e-6);
}

#[test]
fn component_move_inch_design_preserves_expr_and_normalizes_bare_number() {
    let (mut h, _) = click_cube_in_move(true, false);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("parameters.add", json!({"name": "gap", "expression": "1 in"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { x, y, .. } = &mut d.kind {
            *x = "gap".into();
            *y = "1.5".into();
        }
    }
    press_ok(&mut h);
    let cap = h.app.run("component.capture_position", json!({})).unwrap();
    let cp_id = cap["feature"].as_u64().unwrap();
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].translate[0], "gap");
    assert_eq!(moves[0].translate[1], "1.5 in");
    let bounds = h.app.session.world_state().unwrap().body("Peg").unwrap().mesh().bounds();
    assert!((bounds.min.x - 25.4).abs() < 1e-4 && (bounds.min.y - 38.1).abs() < 1e-4, "{bounds:?}");
}

#[test]
fn component_move_free_zero_valued_angle_param_expr_is_emitted_and_follows_change() {
    // 1. Default FREE mode with x = "0 mm" and rz = "theta" (theta = 0 deg), capture: false.
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "theta", "expression": "0 deg"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { rz, .. } = &mut d.kind {
            *rz = "theta".into();
        }
    }
    assert!(!nothing_to_run(&h.app, h.app.dialog.as_ref().unwrap()), "zero-valued angle param in FREE mode must emit occurrence.move");
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].0, "occurrence.move");
    assert_eq!(cmds[0].1["angle"], json!("theta"));
    assert_eq!(cmds[0].1["axis"], json!([0, 0, 1]));
    assert!(cmds[0].1.get("origin").is_some());
    press_ok(&mut h);
    let cap = h.app.run("component.capture_position", json!({})).unwrap();
    let cp_id = cap["feature"].as_u64().unwrap();
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].angle.as_deref(), Some("theta"));
    h.app.run("parameters.change", json!({"name": "theta", "expression": "90 deg"})).unwrap();
    let t = h.app.session.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
    assert!((t[0][1] - 1.0).abs() < 1e-6 && (t[1][0] + 1.0).abs() < 1e-6, "expected +90 deg Z rotation: {t:?}");

    // 2. FREE mode with x = "10 mm" and rz = "theta" (theta = 0 deg), capture: true.
    let (mut h2, occ2) = click_cube_in_move(true, false);
    h2.app.run("parameters.add", json!({"name": "theta", "expression": "0 deg"})).unwrap();
    {
        let d = h2.app.dialog.as_mut().unwrap();
        if let Kind::Move { x, rz, .. } = &mut d.kind {
            *x = "10 mm".into();
            *rz = "theta".into();
        }
    }
    let cmds2 = commands(&h2.app, h2.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds2[0].0, "occurrence.move");
    assert_eq!(cmds2[0].1["capture"], json!(false));
    assert_eq!(cmds2[0].1["translate"], json!(["10 mm", "0 mm", "0 mm"]));
    assert_eq!(cmds2[0].1["axis"], json!([0, 0, 1]));
    assert_eq!(cmds2[0].1["angle"], json!("theta"));
    assert!(cmds2[0].1.get("origin").is_some());
    assert_eq!(cmds2[1].0, "component.capture_position");
    press_ok(&mut h2);
    assert!((placement_x(&h2, occ2) - 10.0).abs() < 1e-6);
    let solidcraft_engine::doc::FeatureKind::CapturePosition { moves, .. } = &h2.app.session.doc.features.last().unwrap().kind else {
        panic!("expected CapturePosition");
    };
    assert_eq!(moves[0].angle.as_deref(), Some("theta"));

    // 3. Body Move (solid.move) in FREE mode with theta = 0 deg also preserves angle: "theta".
    let mut h3 = crate::scenario::Harness::new();
    h3.app.run("parameters.add", json!({"name": "theta", "expression": "0 deg"})).unwrap();
    h3.app.run("solid.box", json!({"length": 20, "width": 10, "height": 10, "body_name": "B"})).unwrap();
    h3.app.start("solid.move");
    {
        let d = h3.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "B".into() }];
        if let Kind::Move { rz, .. } = &mut d.kind {
            *rz = "theta".into();
        }
    }
    let d3 = h3.app.dialog.take().unwrap();
    for (cmd, p) in crate::dialogs::apply_commands(&h3.app, &d3).unwrap() {
        h3.app.run(&cmd, p).unwrap();
    }
    h3.app.run("parameters.change", json!({"name": "theta", "expression": "90 deg"})).unwrap();
    let b = h3.app.session.world_state().unwrap().body("B").unwrap().mesh().bounds();
    // 20x10x10 rotated +90 deg about its center (10, 5, 5) -> 10x20x10: x in [5..15], y in [-5..15].
    assert!((b.min.x - 5.0).abs() < 1e-5 && (b.max.x - 15.0).abs() < 1e-5 && (b.min.y + 5.0).abs() < 1e-5 && (b.max.y - 15.0).abs() < 1e-5, "{b:?}");
}

#[test]
fn component_move_free_rejects_multiple_or_mixed_zero_valued_angle_param_exprs() {
    let (mut h, _) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "a", "expression": "0 deg"})).unwrap();
    h.app.run("parameters.add", json!({"name": "b", "expression": "0 deg"})).unwrap();

    // Two zero-valued angle expressions cannot be combined into a single axis-angle move.
    if let Some(Kind::Move { rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *rx = "a".into();
        *ry = "b".into();
    }
    let err = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("zero-valued angle"), "{err}");

    // One non-zero literal angle + one zero-valued angle expression also refuses instead of dropping `a`.
    if let Some(Kind::Move { rx, ry, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *rx = "10 deg".into();
        *ry = "a".into();
    }
    let err2 = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err2.contains("zero-valued angle"), "{err2}");

    // Two non-zero angles + one zero-valued angle expression also refuses instead of dropping `a`.
    if let Some(Kind::Move { rx, ry, rz, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *rx = "10 deg".into();
        *ry = "20 deg".into();
        *rz = "a".into();
    }
    let err3 = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err3.contains("zero-valued angle"), "{err3}");
}

#[test]
fn component_move_rejects_inline_param_definition_while_body_move_defines_it() {
    // Component Move (occurrence.move) refuses `new_gap = 2` cleanly instead of silently ignoring it.
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("capture".into(), json!(false));
        if let Kind::Move { x, .. } = &mut d.kind {
            *x = "new_gap = 2".into();
        }
    }
    let err = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("Parameters") && err.contains("new_gap"), "{err}");
    assert!(h.app.session.doc.param("new_gap").is_none());
    assert!(placement_x(&h, occurrence).abs() < 1e-9);

    // Component Create Copy (occurrences only, no bodies) also refuses inline definition cleanly.
    h.app.dialog.as_mut().unwrap().extra.insert("copy".into(), json!(true));
    let err_copy = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err_copy.contains("Parameters") && err_copy.contains("new_gap"), "{err_copy}");

    // Body Move (solid.move) still creates the inline parameter and moves the body.
    let (mut hb, _) = click_cube_in_move(false, false);
    hb.app.run("document.units", json!({"units": "in"})).unwrap();
    if let Some(Kind::Move { x, .. }) = hb.app.dialog.as_mut().map(|d| &mut d.kind) {
        *x = "body_gap = 2".into();
    }
    let db = hb.app.dialog.take().unwrap();
    for (cmd, p) in crate::dialogs::apply_commands(&hb.app, &db).unwrap() {
        hb.app.run(&cmd, p).unwrap();
    }
    let param = hb.app.session.doc.param("body_gap").expect("body move defines inline param");
    assert_eq!(param.unit, "in");
    let b = hb.app.session.world_state().unwrap().body("Peg").unwrap().mesh().bounds();
    assert!((b.min.x - 50.8).abs() < 1e-4, "{b:?}");
}

/// Two components (`Base` grounded, `Part` free) joined by a joint of `joint_type` along `axis`
/// at the origin. Returns `(harness, base_occ, part_occ, joint_id)`.
fn jointed_pair_harness(joint_type: &str, axis: [f64; 3]) -> (crate::scenario::Harness, u64, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let base = h.app.run("component.create", json!({"name": "Base", "parent": "root", "activate": true, "grounded": true})).unwrap()["occurrence"]
        .as_u64()
        .unwrap();
    h.app.run("solid.box", json!({"corner": [-10, -10, -10], "length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let part = h.app.run("component.create", json!({"name": "Part", "parent": "root", "activate": true, "grounded": false})).unwrap()["occurrence"]
        .as_u64()
        .unwrap();
    h.app.run("solid.box", json!({"corner": [-5, -5, 0], "length": 10, "width": 10, "height": 20})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let joint = h
        .app
        .run(
            "joint.create",
            json!({
                "name": "J1",
                "type": joint_type,
                "a": {"occurrence": base, "point": [0, 0, 0], "z": axis},
                "b": {"occurrence": part, "point": [0, 0, 0], "z": axis},
                "flip": true
            }),
        )
        .unwrap()["joint"]
        .as_u64()
        .unwrap();
    h.settle();
    (h, base, part, joint)
}

#[test]
fn rigid_joint_component_is_fully_constrained_in_move_copy() {
    let (mut h, _, part, _) = jointed_pair_harness("rigid", [0.0, 0.0, 1.0]);
    open_on_occurrence(&mut h.app, vec![part], false);
    let d = h.app.dialog.as_ref().unwrap();
    let c = constraint(&h.app, d);
    assert!(matches!(c, MoveConstraint::FullyConstrained { .. }), "expected FullyConstrained, got {c:?}");
    let note = c.note().unwrap();
    assert!(note.contains("0 DOF") && note.contains("J1"), "reason should name 0 DOF and J1: {note}");
    assert!(!can_edit_values(&h.app, d));
    assert!(triad(&h.app, d).is_none(), "fully constrained part must show no triad");
    assert!(commands(&h.app, d).unwrap().is_empty(), "fully constrained part must emit no commands");
}

#[test]
fn a_grounded_component_moves_in_move_copy_and_stays_grounded() {
    // A design's first component is grounded when it is made; Move/Copy must still move it.
    let (mut h, base, part, _) = jointed_pair_harness("rigid", [0.0, 0.0, 1.0]);
    open_on_occurrence(&mut h.app, vec![base], false);
    {
        let d = h.app.dialog.as_ref().unwrap();
        let c = constraint(&h.app, d);
        assert!(matches!(c, MoveConstraint::Free), "a grounded component is free to move here, got {c:?}");
        assert!(can_edit_values(&h.app, d));
        assert!(triad(&h.app, d).is_some(), "a grounded component shows the triad");
    }
    type_x(&mut h, "10 mm");
    h.frames(2);
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let moved = cmds.iter().find(|(id, _)| id == "occurrence.move").expect("expected occurrence.move");
    assert_eq!(moved.1["occurrence"], json!(base));
    assert_eq!(moved.1["move_grounded"], json!(true), "the move must say it may move a grounded part: {cmds:?}");
    // The part joined to it moves with it in the commands themselves, so it also goes along when
    // the move is left pending for Capture Position, and in the preview.
    let moved_occs: Vec<u64> = cmds.iter().filter(|(id, _)| id == "occurrence.move").filter_map(|(_, p)| p["occurrence"].as_u64()).collect();
    assert!(moved_occs.contains(&part), "the joined part moves with the grounded base: {cmds:?}");
    let mut prev = Vec::new();
    preview(&h.app, h.app.dialog.as_ref().unwrap(), &mut prev);
    let prev_bodies: Vec<&str> = prev.first().and_then(|(_, p)| p["bodies"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(prev_bodies.contains(&"Body1") && prev_bodies.contains(&"Body2"), "the preview shows the joined part moving too: {prev_bodies:?}");
    for (id, p) in cmds {
        h.app.run(&id, p).unwrap();
    }
    h.settle();
    let center = |h: &mut crate::scenario::Harness, occ: u64| {
        h.app.run("occurrence.properties", json!({"occurrence": occ})).unwrap()["total"]["center_of_mass"][0].as_f64().unwrap()
    };
    assert!((center(&mut h, base) - 10.0).abs() < 1e-4, "the grounded base moved 10 mm along X");
    assert!((center(&mut h, part) - 10.0).abs() < 1e-4, "the part joined to it follows");
    assert!(h.app.session.doc.occurrences.iter().any(|o| o.id == base && o.grounded), "the base stays grounded");
}

#[test]
fn slider_joint_limits_triad_drag_and_drives_joint() {
    let (mut h, _, part, joint_id) = jointed_pair_harness("slider", [1.0, 0.0, 0.0]);
    open_on_occurrence(&mut h.app, vec![part], false);
    {
        let d = h.app.dialog.as_ref().unwrap();
        let c = constraint(&h.app, d);
        assert!(matches!(c, MoveConstraint::SingleJoint(ref j) if j.kind == JointKind::Slider), "expected SingleJoint Slider, got {c:?}");
        let note = c.note().unwrap();
        assert!(note.contains("J1") && note.contains("Slider"), "note should explain slider constraint: {note}");
        let t = triad(&h.app, d).expect("slider should show a 1-axis triad");
        assert!(t.translate && !t.rotate);
        assert_eq!(t.axes, [false, false, true], "only joint Z arrow should show");
        assert_eq!(t.rings, [false, false, false]);
        // Joint Z was created along world +X.
        assert!((t.frame[2].x - 1.0).abs() < 1e-6, "triad Z should align with world +X: {:?}", t.frame);
    }

    // Drag off-axis in world space (+25 X, +40 Y, +15 Z): only the projection onto joint Z (+X = +25) applies.
    let mut d = h.app.dialog.take().unwrap();
    drag(
        &h.app,
        &mut d,
        Drag { handle: gizmo::Handle::Axis(2), change: Change::Translate(Vec3::new(25.0, 40.0, 15.0)), started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let Kind::Move { ref x, ref y, ref z, .. } = d.kind else { panic!("expected Kind::Move") };
    assert_eq!(len(&h.app, x).unwrap(), 0.0, "constrained X stays 0");
    assert_eq!(len(&h.app, y).unwrap(), 0.0, "constrained Y stays 0");
    assert!((len(&h.app, z).unwrap() - 25.0).abs() < 1e-6, "free joint Z got +25 mm: {z}");

    let cmds = commands(&h.app, &d).unwrap();
    assert!(
        cmds.iter().any(|(id, p)| id == "joint.drive" && p["joint"] == json!(joint_id) && p["index"] == json!(0) && p["value"] == json!(25.0)),
        "expected joint.drive: {cmds:?}"
    );
    assert!(!cmds.iter().any(|(id, _)| id == "occurrence.move"), "must not emit occurrence.move: {cmds:?}");

    // Running the commands actually moves the slider occurrence to +25 mm along world X.
    for (id, p) in cmds {
        h.app.run(&id, p).unwrap();
    }
    let props = h.app.run("occurrence.properties", json!({"occurrence": part})).unwrap();
    let cx = props["total"]["center_of_mass"][0].as_f64().unwrap();
    assert!((cx - 25.0).abs() < 1e-4, "part should have slid to X=25 mm, got {cx}");
}

#[test]
fn revolute_joint_limits_triad_to_z_ring_and_drives_angle() {
    let (mut h, _, part, joint_id) = jointed_pair_harness("revolute", [0.0, 0.0, 1.0]);
    open_on_occurrence(&mut h.app, vec![part], false);
    {
        let d = h.app.dialog.as_ref().unwrap();
        let c = constraint(&h.app, d);
        assert!(matches!(c, MoveConstraint::SingleJoint(ref j) if j.kind == JointKind::Revolute), "expected SingleJoint Revolute, got {c:?}");
        let t = triad(&h.app, d).expect("revolute should show Z ring");
        assert!(!t.translate && t.rotate);
        assert_eq!(t.axes, [false, false, false]);
        assert_eq!(t.rings, [false, false, true]);
    }
    set_angles(&mut h, ["30 deg", "20 deg", "45 deg"]);
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let drive = cmds.iter().find(|(id, _)| id == "joint.drive").expect("expected joint.drive");
    assert_eq!(drive.1["joint"], json!(joint_id));
    assert_eq!(drive.1["index"], json!(0));
    let deg_val = drive.1["value"].as_f64().unwrap();
    assert!((deg_val - 45.0).abs() < 1e-6, "only Z angle (45 deg) should drive revolute, got {deg_val}");
}

/// A joint value that follows a parameter is not Move's to change: a cylindrical joint whose
/// angle follows `MoveAngle` slides in Move/Copy and its angle keeps the expression; a revolute
/// joint whose only value follows one is fully constrained and OK changes nothing.
#[test]
fn move_leaves_joint_values_that_follow_a_parameter_alone() {
    let (mut h, base, part, joint_id) = jointed_pair_harness("cylindrical", [0.0, 0.0, 1.0]);
    h.app.run("parameters.add", json!({"name": "MoveAngle", "expression": "0 deg"})).unwrap();
    h.app.run("joint.delete", json!({"joint": joint_id})).unwrap();
    let at = |occ: u64| json!({"occurrence": occ, "point": [0, 0, 0], "z": [0, 0, 1]});
    let create = |h: &mut crate::scenario::Harness, kind: &str, values: Value| {
        h.app.run("joint.create", json!({"name": "J2", "type": kind, "a": at(base), "b": at(part), "flip": true, "values": values})).unwrap()["joint"]
            .as_u64()
            .unwrap()
    };
    let joint_id = create(&mut h, "cylindrical", json!(["MoveAngle", 0]));
    h.settle();
    open_on_occurrence(&mut h.app, vec![part], false);
    {
        let d = h.app.dialog.as_ref().unwrap();
        let MoveConstraint::SingleJoint(j) = constraint(&h.app, d) else { panic!("expected SingleJoint") };
        assert_eq!(j.free_translate, [None, None, Some(1)], "the slide stays free");
        assert_eq!(j.free_rotate, [None; 3], "the angle follows MoveAngle");
        let t = triad(&h.app, d).expect("the slide's arrow shows");
        assert_eq!((t.axes, t.rings), ([false, false, true], [false; 3]));
    }
    if let Some(Kind::Move { z, rz, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        (*z, *rz) = ("5 mm".into(), "30 deg".into());
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let drives: Vec<&Value> = cmds.iter().filter(|(id, _)| id == "joint.drive").map(|(_, p)| p).collect();
    assert_eq!(drives.len(), 1, "only the slide is driven: {cmds:?}");
    assert_eq!((drives[0]["joint"].clone(), drives[0]["index"].clone()), (json!(joint_id), json!(1)), "{cmds:?}");
    assert!(drives[0].get("values").is_none(), "no value it didn't change is given: {cmds:?}");
    for (id, p) in cmds {
        h.app.run(&id, p).unwrap();
    }
    let joint = h.app.session.doc.assembly.joints.iter().find(|j| j.id == joint_id).unwrap();
    assert_eq!(joint.exprs.value(0), Some("MoveAngle"), "the angle still follows the parameter");
    assert!((joint.values[1].abs() - 5.0).abs() < 1e-6, "the slide moved 5 mm: {:?}", joint.values);

    h.app.dialog = None;
    h.app.run("joint.delete", json!({"joint": joint_id})).unwrap();
    let joint_id = create(&mut h, "revolute", json!(["MoveAngle"]));
    h.settle();
    open_on_occurrence(&mut h.app, vec![part], false);
    if let Some(Kind::Move { rz, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *rz = "30 deg".into();
    }
    let d = h.app.dialog.as_ref().unwrap();
    assert!(matches!(constraint(&h.app, d), MoveConstraint::FullyConstrained { .. }), "nothing is left for Move");
    assert!(triad(&h.app, d).is_none());
    assert!(commands(&h.app, d).unwrap().is_empty());
    let joint = h.app.session.doc.assembly.joints.iter().find(|j| j.id == joint_id).unwrap();
    assert_eq!(joint.exprs.value(0), Some("MoveAngle"));
}

#[test]
fn floating_rigid_chain_moves_together_in_move_copy() {
    let mut h = crate::scenario::Harness::new();
    let a = h.app.run("component.create", json!({"name": "A", "parent": "root", "activate": true, "grounded": false})).unwrap()["occurrence"]
        .as_u64()
        .unwrap();
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    let b = h.app.run("component.create", json!({"name": "B", "parent": "root", "activate": true, "grounded": false})).unwrap()["occurrence"]
        .as_u64()
        .unwrap();
    h.app.run("solid.box", json!({"corner": [10, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app
        .run(
            "joint.create",
            json!({
                "name": "J_float",
                "type": "rigid",
                "a": {"occurrence": a, "point": [10, 5, 5], "z": [1, 0, 0]},
                "b": {"occurrence": b, "point": [10, 5, 5], "z": [1, 0, 0]},
                "flip": true
            }),
        )
        .unwrap();
    h.settle();

    // Pick B (the non-anchor side of the floating rigid pair) and translate +50 mm along Y.
    open_on_occurrence(&mut h.app, vec![b], false);
    assert!(matches!(constraint(&h.app, h.app.dialog.as_ref().unwrap()), MoveConstraint::Free));
    if let Kind::Move { y, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *y = "50 mm".into();
    }
    let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let moved_occs: Vec<u64> = cmds.iter().filter(|(id, _)| id == "occurrence.move").filter_map(|(_, p)| p["occurrence"].as_u64()).collect();
    assert!(moved_occs.contains(&a) && moved_occs.contains(&b), "both A and B should move together: {moved_occs:?}");
    let mut prev = Vec::new();
    preview(&h.app, h.app.dialog.as_ref().unwrap(), &mut prev);
    let prev_bodies: Vec<&str> = prev.first().and_then(|(_, p)| p["bodies"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    assert!(prev_bodies.contains(&"Body1") && prev_bodies.contains(&"Body2"), "preview should include both A and B: {prev_bodies:?}");
}

#[test]
fn slider_joint_clamps_triad_drag_and_commands_to_limits() {
    let (mut h, _, part, joint_id) = jointed_pair_harness("slider", [0.0, 0.0, 1.0]);
    h.app.run("joint.limits", json!({"joint": joint_id, "min": 0.0, "max": 15.0})).unwrap();
    h.settle();
    open_on_occurrence(&mut h.app, vec![part], false);

    // Drag past the 15 mm upper limit (+40 mm along Z): drag clamps to 15 mm.
    let mut d = h.app.dialog.take().unwrap();
    drag(
        &h.app,
        &mut d,
        Drag { handle: gizmo::Handle::Axis(2), change: Change::Translate(Vec3::new(0.0, 0.0, 40.0)), started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let Kind::Move { ref z, .. } = d.kind else { panic!("expected Kind::Move") };
    assert!((len(&h.app, z).unwrap() - 15.0).abs() < 1e-6, "drag should clamp to 15 mm limit, got {z}");

    // Typing past the limit also clamps preview and commands to 15 mm.
    if let Kind::Move { z, .. } = &mut d.kind {
        *z = "100 mm".into();
    }
    let cmds = commands(&h.app, &d).unwrap();
    assert!(
        cmds.iter().any(|(id, p)| id == "joint.drive" && p["joint"] == json!(joint_id) && p["index"] == json!(0) && p["value"] == json!(15.0)),
        "commands should clamp to 15 mm limit: {cmds:?}"
    );
    let mut prev = Vec::new();
    preview(&h.app, &d, &mut prev);
    assert_eq!(prev.len(), 1);
    assert_eq!(prev[0].1["translate"], json!(["0 mm", "0 mm", "15 mm"]), "preview should clamp to 15 mm: {prev:?}");
}

/// Keep Axes With Body: a box with an upright Center Pole (an axis held by two fixed points)
/// through its middle, and a second box apart from it.
mod keep_axes {
    use serde_json::json;

    use crate::scenario::Harness;

    fn box_with_pole() -> (Harness, u64) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
        h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [40, 40, 0], "operation": "new_body"})).unwrap();
        h.app.run("construct.axis.two_points", json!({"a": {"point": [10, 10, 0]}, "b": {"point": [10, 10, 10]}, "name": "Center Pole"})).unwrap();
        h.settle();
        let pole = h.app.session.doc.features.last().unwrap().id;
        (h, pole)
    }

    /// Where the upright pole stands: its line's x and y (its point is at z = 0, where it was
    /// drawn, and a move along X keeps it upright).
    fn pole_foot(h: &Harness) -> (f64, f64) {
        let st = h.app.session.model.state();
        let c = st.construct.iter().find(|c| c.name == "Center Pole").expect("a pole");
        let solidcraft_engine::doc::construct::ConstructGeom::Axis { origin, dir } = c.geom else { panic!("not an axis") };
        assert!(dir.x.abs() < 1e-9 && dir.y.abs() < 1e-9, "the pole stays upright: {dir:?}");
        (origin.x, origin.y)
    }

    /// Move Body1 30 mm along X with the Move window, Keep Axes With Body set to `keep`.
    fn move_body1(h: &mut Harness, keep: Option<bool>) {
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.app.start("solid.move");
        let d = h.app.dialog.as_mut().unwrap();
        if let crate::dialogs::Kind::Move { x, .. } = &mut d.kind {
            *x = "30 mm".into();
        }
        if let Some(keep) = keep {
            d.extra.insert("keep_axes".into(), json!(keep));
        }
        let d = h.app.dialog.take().unwrap();
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        h.app.run("solid.move", p).unwrap();
        h.settle();
    }

    #[test]
    fn moving_a_body_takes_its_center_pole_along_only_when_ticked() {
        for (keep, foot) in [(Some(true), 40.0), (Some(false), 10.0), (None, 10.0)] {
            let (mut h, _) = box_with_pole();
            move_body1(&mut h, keep);
            let (x, y) = pole_foot(&h);
            assert!((x - foot).abs() < 1e-6 && (y - 10.0).abs() < 1e-6, "keep {keep:?}: the pole stands at ({x}, {y})");
        }
    }

    /// The option starts unticked, so an ordinary Move moves what it always did.
    #[test]
    fn the_option_starts_unticked() {
        let (mut h, _) = box_with_pole();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.app.start("solid.move");
        assert!(!crate::dialogs_move::keeps_axes(&h.app, h.app.dialog.as_ref().unwrap()));
    }

    /// Editing a Move keeps the constructions it was saved with while its bodies and the option
    /// stay as they were, rather than working them out again.
    #[test]
    fn an_edited_move_keeps_the_poles_it_carried() {
        let (mut h, pole) = box_with_pole();
        move_body1(&mut h, Some(true));
        let mv = h.app.session.doc.features.last().unwrap().id;
        let d = crate::dialogs::for_feature(&h.app, mv, None).unwrap();
        assert!(crate::dialogs_move::keeps_axes(&h.app, &d));
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        assert_eq!(p["carry"], json!([pole]), "{p}");
    }

    /// A pole that misses the moved body stays, ticked or not.
    #[test]
    fn a_pole_away_from_the_moved_body_stays() {
        let (mut h, _) = box_with_pole();
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body2"}]})).unwrap();
        h.app.start("solid.move");
        let d = h.app.dialog.as_mut().unwrap();
        if let crate::dialogs::Kind::Move { x, .. } = &mut d.kind {
            *x = "30 mm".into();
        }
        d.extra.insert("keep_axes".into(), json!(true));
        let d = h.app.dialog.take().unwrap();
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        assert!(p.get("carry").is_none(), "{p}");
    }

    /// An axis that also reads a body (from a point on the box to a fixed point) is not a Center
    /// Pole: it stays when the box moves, ticked or not, though its line meets the box.
    #[test]
    fn an_axis_held_by_the_body_and_a_fixed_point_stays() {
        let (mut h, pole) = box_with_pole();
        h.app.run("construct.axis.two_points", json!({"a": {"vertex": [20, 20, 10]}, "b": {"point": [30, 30, 20]}, "name": "Tether"})).unwrap();
        h.settle();
        let tether = h.app.session.doc.features.last().unwrap().id;
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.app.start("solid.move");
        let d = h.app.dialog.as_mut().unwrap();
        d.extra.insert("keep_axes".into(), json!(true));
        let d = h.app.dialog.take().unwrap();
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        assert_eq!(p["carry"], json!([pole]), "only the Center Pole, not the tether {tether}: {p}");
    }

    /// Ticking the option on an edited Move finds the poles where the bodies were before it: a
    /// Move that left the pole behind, edited with the option ticked, takes it along.
    #[test]
    fn ticking_the_option_on_an_edited_move_finds_the_pole_it_left() {
        let (mut h, pole) = box_with_pole();
        move_body1(&mut h, Some(false));
        assert_eq!(pole_foot(&h), (10.0, 10.0));
        let mv = h.app.session.doc.features.last().unwrap().id;
        let mut d = crate::dialogs::for_feature(&h.app, mv, None).unwrap();
        assert!(!crate::dialogs_move::keeps_axes(&h.app, &d));
        d.extra.insert("keep_axes".into(), json!(true));
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        assert_eq!(p["carry"], json!([pole]), "{p}");
    }

    /// Unticking the option on an edited Move drops the poles it carried but keeps the
    /// constructions it was saved leaving behind, so an axis on the body still stays.
    #[test]
    fn unticking_the_option_keeps_what_the_move_leaves_behind() {
        let (mut h, pole) = box_with_pole();
        h.app.run("construct.axis.edge", json!({"edge": {"edge": [10, 0, 10]}, "name": "Rim"})).unwrap();
        h.settle();
        let rim = h.app.session.doc.features.last().unwrap().id;
        h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [30, 0, 0], "carry": [pole], "leave": [rim]})).unwrap();
        h.settle();
        let mv = h.app.session.doc.features.last().unwrap().id;
        let mut d = crate::dialogs::for_feature(&h.app, mv, None).unwrap();
        assert!(crate::dialogs_move::keeps_axes(&h.app, &d));
        d.extra.insert("keep_axes".into(), json!(false));
        let p = crate::dialogs_move::params(&h.app, &d).unwrap();
        assert!(p.get("carry").is_none(), "{p}");
        assert_eq!(p["leave"], json!([rim]), "{p}");
    }
}

/// #22900: Point to Point with several To points makes a copy at each, moved from From to it,
/// and the original stays where it was. Create Copy ticks itself.
#[test]
fn point_to_point_copies_to_each_to_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
        d.inputs = inputs(POINT_TO_POINT);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        let at = |x: f64, y: f64| Sel::Vertex { body: String::new(), point: Vec3::new(x, y, 0.0) };
        d.inputs[1].items = vec![at(0.0, 0.0)];
        // Two places on one face, as two clicks on the ground plate pick them.
        let on_face = |x: f64, y: f64| Sel::Face { body: "Body1".into(), index: 0, point: Vec3::new(x, y, 0.0) };
        d.inputs[2].toggle(vec![on_face(30.0, 0.0)]);
        d.inputs[2].toggle(vec![on_face(0.0, 40.0)]);
        assert_eq!(d.inputs[2].items.len(), 2, "a second click on the same face adds a To point");
    }
    let d = h.app.dialog.clone().unwrap();
    assert!(several_destinations(&d));
    let cmds = commands(&h.app, &d).unwrap();
    let moves: Vec<_> = cmds.iter().filter(|(id, _)| id == "solid.move").map(|(_, p)| (p["translate"].clone(), p["copy"].clone())).collect();
    assert_eq!(
        moves,
        vec![(json!([mm(30.0), mm(0.0), mm(0.0)]), json!(true)), (json!([mm(0.0), mm(40.0), mm(0.0)]), json!(true))],
        "one copy per To point"
    );
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_none(), "OK ran");
    let st = h.app.session.model.state();
    let mut mins: Vec<(i64, i64)> = st.bodies.iter().map(|b| b.mesh().bounds().min).map(|m| (m.x.round() as i64, m.y.round() as i64)).collect();
    mins.sort();
    assert_eq!(mins, vec![(0, 0), (0, 40), (30, 0)], "the original stays and a copy stands at each To point");

    // One To point is still a plain move unless Create Copy is ticked.
    let mut one = d.clone();
    one.inputs[2].items.truncate(1);
    one.extra.remove("copy");
    assert!(!several_destinations(&one));
}

/// #24384: three clicks on one face are three To points, and the list shows each as its own row,
/// told apart by where it is; taking one row out leaves the other two.
#[test]
fn the_to_list_shows_each_point_picked_on_one_face() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.start("solid.move");
    let mut d = app.dialog.clone().unwrap();
    d.kind = kind(POINT_TO_POINT, &app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    let on_face = |x: f64, y: f64| Sel::Face { body: "Body1".into(), index: 0, point: Vec3::new(x, y, 20.0) };
    for (x, y) in [(5.0, 5.0), (10.0, 5.0), (15.0, 15.0)] {
        d.inputs[2].toggle(vec![on_face(x, y)]);
    }
    let rows = d.listed_items(&app.session, 2);
    assert_eq!(rows, vec![on_face(5.0, 5.0), on_face(10.0, 5.0), on_face(15.0, 15.0)], "a row for each point, not one for the face");
    let names = app.preferences.origin_plane_names;
    let labels: Vec<String> = rows.iter().map(|r| crate::dialogs::selection_label(&app.session, names, &d, &d.inputs[2], r)).collect();
    assert_eq!(labels[1], "Body1 · face 0 · (10.00, 5.00, 20.00) mm", "a row says where its point is");
    assert!(labels[0] != labels[1] && labels[1] != labels[2], "the rows can be told apart: {labels:?}");
    d.remove_listed(&app.session, 2, 1, &rows[1]);
    assert_eq!(d.inputs[2].items, vec![on_face(5.0, 5.0), on_face(15.0, 15.0)], "only that row's point goes");
}

/// #24375: Esc on point to point with To places picked empties the places and keeps the
/// dialog open; the next Esc closes it. The places the user just picked are cancellable
/// instead of the press cancelling something older.
#[test]
fn escape_empties_pending_to_points_before_closing() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
        d.inputs = inputs(POINT_TO_POINT);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(0.0, 0.0, 0.0) }];
        let on_face = |x: f64, y: f64| Sel::Face { body: "Body1".into(), index: 0, point: Vec3::new(x, y, 0.0) };
        d.inputs[2].toggle(vec![on_face(30.0, 0.0)]);
        d.inputs[2].toggle(vec![on_face(0.0, 40.0)]);
    }
    h.step(&json!({"key": "Escape"})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs[2].items, [], "the first Esc empties the To places");
    assert_eq!(d.inputs[0].items.body_names(), ["Body1"], "what was picked before stays");
    assert_eq!(d.inputs[1].items.len(), 1, "the From point stays");
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.dialog.is_none(), "the second Esc closes the dialog");
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "nothing was applied");
}

/// #24375 with #14205: while an apply is computing, Esc still cancels the operation, not the
/// places: clearing the lists must not swallow the press that ends the running job.
#[test]
fn escape_while_move_computes_cancels_the_operation_not_the_places() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
        d.inputs = inputs(POINT_TO_POINT);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(0.0, 0.0, 0.0) }];
        let on_face = |x: f64, y: f64| Sel::Face { body: "Body1".into(), index: 0, point: Vec3::new(x, y, 0.0) };
        d.inputs[2].toggle(vec![on_face(30.0, 0.0)]);
        d.inputs[2].toggle(vec![on_face(0.0, 40.0)]);
    }
    let (_finish, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds: Vec::new(),
        progress: Default::default(),
        quality: Default::default(),
    });
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.applying.is_none(), "Esc cancels the operation that was computing");
    assert!(h.app.dialog.is_none(), "and closes the dialog, as before");
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "nothing was applied");
}

#[test]
fn pen_and_finger_taps_finish_move_only_on_empty_canvas() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for (source, pencil, empty) in [
        (Source::Pen, false, true),
        (Source::Touch, false, true),
        (Source::Touch, true, true),
        (Source::Mouse, false, true),
        (Source::Pen, false, false),
    ] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pencil_mode = pencil;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *x = "10 mm".into();
        }
        h.frames(4);
        let drawable = h.app.viewport.layout.as_ref().unwrap().drawable;
        let pos = if empty {
            drawable.left_top() + egui::vec2(40.0, 80.0)
        } else {
            let [x, y] = h.at(&json!({"world":[15,10,20]})).unwrap();
            egui::pos2(x as f32, y as f32)
        };
        for (phase, time) in [(Phase::Down, 1.0), (Phase::Up, 1.1)] {
            let pressed = phase == Phase::Down;
            let mut event = PointerEvent::new(source, 1, phase, pos, time);
            event.buttons = u16::from(pressed);
            event.button = Some(0);
            let mut input = PointerFrame::default();
            input.push(event);
            let mut events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ];
            if source == Source::Touch {
                events.push(egui::Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(1),
                    phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                    pos,
                    force: None,
                });
                if !pressed {
                    events.push(egui::Event::PointerGone);
                }
            }
            h.frame_with_input(events, input);
        }
        h.frames_after_preview(4);
        let finishes = source != Source::Mouse && empty;
        assert_eq!(h.app.dialog.is_none(), finishes, "{source:?}, empty: {empty}");
        if finishes {
            assert!(h.app.session.doc.features.iter().any(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Move { .. })));
            let count = h.app.session.doc.features.len();
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.features.len(), count - 1, "one undo removes the move");
        }
    }
}

#[test]
fn empty_taps_follow_eguis_click_slop() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for (slop, movement, finishes) in [(2.0, 5.0, false), (30.0, 20.0, true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pencil_mode = false;
        h.app.preferences.touchscreen_navigation = false;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *x = "10 mm".into();
        }
        h.frames(4);
        h.ctx.options_mut(|options| options.input_options.max_click_dist = slop);
        let from = h.app.viewport.layout.as_ref().unwrap().drawable.left_top() + egui::vec2(40.0, 80.0);
        let to = from + egui::vec2(movement, 0.0);
        for (phase, at, time) in [(Phase::Down, from, 1.0), (Phase::Move, to, 1.05), (Phase::Up, to, 1.1)] {
            let mut event = PointerEvent::new(Source::Touch, 1, phase, at, time);
            event.buttons = u16::from(phase != Phase::Up);
            event.button = (phase != Phase::Move).then_some(0);
            let mut events = vec![egui::Event::PointerMoved(at)];
            if phase != Phase::Move {
                events.push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed: phase == Phase::Down,
                    modifiers: Default::default(),
                });
            }
            h.frame_with_input(events, PointerFrame { events: vec![event], ..Default::default() });
            if phase == Phase::Move {
                assert_eq!(h.ctx.input(|input| input.pointer.could_any_button_be_click()), finishes, "egui classifies the contact");
            }
        }
        h.frames_after_preview(4);
        assert_eq!(h.app.dialog.is_none(), finishes, "egui's click decision controls empty-tap completion");
    }
}

#[test]
fn an_empty_tap_waits_for_typing_and_is_dropped_on_contact_loss() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for (source, pencil) in [(Source::Pen, false), (Source::Touch, true)] {
        for (lost, cancelled, dropped) in [(false, false, 0), (true, false, 0), (false, true, 0), (false, false, 1)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.pencil_mode = pencil;
            h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
            h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            h.app.start("solid.move");
            if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                *x = "10 mm".into();
            }
            h.frames_after_preview(4);
            assert!(h.app.applying.is_none());
            h.ctx.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
            });
            let pos = h.app.viewport.layout.as_ref().unwrap().drawable.left_top() + egui::vec2(40.0, 80.0);
            let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let mut input = PointerFrame::default();
            for (phase, time) in [(Phase::Down, 1.0), (Phase::Up, 1.1)] {
                let mut event = PointerEvent::new(source, 1, phase, pos, time);
                event.buttons = u16::from(phase == Phase::Down);
                event.button = Some(0);
                input.push(event);
            }
            let mut events = vec![egui::Event::Text("2".into()), egui::Event::PointerMoved(pos), button(true), button(false)];
            if source == Source::Touch {
                for phase in [egui::TouchPhase::Start, egui::TouchPhase::End] {
                    events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None });
                }
                events.push(egui::Event::PointerGone);
            }
            h.frame_with_input(events, input);
            assert!(h.app.dialog.is_some() && h.app.applying.is_none(), "an empty canvas tap waits while typing is read");
            let mut next = PointerFrame { lost, dropped, ..Default::default() };
            if cancelled {
                next.push(PointerEvent::new(source, 1, Phase::Cancel, pos, 1.2));
            }
            let events = if lost { vec![egui::Event::WindowFocused(false), egui::Event::PointerGone] } else { Vec::new() };
            h.frame_with_input(events, next);
            h.frames_after_preview(4);
            assert_eq!(
                h.app.dialog.is_some(),
                lost || cancelled || dropped != 0,
                "interrupted input cancels a held tap; otherwise its replay confirms Move"
            );
        }
    }
}

#[test]
fn empty_tap_keeps_an_invalid_move_open_like_ok() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    h.app.start("solid.move");
    if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *x = "missing_parameter".into();
    }
    let before = h.app.session.doc.to_json();
    assert!(crate::dialogs::finish_on_empty_tap(&mut h.app));
    h.frames_after_preview(4);
    assert!(h.app.dialog.is_some(), "invalid expressions keep the tool open");
    assert_eq!(h.app.session.doc.to_json(), before);
}

#[test]
fn empty_tap_finishes_only_transform_and_pattern_dialogs() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for command in [
        "solid.move",
        "solid.scale",
        "solid.transform_face",
        "solid.pattern.rectangular",
        "solid.pattern.circular",
        "solid.pattern.path",
        "sketch.move",
        "sketch.transform",
        "sketch.scale",
        "sketch.pattern.rectangular",
        "sketch.pattern.circular",
        "solid.extrude",
        "sketch.offset",
    ] {
        h.app.dialog = Dialog::for_command(&h.app, command);
        assert!(h.app.dialog.is_some(), "{command}");
        let expected = !matches!(command, "solid.extrude" | "sketch.offset");
        assert_eq!(crate::dialogs::finish_on_empty_tap(&mut h.app), expected, "{command}");
        assert_eq!(h.app.dialog.as_ref().unwrap().confirm, expected, "{command}");
    }
}

#[test]
fn empty_taps_keep_a_waiting_pick_field_open() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for source in [Source::Pen, Source::Touch] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pencil_mode = source == Source::Touch;
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("solid.move");
        if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *x = "10 mm".into();
        }
        h.frames_after_preview(4);
        h.step(&json!({"click":{"handle":"dialog:Selection"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().awaiting_pick);
        let keyboard = h.ctx.memory(|memory| memory.focused());
        let before = h.app.session.doc.to_json();
        let pos = h.app.viewport.layout.as_ref().unwrap().drawable.left_top() + egui::vec2(40.0, 80.0);
        for (phase, time) in [(Phase::Down, 1.0), (Phase::Up, 1.1)] {
            let pressed = phase == Phase::Down;
            let mut event = PointerEvent::new(source, 1, phase, pos, time);
            event.buttons = u16::from(pressed);
            event.button = Some(0);
            let mut events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
            ];
            if source == Source::Touch {
                events.push(egui::Event::Touch {
                    device_id: egui::TouchDeviceId(1),
                    id: egui::TouchId(1),
                    phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                    pos,
                    force: None,
                });
                if !pressed {
                    events.push(egui::Event::PointerGone);
                }
            }
            h.frame_with_input(events, PointerFrame { events: vec![event], ..Default::default() });
        }
        h.frames_after_preview(4);
        assert!(h.app.dialog.is_some(), "an empty tap keeps a waiting pick field open");
        assert!(h.app.dialog.as_ref().unwrap().awaiting_pick);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), keyboard);
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

#[test]
fn empty_taps_replay_after_trailing_typing() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for source in [Source::Pen, Source::Touch] {
        for (frames, lost) in [(1, false), (2, false), (1, true), (2, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.pencil_mode = source == Source::Touch;
            h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
            h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            h.app.start("solid.move");
            if let Kind::Move { x, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                *x = "10 mm".into();
            }
            h.frames_after_preview(4);
            h.ctx.memory_mut(|memory| {
                if let Some(focused) = memory.focused() {
                    memory.surrender_focus(focused);
                }
            });
            let pos = h.app.viewport.layout.as_ref().unwrap().drawable.left_top() + egui::vec2(40.0, 80.0);
            let mut input = PointerFrame::default();
            let mut events = vec![egui::Event::PointerMoved(pos)];
            for (phase, time) in [(Phase::Down, 1.0), (Phase::Up, 1.1)] {
                let pressed = phase == Phase::Down;
                let mut event = PointerEvent::new(source, 1, phase, pos, time);
                event.buttons = u16::from(pressed);
                event.button = Some(0);
                input.push(event);
                events.push(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
                if source == Source::Touch {
                    events.push(egui::Event::Touch {
                        device_id: egui::TouchDeviceId(1),
                        id: egui::TouchId(1),
                        phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                        pos,
                        force: None,
                    });
                }
            }
            if source == Source::Touch {
                events.push(egui::Event::PointerGone);
            }
            events.push(egui::Event::Text("2".into()));
            h.frame_with_input(events, input);
            assert!(h.app.dialog.is_some() && h.app.applying.is_none());
            for _ in 1..frames {
                h.frame_with_input(vec![egui::Event::Text("3".into())], PointerFrame::default());
                assert!(h.app.dialog.is_some() && h.app.applying.is_none());
            }
            let events = if lost { vec![egui::Event::WindowFocused(false), egui::Event::PointerGone] } else { Vec::new() };
            h.frame_with_input(events, PointerFrame { lost, ..Default::default() });
            let replay = (
                h.ctx.input(|i| (i.pointer.any_click(), i.pointer.could_any_button_be_click(), i.events.clone())),
                h.app.held_click.len(),
                h.app.pointers.tool_tap(true),
            );
            h.frames_after_preview(4);
            assert_eq!(
                h.app.dialog.is_none(),
                !lost,
                "an empty tap after trailing typing finishes when it replays: {source:?}, frames={frames}, lost={lost}, replay={replay:?}, dialog={:?}",
                h.app.dialog.as_ref().map(|d| (&d.kind, &d.error, d.awaiting_pick, d.confirm))
            );
        }
    }
}

#[test]
fn empty_taps_leave_pattern_markers_available_for_selection() {
    use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
    for source in [Source::Pen, Source::Touch, Source::Mouse] {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.pencil_mode = source == Source::Touch;
        h.app.set_origin_shown(false);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Seed"})).unwrap();
        h.app
            .run("solid.pattern.rectangular", json!({"bodies":["Seed"],"dir1":[1,0,0],"count1":4,"spacing1":20,"skip":[4],"name":"Copies"}))
            .unwrap();
        h.call("ui.editFeature", json!({"feature":"Copies"}));
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.camera", json!({"target":[36,5,0],"distance":150}));
        h.frames_after_preview(4);
        h.step(&json!({"click":{"handle":"dialog:section:Direction 2"}})).unwrap();
        h.settle();
        assert_eq!(crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap()), [4]);
        let [x, y] = h.at(&json!({"handle":"pattern:instance:4"})).unwrap();
        let tap = |h: &mut crate::scenario::Harness, pos, id| {
            for (phase, time) in [(Phase::Down, 1.0), (Phase::Up, 1.1)] {
                let pressed = phase == Phase::Down;
                let mut event = PointerEvent::new(source, id, phase, pos, time);
                event.buttons = u16::from(pressed);
                event.button = Some(0);
                let mut events = vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() },
                ];
                if source == Source::Touch {
                    events.push(egui::Event::Touch {
                        device_id: egui::TouchDeviceId(1),
                        id: egui::TouchId(id as u64),
                        phase: if pressed { egui::TouchPhase::Start } else { egui::TouchPhase::End },
                        pos,
                        force: None,
                    });
                    if !pressed {
                        events.push(egui::Event::PointerGone);
                    }
                }
                h.frame_with_input(events, PointerFrame { events: vec![event], ..Default::default() });
            }
            (h.ctx.input(|i| (i.pointer.any_click(), i.pointer.could_any_button_be_click(), i.pointer.interact_pos())), h.app.viewport.hover.clone())
        };
        let marker_input = tap(&mut h, egui::pos2(x as f32, y as f32), 1);
        h.frames_after_preview(4);
        assert!(h.app.dialog.is_some(), "a tap on a pattern marker keeps the pattern open");
        assert!(
            crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap()).is_empty(),
            "the excluded marker is restored: {source:?}, input={marker_input:?}, skipped={:?}, active={}",
            h.app.dialog.as_ref().unwrap().pattern_skipped(),
            crate::pattern_skip::active(&h.app)
        );
        let empty = h.app.viewport.layout.as_ref().unwrap().drawable.left_top() + egui::vec2(40.0, 80.0);
        let _ = tap(&mut h, empty, 2);
        h.frames_after_preview(4);
        assert_eq!(h.app.dialog.is_none(), source != Source::Mouse, "only a tap away from the pattern markers finishes");
    }
}

/// #28157: clearing X/Y/Z, RX/RY/RZ, or Angle in Move must treat the empty field as 0 instead of
/// failing with `expression: empty expression`.
#[test]
fn clearing_move_fields_defaults_to_zero_without_error() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let app = SolveApp::new(s, Services::default());

    // Translate: cleared X and Z default to 0 mm while Y stays 15 mm.
    let mut translate = move_dialog(TRANSLATE);
    if let Kind::Move { x, y, z, .. } = &mut translate.kind {
        x.clear();
        *y = "15 mm".into();
        z.clear();
    }
    let p = params(&app, &translate).expect("Translate with cleared X/Z must not error");
    assert_eq!(p["translate"], json!(["0 mm", "15 mm", "0 mm"]));
    assert_eq!(len(&app, "").unwrap(), 0.0);

    // Free Move: cleared translation and rotation axes default to 0.
    let mut free = move_dialog(FREE);
    if let Kind::Move { x, y, z, rx, ry, rz, .. } = &mut free.kind {
        x.clear();
        *y = "5 mm".into();
        z.clear();
        rx.clear();
        *ry = "30 deg".into();
        rz.clear();
    }
    let steps = commands(&app, &free).expect("Free Move with cleared axes must not error");
    assert_eq!(steps.len(), 1, "Free Move emits one combined solid.move step");
    assert_eq!(steps[0].1["translate"], json!(["0 mm", "5 mm", "0 mm"]));
    assert_eq!(steps[0].1["axis"], json!([0, 1, 0]));
    assert_eq!(steps[0].1["angle"], json!("30 deg"));

    // Rotate: cleared Angle defaults to 0 deg.
    let mut rotate = move_dialog(ROTATE);
    rotate.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    if let Kind::Move { angle, .. } = &mut rotate.kind {
        angle.clear();
    }
    let p = params(&app, &rotate).expect("Rotate with cleared Angle must not error");
    assert_eq!(p["angle"], json!("0 deg"));
    assert_eq!(ang(&app, "").unwrap(), 0.0);
}

/// #32468: snapped Move/Copy triad drags (including 3D ball drags whose view-plane snap does not
/// fall on integer world axes) follow Preferences › Length decimals instead of writing 12-digit
/// model floats, while free (Alt) drags retain full precision.
#[test]
fn snapped_move_drags_follow_length_decimals_and_free_drag_keeps_precision() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.cam.distance = 200.0;
    app.preferences.length_decimals = 2;

    let delta = Vec3::new(-192.760594754321, -192.408620015432, -98.662434869123);
    let mut d = move_dialog(FREE);
    crate::tool_modifiers::set_manipulator_free(false);
    drag(
        &app,
        &mut d,
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Ball, change: Change::Translate(delta), started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let Kind::Move { x, y, z, .. } = &d.kind else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("-192.76 mm", "-192.41 mm", "-98.66 mm"));

    // Whole-number snapped drags omit redundant trailing zeros ("20 mm", not "20.00 mm").
    let mut whole = move_dialog(FREE);
    let axis_x =
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Axis(0), change: Change::Translate(Vec3::new(20.0, 0.0, 0.0)), started: true, done: true };
    drag(&app, &mut whole, axis_x, solidcraft_engine::view::GridDrawContext::default());
    let Kind::Move { x, y, z, .. } = &whole.kind else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("20 mm", "0 mm", "0 mm"));

    // Respects a coarser Length decimals setting too when the zoom snap step allows it.
    app.preferences.length_decimals = 1;
    let mut d1 = move_dialog(FREE);
    drag(
        &app,
        &mut d1,
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Ball, change: Change::Translate(delta), started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    let Kind::Move { x, y, z, .. } = &d1.kind else { panic!("not a move") };
    assert_eq!((x.as_str(), y.as_str(), z.as_str()), ("-192.8 mm", "-192.4 mm", "-98.7 mm"));

    // Free drag (Alt held) keeps full model precision rather than rounding to Length decimals.
    let mut free = move_dialog(FREE);
    crate::tool_modifiers::set_manipulator_free(true);
    drag(
        &app,
        &mut free,
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Ball, change: Change::Translate(delta), started: true, done: true },
        solidcraft_engine::view::GridDrawContext::default(),
    );
    crate::tool_modifiers::set_manipulator_free(false);
    let Kind::Move { x, y, z, .. } = &free.kind else { panic!("not a move") };
    assert_eq!(x.as_str(), crate::length_input::model(&app.session.doc, delta.x));
    assert_eq!(y.as_str(), crate::length_input::model(&app.session.doc, delta.y));
    assert_eq!(z.as_str(), crate::length_input::model(&app.session.doc, delta.z));
}

/// A Move/Copy opened from the viewport's right-click menu starts with its pivot on the point
/// under the cursor.
fn menu_move(over: Option<(&str, [f64; 3])>) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "corner": [100, 0, 0]})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
    app.menu.target = crate::context_menu::Target::Viewport;
    (app.menu.note_body, app.menu.note_at) = match over {
        Some((body, at)) => (Some(body.to_string()), Some(at)),
        None => (None, None),
    };
    app.start("solid.move");
    start_at_menu_point(&mut app);
    app
}

#[test]
fn a_right_click_start_puts_the_triad_on_the_clicked_point() {
    let at = [3.0, 5.0, 20.0];
    let app = menu_move(Some(("Body1", at)));
    let d = app.dialog.as_ref().unwrap();
    let triad = triad(&app, d).expect("a triad for the picked body");
    assert!((triad.center - Vec3::new(at[0], at[1], at[2])).len() < 1e-9, "the triad sits where the right-click was");
    // OK turns about it and saves it as the move's origin.
    let mut d = d.clone();
    let Kind::Move { rz, .. } = &mut d.kind else { panic!("not a move") };
    *rz = "90 deg".into();
    let p = params(&app, &d).unwrap();
    let origin: Vec<f64> = p["origin"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().trim_end_matches(" mm").parse().unwrap()).collect();
    assert!(origin.iter().zip(at).all(|(a, b)| (a - b).abs() < 1e-6), "origin {origin:?}");
}

#[test]
fn without_a_clicked_point_the_triad_stays_on_the_body() {
    let app = menu_move(None);
    let d = app.dialog.as_ref().unwrap();
    assert!(items(d, 1).is_empty());
    let centre = bodies_center(&app, d).unwrap();
    assert!((triad(&app, d).unwrap().center - centre).len() < 1e-9);
}

#[test]
fn a_click_on_another_body_does_not_start_the_pivot() {
    let app = menu_move(Some(("Body2", [105.0, 5.0, 20.0])));
    assert!(items(app.dialog.as_ref().unwrap(), 1).is_empty(), "the point is not on a picked body");
}

/// The viewport menu's Move/Copy on a face of Body1, at `at`.
fn menu_move_on_face(at: [f64; 3]) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    pick_face_and_open(&mut app, at);
    app
}

fn pick_face_and_open(app: &mut SolveApp, at: [f64; 3]) {
    let index = {
        let world = crate::open_meshing::session_world(&app.session);
        world.body("Body1").unwrap().body.face_at_point(Vec3::from(at)).unwrap().unwrap()
    };
    app.menu.target = crate::context_menu::Target::Viewport;
    app.menu.face = Some(Sel::Face { body: "Body1".into(), index, point: Vec3::from(at) });
    (app.menu.note_body, app.menu.note_at) = (Some("Body1".into()), Some(at));
    app.start("solid.move");
    assert!(start_on_face(app), "the face is taken");
}

/// A right-click at `at` on Body1 with `selected` picked before, then Move/Copy from the list or
/// from the ring round it, as the viewport's menu runs them.
fn right_click_move(selected: &[Sel], at: [f64; 3], ring: bool) -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.run("select.set", json!({ "items": selected })).unwrap();
    let point = Vec3::from(at);
    let index = crate::open_meshing::session_world(&app.session).body("Body1").unwrap().body.face_at_point(point).unwrap().unwrap();
    app.viewport.hover = Some(crate::viewport::Hit::Face { body: "Body1".into(), index, point });
    crate::context_menu::open(&mut app, egui::pos2(400.0, 300.0), Default::default());
    assert!(app.menu.face.is_some(), "the menu knows the face under the pointer");
    let rows = if ring { crate::context_menu::radial_items(&app) } else { crate::context_menu::items(&app, &crate::context_menu::Target::Viewport) };
    let label = if !ring && selected.is_empty() { "Move/Copy Face" } else { "Move/Copy" };
    let row = rows.iter().find(|i| i.label == label).unwrap_or_else(|| panic!("{label} is offered"));
    crate::context_menu::run_item(&mut app, row, egui::pos2(400.0, 300.0));
    app
}

/// Move/Copy from the right-click menu moves what is selected, with the gizmo where the click was:
/// a selected body as a body, from the list and from the ring. With nothing selected the list's row
/// moves the face under the pointer, and the ring moves its body (#34360 review).
#[test]
fn a_right_click_moves_what_is_selected_about_the_clicked_point() {
    let at = [3.0, 5.0, 20.0];
    let body = Sel::Body { name: "Body1".into() };
    for (selected, ring, moves_body) in
        [(vec![body.clone()], false, true), (vec![body.clone()], true, true), (Vec::new(), true, true), (Vec::new(), false, false)]
    {
        let app = right_click_move(&selected, at, ring);
        let d = app.dialog.as_ref().expect("Move/Copy opens");
        let case = format!("{} selected, from the {}", selected.len(), if ring { "ring" } else { "list" });
        let triad = if moves_body {
            assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }), "{case}: moves the body");
            assert_eq!(bodies_of(&app, d), ["Body1"], "{case}");
            triad(&app, d)
        } else {
            assert!(moving_faces(d), "{case}: moves the face");
            assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { .. }]), "{case}");
            crate::dialogs::transform_face::triad(&app, d)
        };
        let centre = triad.expect("a gizmo").center;
        assert!((centre - Vec3::from(at)).len() < 1e-9, "{case}: the gizmo is at the clicked point, not {centre:?}");
    }
}

#[test]
fn a_right_click_on_a_face_moves_that_face_about_the_clicked_point() {
    let at = [3.0, 5.0, 20.0];
    let app = menu_move_on_face(at);
    let d = app.dialog.as_ref().unwrap();
    assert!(moving_faces(d), "Object is Faces");
    assert!(matches!(d.inputs[0].items.as_slice(), [Sel::Face { .. }]));
    let triad = crate::dialogs::transform_face::triad(&app, d).expect("a triad for the face");
    assert!((triad.center - Vec3::from(at)).len() < 1e-9, "the triad sits where the right-click was");
}

#[test]
fn a_snapped_pivot_shows_without_rounding_noise() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.menu.move_point = Some([10.000_000_000_000_002, -0.000_000_000_1, 20.000_000_000_000_004]);
    pick_face_and_open(&mut app, [3.0, 5.0, 20.0]);
    let Some(Kind::TransformFace { origin, .. }) = app.dialog.as_ref().map(|d| &d.kind) else { panic!("not Faces") };
    assert_eq!(origin, &["10 mm", "0 mm", "20 mm"]);
}

#[test]
fn a_new_face_picked_at_its_own_point_drops_the_last_faces_custom_pivot() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.menu.move_point = Some([10.0, 0.0, 20.0]);
    pick_face_and_open(&mut app, [3.0, 5.0, 20.0]);
    let Some(d) = app.dialog.as_mut() else { panic!("no dialog") };
    assert!(matches!(d.kind, Kind::TransformFace { explicit_pivot: true, .. }), "a snapped corner is a custom pivot");
    let side = Vec3::new(0.0, 7.0, 9.0);
    if let Some(input) = d.inputs.first_mut() {
        input.items = vec![Sel::Face { body: "Body1".into(), index: 0, point: side }];
    }
    set_face_pivot(d, side);
    assert!(matches!(d.kind, Kind::TransformFace { explicit_pivot: false, .. }), "the new face turns about its own picked point");
}

#[test]
fn ok_on_faces_moves_the_face() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    pick_face_and_open(&mut h.app, [3.0, 5.0, 20.0]);
    let Some(Kind::TransformFace { translate, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("not Faces") };
    translate[2] = "5 mm".into();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "OK closes the dialog: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let world = crate::open_meshing::session_world(&h.app.session);
    let top = world.body("Body1").unwrap().body.face_at_point(Vec3::new(3.0, 5.0, 25.0)).unwrap();
    assert!(top.is_some(), "the top face moved up by 5 mm");
}

/// A click on the model at `at` on `body`, as the viewport feeds it to the open dialog.
fn click_body(app: &mut SolveApp, body: &str, at: [f64; 3]) {
    let point = Vec3::from(at);
    let index = crate::open_meshing::session_world(&app.session).body(body).unwrap().body.face_at_point(point).unwrap().unwrap();
    let hit = crate::viewport::Hit::Face { body: body.to_string(), index, point };
    let before = before_model_pick(app);
    crate::viewport::dialog_pick(app, &hit, Sel::Body { name: body.to_string() });
    after_model_pick(app, Some(point), before);
}

fn two_box_move() -> SolveApp {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "corner": [100, 0, 0]})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.start("solid.move");
    app
}

fn pivot_of(app: &SolveApp) -> Option<Vec3> {
    let d = app.dialog.as_ref().unwrap();
    sel_point(app, d, items(d, 1).first())
}

#[test]
fn the_first_click_sets_the_pivot_and_later_clicks_leave_it() {
    let mut app = two_box_move();
    let (a, b) = ([3.0, 5.0, 20.0], [105.0, 5.0, 20.0]);
    click_body(&mut app, "Body1", a);
    assert!((pivot_of(&app).unwrap() - Vec3::from(a)).len() < 1e-9);
    click_body(&mut app, "Body2", b);
    assert_eq!(items(app.dialog.as_ref().unwrap(), 0).len(), 2);
    assert!((pivot_of(&app).unwrap() - Vec3::from(a)).len() < 1e-9, "the pivot stays on the first click");
    // Taking out the body that set the pivot leaves it where it is.
    click_body(&mut app, "Body1", a);
    assert_eq!(items(app.dialog.as_ref().unwrap(), 0), [Sel::Body { name: "Body2".into() }]);
    assert!((pivot_of(&app).unwrap() - Vec3::from(a)).len() < 1e-9);
    // With nothing picked the pivot goes, and the next click sets it anew.
    click_body(&mut app, "Body2", b);
    assert!(items(app.dialog.as_ref().unwrap(), 0).is_empty());
    assert!(pivot_of(&app).is_none());
    click_body(&mut app, "Body2", b);
    assert!((pivot_of(&app).unwrap() - Vec3::from(b)).len() < 1e-9);
}

#[test]
fn a_second_click_on_the_picked_face_takes_it_out() {
    let mut app = menu_move_on_face([3.0, 5.0, 20.0]);
    let face = app.dialog.as_ref().unwrap().inputs[0].items[0].clone();
    let hit = crate::viewport::Hit::Face { body: "Body1".into(), index: 0, point: Vec3::new(3.0, 5.0, 20.0) };
    let before = before_model_pick(&app);
    crate::viewport::dialog_pick(&mut app, &hit, face);
    after_model_pick(&mut app, Some(Vec3::new(3.0, 5.0, 20.0)), before);
    assert!(app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
}

/// A point near a corner, an edge's middle or the face's centre snaps to it; elsewhere it stays.
#[test]
fn the_pivot_snaps_to_corners_middles_and_the_centre() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "corner": [0, 0, 0]})).unwrap();
    let app = SolveApp::new(s, Services::default());
    let at = Vec3::new(7.0, 3.0, 20.0);
    let index = crate::open_meshing::session_world(&app.session).body("Body1").unwrap().body.face_at_point(at).unwrap().unwrap();
    let hit = crate::viewport::Hit::Face { body: "Body1".into(), index, point: at };
    let found = snap_candidates(&app, &hit);
    for (rank, p) in [(0, Vec3::new(0.0, 0.0, 20.0)), (1, Vec3::new(10.0, 0.0, 20.0)), (2, Vec3::new(10.0, 10.0, 20.0))] {
        assert!(found.iter().any(|(r, q)| *r == rank && (*q - p).len() < 1e-6), "rank {rank} at {p:?}: {found:?}");
    }
}

/// #35635: a Free Move of 45 deg about X and 45 deg about Y saves one turn whose angle is the
/// composed one in full, not rounded to four decimals, so the body turns by exactly the turns
/// entered. A whole angle that round-off leaves a hair off still saves as itself.
#[test]
fn a_turn_about_two_axes_is_saved_at_full_precision() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    h.app.run("select.set", json!({"items": [Sel::Body { name: "Body1".into() }]})).unwrap();
    h.app.start("solid.move");
    h.frames(2);
    let mut d = h.app.dialog.clone().unwrap();
    if let Kind::Move { mode, rx, ry, .. } = &mut d.kind {
        *mode = FREE;
        *rx = "45 deg".into();
        *ry = "45 deg".into();
    }
    let a = [45_f64.to_radians(), 45_f64.to_radians(), 0.0];
    let (_, want) = gizmo::axis_angle(&gizmo::turn_of(a, order(&d)));
    let p = params(&h.app, &d).unwrap();
    let saved = p["angle"].as_str().unwrap();
    assert_ne!(saved, deg(want), "the angle is not cut to four decimals");
    let got = ang(&h.app, saved).unwrap();
    assert!((got - want).abs() < 1e-12, "saved {saved}, the turns make {} deg", want.to_degrees());
    let m = transform(&h.app, &p).unwrap();
    assert_turn(&m, &gizmo::turn_of(a, order(&d)));

    // Made with a distance too, it reopens as a Free Move whose fields show the angles entered,
    // and re-saving it unchanged saves the same angle.
    if let Kind::Move { x, .. } = &mut d.kind {
        *x = "10 mm".into();
    }
    let p = params(&h.app, &d).unwrap();
    let saved = p["angle"].clone();
    let id = h.app.run("solid.move", p).unwrap()["feature"].as_u64().unwrap();
    let d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(matches!(&d.kind, Kind::Move { mode: FREE, rx, ry, rz, .. } if rx == "45 deg" && ry == "45 deg" && rz == "0 deg"), "{:?}", d.kind);
    assert_eq!(params(&h.app, &d).unwrap()["angle"], saved, "re-saved unchanged");

    assert_eq!(saved_deg(std::f64::consts::FRAC_PI_2 * (1.0 + 1e-15)), "90 deg");
    assert_eq!(saved_deg(-std::f64::consts::FRAC_PI_2), "-90 deg");
}

/// A Rotate dialog on `bodies` about `axis`, through `pivot` (picked) or `typed` (X, Y, Z), by `angle`.
fn rotate_dialog(h: &mut crate::scenario::Harness, bodies: Vec<Sel>, axis: Sel, pivot: Option<Sel>, typed: Option<[&str; 3]>, angle: &str) -> Dialog {
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(ROTATE, &h.app.session.doc);
    d.inputs = inputs(ROTATE);
    d.inputs[0].items = bodies;
    d.inputs[1].items = vec![axis];
    if let Some(input) = d.inputs.get_mut(2) {
        input.items = pivot.into_iter().collect();
    }
    for (key, v) in ["pivot_x", "pivot_y", "pivot_z"].into_iter().zip(typed.unwrap_or(["", "", ""])) {
        if !v.is_empty() {
            d.extra.insert(key.into(), json!(v));
        }
    }
    if let Kind::Move { angle: a, .. } = &mut d.kind {
        *a = angle.into();
    }
    d
}

fn apply_rotate(h: &mut crate::scenario::Harness, d: &Dialog) {
    for (command, params) in crate::dialogs::apply_commands(&h.app, d).unwrap() {
        h.app.run(&command, params).unwrap();
    }
}

fn world_bounds(h: &crate::scenario::Harness, body: &str) -> (Vec3, Vec3) {
    let b = h.app.session.world_state().unwrap().body(body).unwrap().mesh().bounds();
    (b.min, b.max)
}

fn near(a: Vec3, b: Vec3) {
    assert!((a - b).len() < 1e-5, "{a:?} != {b:?}");
}

/// Rotate about a point picked as the Pivot: the axis keeps its direction and runs through the
/// vertex, which stays where it is. A 90 degree turn about +Z of the box 0..40 by 0..30 about its
/// corner (40, 30) takes x to 40..70 and y to -10..30.
#[test]
fn rotate_about_a_picked_vertex_leaves_that_vertex_fixed() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let corner = Vec3::new(40.0, 30.0, 10.0);
    let vertex = Sel::Vertex { body: "Body1".into(), point: corner };
    let before = serde_json::to_value(&*h.app.session.doc).unwrap();
    let d =
        rotate_dialog(&mut h, vec![Sel::Body { name: "Body1".into() }], Sel::Axis { name: "Z".into(), feature: None }, Some(vertex), None, "90 deg");
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["axis"], json!([0.0, 0.0, 1.0]), "{p}");
    assert_eq!(p["origin"], json!(["40 mm", "30 mm", "10 mm"]), "{p}");
    assert!(p.get("about").is_none(), "{p}");
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(40.0, -10.0, 0.0));
    near(max, Vec3::new(70.0, 30.0, 10.0));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before, "undo restores the design");
}

/// A pivot typed as X, Y and Z (a blank one is 0) does the same as a picked one.
#[test]
fn rotate_about_a_typed_pivot() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let d = rotate_dialog(
        &mut h,
        vec![Sel::Body { name: "Body1".into() }],
        Sel::Axis { name: "Z".into(), feature: None },
        None,
        Some(["40 mm", "30 mm", ""]),
        "90 deg",
    );
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["origin"], json!(["40 mm", "30 mm", "0 mm"]), "{p}");
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(40.0, -10.0, 0.0));
    near(max, Vec3::new(70.0, 30.0, 10.0));
}

/// A circle's axis with no pivot picked still turns about the circle's centre: the body of a
/// cylinder at (100, 0) turns a box 180 degrees about it, from x 0..40, y 0..30 to
/// x 160..200, y -30..0 (axis sign does not matter at 180).
#[test]
fn rotate_the_whole_body_about_a_picked_circle() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 10, "height": 10, "base": [100, 0, 0], "operation": "new"})).unwrap();
    let Some(circle @ Sel::Edge { .. }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(110.0, 0.0, 10.0)) else { panic!("the top circle") };
    let d = rotate_dialog(&mut h, vec![Sel::Body { name: "Body1".into() }], circle, None, None, "180 deg");
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(160.0, -30.0, 0.0));
    near(max, Vec3::new(200.0, 0.0, 10.0));
}

/// The axis direction comes from a straight edge, the pivot from elsewhere: the box's vertical
/// edge at (40, 30) is Z, and through the origin a half turn takes the box to x -40..0, y -30..0.
#[test]
fn rotate_about_an_edges_direction_through_another_point() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let Some(edge @ Sel::Edge { .. }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(40.0, 30.0, 5.0)) else { panic!("the vertical edge") };
    let origin = Sel::Vertex { body: String::new(), point: Vec3::ZERO };
    let d = rotate_dialog(&mut h, vec![Sel::Body { name: "Body1".into() }], edge, Some(origin), None, "180 deg");
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(-40.0, -30.0, 0.0));
    near(max, Vec3::new(0.0, 0.0, 10.0));
}

/// A whole component turns about a typed pivot as its body does: the part placed at (50, 10, 20)
/// spans x 50..90, y 10..40; a half turn about (50, 10) takes it to x 10..50, y -20..10.
#[test]
fn rotate_a_component_about_a_pivot() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 10, 20]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let id = h.app.session.doc.occurrences[0].id;
    let before = serde_json::to_value(&*h.app.session.doc).unwrap();
    let d = rotate_dialog(
        &mut h,
        vec![Sel::Occurrence { path: vec![id] }],
        Sel::Axis { name: "Z".into(), feature: None },
        None,
        Some(["50 mm", "10 mm", ""]),
        "180 deg",
    );
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(10.0, -20.0, 20.0));
    near(max, Vec3::new(50.0, 10.0, 40.0));
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before, "undo restores the design");
}

/// With no pivot the move is what it was: the axis keeps its own origin.
#[test]
fn rotate_without_a_pivot_keeps_the_axis_origin() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let d = rotate_dialog(&mut h, vec![Sel::Body { name: "Body1".into() }], Sel::Axis { name: "Z".into(), feature: None }, None, None, "90 deg");
    let p = params(&h.app, &d).unwrap();
    assert_eq!(p["origin"], json!(["0 mm", "0 mm", "0 mm"]), "{p}");
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(-30.0, 0.0, 0.0));
    near(max, Vec3::new(0.0, 40.0, 10.0));
}

/// The Pivot is optional: after the axis is picked the Axis stays active, so the next click
/// replaces the axis and not the pivot.
#[test]
fn rotate_keeps_the_axis_active_after_it_is_picked() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let mut d = rotate_dialog(&mut h, Vec::new(), Sel::Axis { name: "Z".into(), feature: None }, None, None, "90 deg");
    d.inputs[1].items.clear();
    d.active = 0;
    d.pick(&h.app.session, Sel::Body { name: "Body1".into() });
    assert_eq!(d.active, 1);
    d.pick(&h.app.session, Sel::Axis { name: "Z".into(), feature: None });
    assert_eq!(d.active, 1);
}

/// A bare number typed for the pivot is in the design's unit: in an inch design, 2 and 1 are
/// 50.8 and 25.4 mm, and the ring and the result agree.
#[test]
fn rotate_typed_pivot_is_in_the_designs_unit() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("document.units", json!({"units": "in"})).unwrap();
    h.app.run("solid.box", json!({"length": "40 mm", "width": "30 mm", "height": "10 mm"})).unwrap();
    let z = Sel::Axis { name: "Z".into(), feature: None };
    let d = rotate_dialog(&mut h, vec![Sel::Body { name: "Body1".into() }], z, None, Some(["2", "1", ""]), "180 deg");
    let (at, _) = rotation_axis(&h.app, &d).expect("the ring");
    near(Vec3::new(at.x, at.y, 0.0), Vec3::new(50.8, 25.4, 0.0));
    apply_rotate(&mut h, &d);
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(61.6, 20.8, 0.0));
    near(max, Vec3::new(101.6, 50.8, 10.0));
}

fn pivoted_move(h: &mut crate::scenario::Harness, axis: [f64; 3], angle: &str) -> u64 {
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let p = json!({"bodies": ["Body1"], "origin": ["40 mm", "30 mm", "0 mm"], "axis": axis, "angle": angle});
    h.app.run("solid.move", p).unwrap()["feature"].as_u64().unwrap()
}

fn edited(h: &crate::scenario::Harness, d: &Dialog) -> Value {
    let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
    cmds[0].1["params"].clone()
}

/// An edited Rotate shows its saved point in Pivot X, Y and Z. Another axis picked then runs
/// where it is, as without a pivot, and the fields clear; a point typed by the user still counts.
#[test]
fn editing_a_rotate_fills_the_pivot_and_a_new_axis_drops_it() {
    let mut h = crate::scenario::Harness::new();
    let id = pivoted_move(&mut h, [0.0, 0.6, 0.8], "90 deg");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    for (key, want) in [("pivot_x", "40 mm"), ("pivot_y", "30 mm"), ("pivot_z", "0 mm")] {
        assert_eq!(d.extra.get(key), Some(&json!(want)), "{key}");
    }
    assert_eq!(edited(&h, &d)["origin"], json!(["40 mm", "30 mm", "0 mm"]));
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let p = edited(&h, &d);
    assert_eq!((&p["origin"], &p["axis"]), (&json!(["0 mm", "0 mm", "0 mm"]), &json!([0.0, 0.0, 1.0])), "{p}");
    let mut typed = d.clone();
    typed.extra.insert("pivot_x".into(), json!("10 mm"));
    assert_eq!(edited(&h, &typed)["origin"], json!(["10 mm", "30 mm", "0 mm"]));
    h.app.dialog = Some(d);
    h.settle();
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.extra.get("pivot_x"), None, "the filled-in point clears");
}

/// Clearing all three fields of an edited Free Move turn drops its pivot: it turns about the
/// body's centre.
#[test]
fn clearing_an_edited_free_move_pivot_turns_about_the_centre() {
    let mut h = crate::scenario::Harness::new();
    let id = pivoted_move(&mut h, [0.0, 0.0, 1.0], "180 deg");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    for key in ["pivot_x", "pivot_y", "pivot_z"] {
        d.extra.remove(key);
    }
    let p = edited(&h, &d);
    let origin: Vec<f64> = (0..3).map(|i| h.app.session.doc.eval(p["origin"][i].as_str().unwrap(), ValueKind::Length).unwrap()).collect();
    near(Vec3::new(origin[0], origin[1], origin[2]), Vec3::new(20.0, 15.0, 5.0));
}

/// A turn about +Z through a pivot reopens in Free Move: its Pivot X, Y and Z show the point, and
/// typing over one moves it.
#[test]
fn editing_a_free_move_turn_shows_its_pivot_and_takes_a_new_one() {
    let mut h = crate::scenario::Harness::new();
    let id = pivoted_move(&mut h, [0.0, 0.0, 1.0], "180 deg");
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }));
    assert_eq!(d.extra.get("pivot_x"), Some(&json!("40 mm")));
    assert_eq!(edited(&h, &d)["origin"], json!(["40 mm", "30 mm", "0 mm"]));
    d.extra.insert("pivot_x".into(), json!("10 mm"));
    assert_eq!(edited(&h, &d)["origin"], json!(["10 mm", "30 mm", "0 mm"]));
}

/// A pivot typed over an edited turn about a picked edge drops the edge, and the note no longer
/// says the turn follows it.
#[test]
fn a_new_pivot_on_an_edge_turn_changes_the_note() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
    let p = json!({"bodies": ["Body1"], "about": {"edge": [40, 30, 5], "body": "Body1"}, "axis": [0, 0, 1], "origin": ["40 mm", "30 mm", "0 mm"], "angle": "90 deg"});
    let id = h.app.run("solid.move", p).unwrap()["feature"].as_u64().unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert_eq!(kept_axis_message(&d.inputs, &d.extra), Some("dialog.move_kept_edge"));
    assert_eq!(d.extra.get("pivot_x"), None, "an edge turn has no point of its own");
    d.extra.insert("pivot_x".into(), json!("5 mm"));
    assert_eq!(kept_axis_message(&d.inputs, &d.extra), Some("dialog.move_kept_direction"));
    let p = edited(&h, &d);
    assert!(p.get("about").is_none(), "{p}");
}

/// The Pivot takes an edge's end and its snapped middle from a click in the view.
#[test]
fn the_rotate_pivot_takes_an_edge_end_and_middle_from_the_view() {
    for at in [Vec3::new(40.0, 0.0, 10.0), Vec3::new(20.0, 0.0, 10.0)] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.cam.distance = 150.0;
        h.settle();
        h.app.start("solid.move");
        let mut d = h.app.dialog.clone().unwrap();
        d.kind = kind(ROTATE, &h.app.session.doc);
        d.inputs = inputs(ROTATE);
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
        d.active = 2;
        h.app.dialog = Some(d);
        h.frames(2);
        h.step(&json!({"move": {"world": [at.x, at.y, at.z]}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"world": [at.x, at.y, at.z]}})).unwrap();
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        let got = sel_point(&h.app, d, d.inputs[2].items.first()).expect("a pivot");
        near(got, at);
    }
}

/// A sketch point picked on another copy of its part is a pivot, at that copy.
#[test]
fn rotate_pivot_takes_a_sketch_point_on_another_copy() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "B", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let plane = json!({"origin": [0.0, 0.0, 10.0], "x_dir": [1.0, 0.0, 0.0], "y_dir": [0.0, 1.0, 0.0]});
    h.app.run("sketch.create", json!({"plane": plane, "name": "S"})).unwrap();
    h.app.run("sketch.point", json!({"point": [5.0, 5.0], "id": "q"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let first = h.app.session.doc.occurrences[0].id;
    let copy = h.app.run("occurrence.copy", json!({"occurrence": first, "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    h.app.start("solid.move");
    let d = h.app.dialog.as_ref().unwrap();
    let got = sel_point(&h.app, d, Some(&Sel::PlacedSketchPoint { sketch, id: "q".into(), path: vec![copy] })).expect("a point");
    near(got, Vec3::new(5.0, 45.0, 10.0));
}

fn cylinder_picking_from() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.cylinder", json!({"radius": 8, "height": 40})).unwrap();
    h.app.cam.distance = 115.;
    h.settle();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(POINT_TO_POINT, &h.app.session.doc);
    d.inputs = inputs(POINT_TO_POINT);
    d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
    d.active = 1;
    h
}

/// Both points come from a circular edge. A hold reaches the far centre through the wall.
/// On the near cap, a Shift-click still toggles the body just like a visible flat face.
#[test]
fn held_rim_center_only_takes_priority_through_the_cylinder_wall() {
    for z in [0., 40.] {
        let mut h = cylinder_picking_from();
        h.app.fit_view();
        h.settle();
        h.app.dialog.as_mut().unwrap().point_pick_through = true;
        let Some(Sel::Edge { body, index, point }) = crate::dialogs::edge_sel(&h.app.session, Vec3::new(8., 0., z)) else { panic!("no rim at {z}") };
        h.app.viewport.hover = Some(crate::viewport::Hit::Edge { body, index, mid: point, point });
        crate::snap_wake::update(&mut h.app, &[], false, None);
        let centre = Vec3::new(0., 0., z);
        assert!(woken_has(&h, centre));
        h.step(&json!({"click":{"world":[0,0,z]},"shift":true})).unwrap();
        let inputs = &h.app.dialog.as_ref().unwrap().inputs;
        let from = &inputs[1].items;
        if z == 0. {
            assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(centre) < 1e-9), "{from:?}");
            assert_eq!(inputs[0].items.len(), 1);
        } else {
            assert!(from.is_empty(), "{from:?}");
            assert!(inputs[0].items.is_empty(), "Shift-click should toggle off the body on its visible cap");
        }
    }
}

/// Pressing Shift before moving onto a face must lock the markers on the very
/// first frame, even when the pointer never moves again.
#[test]
fn first_wake_with_shift_updates_the_hold_state_immediately() {
    let mut h = cylinder_picking_from();
    let [x, y] = h.at(&json!({"world":[8.,0.,20.]})).unwrap();
    assert!(h.app.viewport.woken.points.is_empty());
    let at = egui::pos2(x as f32, y as f32);
    h.frame_with_modifiers(vec![egui::Event::PointerMoved(at)], egui::Modifiers::SHIFT);
    assert!(!h.app.viewport.woken.points.is_empty());
    assert!(h.app.viewport.holding_points);
    h.frame_with_modifiers(Vec::new(), egui::Modifiers::NONE);
    assert!(!h.app.viewport.holding_points);
}

/// A construction uses end centres, a placement also offers the midpoint.
/// The face and design revision stay unchanged throughout.
#[test]
fn placement_switches_rebuild_the_same_cylinders_markers() {
    let mut h = cylinder_picking_from();
    let mut moving = h.app.dialog.take().unwrap();
    h.app.start("construct.plane.offset");
    h.app.dialog.as_mut().unwrap().active = 1;
    h.app.viewport.hover = Some(face_hit(&h, Vec3::new(8., 0., 20.)));
    for count in [2, 3, 2] {
        crate::snap_wake::update(&mut h.app, &[], false, None);
        assert_eq!(h.app.viewport.woken.points.len(), count);
        std::mem::swap(&mut moving, h.app.dialog.as_mut().unwrap());
    }
}

/// All three centreline locations can be reached from one hover, even when the
/// cylindrical wall is in front of its own axis.
#[test]
fn move_picks_a_cylinder_axis_midpoint_and_filters_visible_targets() {
    let mut h = cylinder_picking_from();
    h.app.viewport.hover = Some(face_hit(&h, Vec3::new(8., 0., 20.)));
    crate::snap_wake::update(&mut h.app, &[], false, None);
    assert_eq!(crate::snap_wake::shown(&h.app).len(), 3);
    for (choice, count) in [(1, 2), (2, 1), (3, 0), (0, 3)] {
        h.app.dialog.as_mut().unwrap().point_snap_filter = choice;
        let points = crate::snap_wake::shown(&h.app);
        assert_eq!(points.len(), count);
        assert_eq!(crate::snap_wake::holding(&h.app, true), count > 0);
        if choice == 2 {
            assert!(points[0].0.dist(Vec3::new(0., 0., 20.)) < 1e-9);
        }
    }
    h.frame_with_modifiers(Vec::new(), egui::Modifiers::SHIFT);
    assert!(h.app.viewport.holding_points);
    h.frame_with_modifiers(Vec::new(), egui::Modifiers::NONE);
    assert!(!h.app.viewport.holding_points);
    h.step(&json!({"click":{"world":[0,0,20]}})).unwrap();
    let from = &h.app.dialog.as_ref().unwrap().inputs[1].items;
    assert!(matches!(from.as_slice(), [Sel::Vertex { point, .. }] if point.dist(Vec3::new(0., 0., 20.)) < 1e-9), "{from:?}");
}

/// #14205: Shift-click picks the front body by default, even over a held marker.
/// Reaching the point behind it requires both the Move option and the hold.
#[test]
fn holding_snap_points_reaches_a_target_behind_the_front_face() {
    for (through, hold) in [(false, true), (true, false), (true, true), (false, false)] {
        let mut h = holed_plate_picking_from();
        h.app.run("solid.box", json!({"corner":[20,8,12],"length":26,"width":24,"height":2,"operation":"new_body","body_name":"Cap"})).unwrap();
        h.settle();
        assert!(!h.app.dialog.as_ref().unwrap().point_pick_through);
        if through {
            h.step(&json!({"click":{"handle":"dialog:Pick through bodies with Shift"}})).unwrap();
            assert!(h.app.dialog.as_ref().unwrap().point_pick_through);
        }
        h.app.viewport.hover = Some(face_hit(&h, Vec3::new(12., 15., 10.)));
        crate::snap_wake::update(&mut h.app, &[], false, None);
        let target = h.app.viewport.woken.points.iter().find(|p| p.kind == solidcraft_engine::snap::SnapKind::FaceCentre).unwrap().at;
        h.step(&json!({"click":{"world":[target.x,target.y,target.z]}, "shift":hold})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let from = &d.inputs[1].items;
        let took_centre = matches!(from.as_slice(), [Sel::Vertex { body, point }] if body == "Body1" && point.dist(target) < 1e-9);
        assert_eq!(took_centre, through && hold, "through = {through}, hold = {hold}, picked {from:?}");
        if hold {
            let mut bodies = vec![Sel::Body { name: "Body1".into() }];
            if !through {
                bodies.push(Sel::Body { name: "Cap".into() });
                assert_eq!(d.active, 1);
                assert!(from.is_empty());
            }
            assert_eq!(d.inputs[0].items, bodies);
        }
    }
}

/// A short sleeve and a longer dowel should line up at both their midplanes and
/// axes. Picking arbitrary spots on their walls leaves a visible radial offset.
#[test]
fn move_picks_a_cylinder_midpoint_at_each_end_of_the_move() {
    let mut h = crate::scenario::Harness::new();
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"solid.cylinder","params":{"base":[0,0,10],"axis":"X","height":38,"radius":6,"body_name":"Dowel"}}},
        {"call":"engine.execute","params":{"command":"solid.cylinder","params":{"base":[7,28,10],"axis":"X","height":24,"radius":10,"body_name":"Sleeve","operation":"new_body"}}},
        {"call":"engine.execute","params":{"command":"solid.cylinder","params":{"base":[5,28,10],"axis":"X","height":28,"radius":6.5,"operation":"cut"}}},
        {"call":"ui.view","params":{"view":"home"}},
        {"call":"engine.execute","params":{"command":"select.set","params":{"items":[{"type":"body","name":"Dowel"}]}}},
        {"start":"solid.move"},
        {"click":{"handle":"dialog:Move Type"}},
        {"click":{"handle":"dialog:Move Type:Point to Point"}},
        {"click":{"handle":"dialog:Snap points"}},
        {"click":{"handle":"dialog:Snap points:Midpoints"}},
        {"move":{"world":[8,-6,10]}},
        {"click":{"world":[19,0,10]}},
        {"move":{"world":[15,18,10]}},
        {"click":{"world":[19,28,10]}},
        {"click":{"handle":"dialog:OK"}},
        {"expect":{"dialog":null,"errors":0,"bodies":2,"bbox":{"body":"Dowel","min":[0,22,4],"max":[38,34,16]}}}
    ])).unwrap();
}

/// #36706: a turn made with no point picked is about the bodies' centre, and follows them. The
/// box at x 0..40 moved by 250 is at 250..290; turned half round its centre and moved -100, the
/// copy is at 150..190. With the box at 280..320 it is at 180..220: the turn, opened again, shows
/// the centre (280 + 40/2, 20/2, 10/2) = (300, 10, 5), and so the copy stays when confirmed.
/// An X typed as 250 fixes the turn there: 2 * 250 - [280, 320] - 100 = 80..120, and with the box
/// back at 250..290 it is 500 - [250, 290] - 100 = 110..150. A turn still following, 50 short of
/// the centre 270, would give 440 - [250, 290] - 100 = 50..90.
#[test]
fn a_turn_about_the_bodies_centre_is_saved_as_following_them() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let first = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [250, 0, 0]})).unwrap()["feature"].as_u64().unwrap();
    h.app.start("solid.move");
    {
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![Sel::Body { name: "Body1".into() }];
        d.extra.insert("copy".into(), json!(true));
        if let Kind::Move { x, rz, .. } = &mut d.kind {
            (*x, *rz) = ("-100 mm".into(), "180 deg".into());
        }
    }
    h.settle();
    let d = h.app.dialog.clone().unwrap();
    let made = commands(&h.app, &d).unwrap();
    let [(id, p)] = made.as_slice() else { panic!("one command: {made:?}") };
    assert_eq!(p["follow_bodies"], json!(true), "{p}");
    let turn = h.app.run(id, p.clone()).unwrap()["feature"].as_u64().unwrap();
    let copy_x = |h: &crate::scenario::Harness| {
        let st = crate::open_meshing::session_world(&h.app.session);
        let b = st.bodies.iter().find(|b| b.name != "Body1").expect("the copy").mesh().bounds();
        (b.min.x, b.max.x)
    };
    let close = |got: (f64, f64), min: f64, max: f64| assert!((got.0 - min).abs() < 1e-6 && (got.1 - max).abs() < 1e-6, "{got:?}");
    close(copy_x(&h), 150.0, 190.0);
    h.app.run("timeline.edit", json!({"feature": first, "set": {"translate": ["280 mm", "0 mm", "0 mm"]}})).unwrap();
    close(copy_x(&h), 180.0, 220.0);

    let d = crate::dialogs::for_feature(&h.app, turn, None).unwrap();
    for (key, want) in [("pivot_x", "300 mm"), ("pivot_y", "10 mm"), ("pivot_z", "5 mm")] {
        assert_eq!(d.extra.get(key), Some(&json!(want)), "{key}");
    }
    let again = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let [(id, redefine)] = again.as_slice() else { panic!("one command: {again:?}") };
    assert_eq!(redefine["params"]["follow_bodies"], json!(true), "{redefine}");
    h.app.run(id, redefine.clone()).unwrap();
    close(copy_x(&h), 180.0, 220.0);

    let mut d = crate::dialogs::for_feature(&h.app, turn, None).unwrap();
    d.extra.insert("pivot_x".into(), json!("250 mm"));
    let typed = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let [(id, redefine)] = typed.as_slice() else { panic!("one command: {typed:?}") };
    assert_eq!(redefine["params"].get("follow_bodies"), None, "{redefine}");
    assert_eq!(redefine["params"]["origin"], json!(["250 mm", "10 mm", "5 mm"]), "{redefine}");
    h.app.run(id, redefine.clone()).unwrap();
    close(copy_x(&h), 80.0, 120.0);
    h.app.run("timeline.edit", json!({"feature": first, "set": {"translate": ["250 mm", "0 mm", "0 mm"]}})).unwrap();
    close(copy_x(&h), 110.0, 150.0);
}

/// A following turn through (250, 0, 0), off the centre (270, 10, 5) of the box at 250..290, shows
/// that point. With all three fields cleared it turns about the centre and follows it: with the box
/// at 280..320 the copy is at 600 - [280, 320] - 100 = 180..220. With the offset kept it would turn
/// about x 280, at 140..180.
#[test]
fn clearing_a_following_turns_pivot_follows_the_centre() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
    let first = h.app.run("solid.move", json!({"bodies": ["Body1"], "translate": [250, 0, 0]})).unwrap()["feature"].as_u64().unwrap();
    let p = json!({"bodies": ["Body1"], "copy": true, "origin": ["250 mm", "0 mm", "0 mm"], "axis": [0, 0, 1], "angle": "180 deg",
        "translate": ["-100 mm", "0 mm", "0 mm"], "follow_bodies": true});
    let turn = h.app.run("solid.move", p).unwrap()["feature"].as_u64().unwrap();
    let mut d = crate::dialogs::for_feature(&h.app, turn, None).unwrap();
    for (key, want) in [("pivot_x", "250 mm"), ("pivot_y", "0 mm"), ("pivot_z", "0 mm")] {
        assert_eq!(d.extra.get(key), Some(&json!(want)), "{key}");
    }
    for key in ["pivot_x", "pivot_y", "pivot_z"] {
        d.extra.remove(key);
    }
    let cleared = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let [(id, redefine)] = cleared.as_slice() else { panic!("one command: {cleared:?}") };
    assert_eq!(redefine["params"]["follow_bodies"], json!(true), "{redefine}");
    h.app.run(id, redefine.clone()).unwrap();
    h.app.run("timeline.edit", json!({"feature": first, "set": {"translate": ["280 mm", "0 mm", "0 mm"]}})).unwrap();
    let st = crate::open_meshing::session_world(&h.app.session);
    let b = st.bodies.iter().find(|b| b.name != "Body1").expect("the copy").mesh().bounds();
    assert!((b.min.x - 180.0).abs() < 1e-6 && (b.max.x - 220.0).abs() < 1e-6, "{b:?}");
}

/// A 10 mm cube to move and a rail turned 30 degrees about Z, with Translate set to a picked
/// direction. Returns the rail's long edge, which runs along (cos 30, sin 30, 0).
fn along_a_rail() -> (crate::scenario::Harness, Sel) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Slide"})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 4, "height": 4, "corner": [100, 0, 0], "body_name": "Rail"})).unwrap();
    h.app.run("solid.move", json!({"bodies": ["Rail"], "origin": [100, 0, 0], "axis": [0, 0, 1], "angle": "30 deg"})).unwrap();
    h.settle();
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    // The bottom edge from (100, 0, 0), 40 mm long: its middle is 20 mm along it.
    let middle = Vec3::new(100.0 + 20.0 * cos, 20.0 * sin, 0.0);
    let edge = crate::dialogs::edge_sel(&h.app.session, middle).unwrap();
    assert!(matches!(&edge, Sel::Edge { body, .. } if body == "Rail"), "{edge:?}");
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![Sel::Body { name: "Slide".into() }];
    switch_direction(&h.app, &mut d, true);
    h.app.dialog = Some(d);
    (h, edge)
}

fn type_distance(d: &mut Dialog, text: &str) {
    let (label, _, value) = d.primary().unwrap();
    assert_eq!(label, "Distance");
    *value = text.into();
}

/// 20 mm along the rail is (17.320508, 10, 0) mm, one way or the other as the edge runs, and a
/// negative distance is the opposite of a positive one.
#[test]
fn translate_goes_the_typed_distance_along_a_picked_edge() {
    let mut mins = Vec::new();
    for typed in ["20 mm", "-20 mm"] {
        let (mut h, edge) = along_a_rail();
        let mut d = h.app.dialog.clone().unwrap();
        assert_eq!(d.active, 1, "the next click picks the direction");
        d.inputs[1].items = vec![edge];
        type_distance(&mut d, typed);
        apply_rotate(&mut h, &d);
        let (min, max) = world_bounds(&h, "Slide");
        near(max - min, Vec3::new(10.0, 10.0, 10.0));
        near(Vec3::new(min.x.abs(), min.y.abs(), min.z), Vec3::new(17.320508, 10.0, 0.0));
        assert!(min.x * min.y > 0.0, "along the rail, not across it: {min:?}");
        mins.push(min);
    }
    near(mins[0] + mins[1], Vec3::ZERO);
}

/// A parameter typed as the distance still drives the move after OK.
#[test]
fn a_parameter_drives_a_move_along_a_picked_edge() {
    let (mut h, edge) = along_a_rail();
    h.app.run("parameters.add", json!({"name": "travel", "expression": "20 mm"})).unwrap();
    let mut d = h.app.dialog.clone().unwrap();
    d.inputs[1].items = vec![edge];
    type_distance(&mut d, "travel");
    apply_rotate(&mut h, &d);
    assert!((world_bounds(&h, "Slide").0.len() - 20.0).abs() < 1e-5);
    h.app.run("parameters.change", json!({"name": "travel", "expression": "50 mm"})).unwrap();
    h.settle();
    let min = world_bounds(&h, "Slide").0;
    near(Vec3::new(min.x.abs(), min.y.abs(), min.z), Vec3::new(43.301270, 25.0, 0.0));
}

/// Nothing moves before a direction is picked. Then one arrow runs along it, and a drag counts
/// only what lies along it.
#[test]
fn a_picked_direction_shows_one_arrow_that_drags_the_distance() {
    let (h, edge) = along_a_rail();
    let mut d = h.app.dialog.clone().unwrap();
    type_distance(&mut d, "20 mm");
    assert!(triad(&h.app, &d).is_none());
    assert!(params(&h.app, &d).is_err(), "a distance alone has no direction");
    d.inputs[1].items = vec![edge];
    type_distance(&mut d, "0 mm");
    let t = triad(&h.app, &d).unwrap();
    assert_eq!((t.axes, t.rotate), ([true, false, false], false));
    near(t.center, Vec3::new(5.0, 5.0, 5.0));
    let along = t.frame[0];
    let grid = solidcraft_engine::view::GridDrawContext::default();
    let g = Drag { handle: gizmo::Handle::Axis(0), change: Change::Translate(along * 15.0 + t.frame[1] * 7.0), started: true, done: true };
    drag(&h.app, &mut d, g, grid);
    assert_eq!(d.primary().map(|p| p.2.clone()), Some("15 mm".into()));
    near(triad(&h.app, &d).unwrap().center, Vec3::new(5.0, 5.0, 5.0) + along * 15.0);
}

/// A change of Direction or Move Type keeps the move made so far and starts the distance over.
#[test]
fn changing_the_direction_or_type_keeps_the_move_along_a_picked_edge() {
    for free in [false, true] {
        let (mut h, edge) = along_a_rail();
        let mut d = h.app.dialog.clone().unwrap();
        d.inputs[1].items = vec![edge];
        type_distance(&mut d, "20 mm");
        let expected = picked_direction(&h.app, &d).unwrap() * 20.0;
        if free {
            switch_type(&h.app, &mut d, FREE);
        } else {
            switch_direction(&h.app, &mut d, false);
        }
        assert!(!along_picked(&d.kind, &d.inputs));
        let Kind::Move { x, .. } = &d.kind else { panic!("not a move") };
        assert_eq!(x, "0 mm");
        apply_rotate(&mut h, &d);
        near(world_bounds(&h, "Slide").0, expected);
    }
}

/// A flat face gives the direction square to it, out of its body: each side of the turned rail
/// slides the cube its own way. Rotate's Axis still takes no flat face.
#[test]
fn translate_goes_square_to_a_picked_flat_face_out_of_its_body() {
    let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
    let (long, across) = (Vec3::new(cos, sin, 0.0), Vec3::new(-sin, cos, 0.0));
    let middle = Vec3::new(100.0, 0.0, 2.0) + long * 20.0;
    for (at, out) in [(middle, across * -1.0), (middle + across * 4.0, across), (middle + across * 2.0 + Vec3::Z * 2.0, Vec3::Z)] {
        let (mut h, _) = along_a_rail();
        let face = crate::dialogs::face_sel(&h.app.session, at).unwrap();
        let Sel::Face { body, index, point } = &face else { panic!("no face at {at:?}") };
        assert_eq!(body, "Rail");
        let hit = crate::viewport::Hit::Face { body: body.clone(), index: *index, point: *point };
        let mut d = h.app.dialog.clone().unwrap();
        assert_eq!(d.candidate(&h.app.session, &hit), Some(face.clone()), "a click on the face picks it");
        let mut turn = d.clone();
        switch_type(&h.app, &mut turn, ROTATE);
        turn.active = 1;
        assert_eq!(turn.candidate(&h.app.session, &hit), None, "a flat face has no axis to turn about");
        d.inputs[1].items = vec![face];
        type_distance(&mut d, "20 mm");
        near(triad(&h.app, &d).unwrap().frame[0], out);
        apply_rotate(&mut h, &d);
        near(world_bounds(&h, "Slide").0, out * 20.0);
    }
}

/// A flat face of the moved body itself, picked after a turn, points where the turn put it.
#[test]
fn a_flat_face_of_the_turned_body_gives_its_turned_direction() {
    let (mut h, _) = along_a_rail();
    let mut d = h.app.dialog.clone().unwrap();
    switch_type(&h.app, &mut d, ROTATE);
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let Kind::Move { angle, .. } = &mut d.kind else { panic!("not a move") };
    *angle = "90 deg".into();
    switch_direction(&h.app, &mut d, true);
    // The cube's +X side: a quarter turn about Z points it along +Y.
    d.inputs[1].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(10.0, 5.0, 5.0)).unwrap()];
    type_distance(&mut d, "20 mm");
    apply_rotate(&mut h, &d);
    near(world_bounds(&h, "Slide").0, Vec3::new(-10.0, 20.0, 0.0));
}

/// A component moves along a picked direction by its placement: 12 mm along the world Y axis.
#[test]
fn a_component_moves_along_a_picked_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("component.create", json!({"name": "A", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Part"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let id = h.app.session.doc.occurrences.iter().map(|o| o.id).next().unwrap();
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![Sel::Occurrence { path: vec![id] }];
    let before = world_bounds(&h, "Part").0;
    switch_direction(&h.app, &mut d, true);
    d.inputs[1].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    type_distance(&mut d, "12 mm");
    apply_rotate(&mut h, &d);
    near(world_bounds(&h, "Part").0 - before, Vec3::new(0.0, 12.0, 0.0));
}

#[test]
fn incomplete_direction_previews_the_chain_but_cannot_apply_it() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    let check = |d: &Dialog| {
        let cmds = crate::dialogs::preview_commands(&h.app, d).unwrap();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].0, "solid.move");
        let m = transform(&h.app, &cmds[0].1).unwrap();
        near(apply_point(&m, Vec3::ZERO), Vec3::new(10.0, 0.0, 0.0));
        assert!(crate::dialogs::apply_commands(&h.app, d).is_err());
    };
    set_travel(&mut d, 1);
    check(&d); // No From.
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    check(&d); // No To.
    set_travel(&mut d, PICK_DIRECTION);
    d.inputs[3].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(25.0, 0.0, 0.0) }];
    check(&d); // Both points, but no axis.
}

#[test]
fn point_to_point_projects_a_point_but_intersects_a_face_and_holds_the_last_preview() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":30,"height":5})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[2,1,0]},"name":"Travel"})).unwrap();
    h.app.start("solid.move");
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    d.inputs[0].items = vec![body("Body1")];
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    set_travel(&mut d, PICK_DIRECTION);
    d.pick(&h.app.session, Sel::Axis { name: "Travel".into(), feature: None });
    assert_eq!(d.active, 3);
    d.inputs[3].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(20.0, 0.0, 5.0) }];
    let (target, distance) = travel_results(&h.app, &d).unwrap()[0];
    near(target, Vec3::new(16.0, 8.0, 0.0));
    assert!((distance - 17.888544).abs() < 1e-6);
    assert_shown_where_ok_puts_it(&mut h.app, &d);

    d.inputs[3].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(20.0, 3.0, 2.0)).unwrap()];
    let (target, distance) = travel_results(&h.app, &d).unwrap()[0];
    near(target, Vec3::new(20.0, 10.0, 0.0));
    assert!((distance - 22.360680).abs() < 1e-6);
    let valid = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    let count = h.app.session.doc.features.len();
    h.app.dialog = Some(d);
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:travel_result").is_some());
    let top = crate::dialogs::face_sel(&h.app.session, Vec3::new(4.0, 4.0, 5.0)).unwrap();
    h.app.dialog.as_mut().unwrap().inputs[3].items = vec![top];
    h.frames(3);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(travel_results(&h.app, d).unwrap_err(), "move.along_parallel");
    assert_eq!(crate::dialogs::preview_commands(&h.app, d).unwrap(), valid);
    assert!(crate::dialogs::apply_commands(&h.app, d).is_err());
    assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(0.0));
    crate::dialogs::confirm(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_some());
    assert_eq!(h.app.session.doc.features.len(), count);
}

#[test]
fn point_to_point_keeps_signed_travel_and_multiple_destinations() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    let at = |x, y| Sel::Vertex { body: String::new(), point: Vec3::new(x, y, 0.0) };
    d.inputs[1].items = vec![at(10.0, 0.0)];
    d.inputs[2].items = vec![at(3.0, 4.0), at(12.0, 5.0)];
    let free = commands(&h.app, &d).unwrap();
    set_travel(&mut d, 1);
    let results = travel_results(&h.app, &d).unwrap();
    assert_eq!((results[0].1, results[1].1), (-7.0, 2.0));
    let copies = commands(&h.app, &d).unwrap();
    assert_eq!(copies.len(), 2);
    for ((id, p), x) in copies.iter().zip([3.0, 12.0]) {
        assert_eq!(id, "solid.move");
        assert_eq!(p["copy"], true);
        near(apply_point(&transform(&h.app, p).unwrap(), Vec3::ZERO), Vec3::new(x, 0.0, 0.0));
    }
    set_travel(&mut d, PICK_DIRECTION);
    assert!(commands(&h.app, &d).is_err(), "no direction must not commit the earlier translation");
    d.inputs[2].items = vec![crate::dialogs::edge_sel(&h.app.session, Vec3::new(10.0, 0.0, 10.0)).unwrap()];
    assert_eq!(commands(&h.app, &d).unwrap(), copies);
    set_travel(&mut d, 0);
    assert_eq!(commands(&h.app, &d).unwrap(), free);
}

#[test]
fn directional_move_rejects_a_round_edge_and_a_curved_target() {
    let mut h = holed_plate_picking_from();
    let mut d = h.app.dialog.take().unwrap();
    set_travel(&mut d, PICK_DIRECTION);
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    d.inputs[2].items = vec![crate::dialogs::edge_sel(&h.app.session, Vec3::new(49.0, 20.0, 10.0)).unwrap()];
    d.inputs[3].items = vec![crate::dialogs::face_sel(&h.app.session, Vec3::new(49.0, 20.0, 5.0)).unwrap()];
    near(travel_point(&h.app, &d, items(&d, 2).first()).unwrap(), Vec3::new(45.0, 20.0, 10.0));
    assert_eq!(travel_results(&h.app, &d).unwrap_err(), "move.along_axis");
    assert!(commands(&h.app, &d).is_err());
    set_travel(&mut d, 2);
    assert_eq!(travel_results(&h.app, &d).unwrap_err(), "move.along_face");
    assert!(commands(&h.app, &d).is_err());
}

#[test]
fn directional_move_uses_a_straight_sketch_line_as_its_axis() {
    let h = box_and_sketch_line(None);
    let sketch = h.app.session.doc.find_feature("S").unwrap().id;
    let mut d = Dialog::for_command(&h.app, "solid.move").unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    d.inputs[0].items = vec![body("Body1")];
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    set_travel(&mut d, PICK_DIRECTION);
    let hit = crate::viewport::Hit::SketchCurve { sketch, id: "l".into(), straight: true, point: Vec3::new(65.0, 0.0, 0.0), ink_frame: None };
    let axis = d.inputs[2].accepts(&hit, None, |_, _| false).unwrap();
    d.pick(&h.app.session, axis);
    d.pick(&h.app.session, Sel::Vertex { body: String::new(), point: Vec3::new(8.0, 3.0, 5.0) });
    let (target, distance) = travel_results(&h.app, &d).unwrap()[0];
    near(target, Vec3::new(8.0, 0.0, 0.0));
    assert!((distance - 8.0).abs() < 1e-9);
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_ok());
}

#[test]
fn directional_move_accepts_an_ellipse_midpoint_but_not_its_edge_as_an_axis() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Oval"})).unwrap();
    h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":10})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Oval","distance":10,"body_name":"Post"})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let post = &state.body("Post").unwrap().body;
    let index = (0..post.edge_count()).find(|&i| post.edge_line(i).is_none() && solidcraft_engine::kernel::edge_circle(post, i).is_none()).unwrap();
    let mid = solidcraft_engine::kernel::edge_middle(post, index).unwrap().unwrap();
    let hit = crate::viewport::Hit::Edge { body: "Post".into(), index, mid, point: Vec3::ZERO };
    let mut d = Dialog::for_command(&h.app, "solid.move").unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    d.inputs[0].items = vec![body("Post")];
    let edge = d.inputs[1].accepts(&hit, None, |_, _| false).unwrap();
    d.inputs[1].items = vec![edge.clone()];
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: mid + Vec3::new(4.0, 3.0, 0.0) }];
    set_travel(&mut d, 1);
    let (target, distance) = travel_results(&h.app, &d).unwrap()[0];
    near(target, mid + Vec3::new(4.0, 0.0, 0.0));
    assert!((distance - 4.0).abs() < 1e-9);
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_ok());

    set_travel(&mut d, PICK_DIRECTION);
    d.inputs[2].items = vec![edge];
    assert_eq!(travel_results(&h.app, &d).unwrap_err(), "move.along_axis");
    assert!(commands(&h.app, &d).is_err());
    d.inputs[1].items = vec![Sel::Edge { body: "Post".into(), index: post.edge_count(), point: mid }];
    assert_eq!(travel_results(&h.app, &d).unwrap_err(), "move.along_from");
}

/// A 40 x 30 x 20 box moved 12 along Y and turned 90 degrees about Z, then moved on from its pivot,
/// which shows at (20, 27, 10). Another box starts at X=60, and the axis `Travel` runs along (2, 1, 0).
fn from_the_pivot() -> (crate::scenario::Harness, Dialog) {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":15,"height":10,"corner":[60,0,0]})).unwrap();
    h.app.run("construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[2,1,0]},"name":"Travel"})).unwrap();
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![body("Body1")];
    if let Kind::Move { y, rz, .. } = &mut d.kind {
        *y = "12 mm".into();
        *rz = "90 deg".into();
    }
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:action:move_from_pivot"}})).unwrap();
    let d = h.app.dialog.take().unwrap();
    near(sel_point(&h.app, &d, items(&d, 1).first()).unwrap(), Vec3::new(20.0, 27.0, 10.0));
    (h, d)
}

#[test]
fn a_direction_chosen_after_starting_from_the_pivot_keeps_the_move_made_so_far() {
    let (mut h, mut d) = from_the_pivot();
    let centre = Vec3::new(20.0, 15.0, 10.0);
    let lands = |h: &crate::scenario::Harness, d: &Dialog, at: Vec3| {
        let cmds = crate::dialogs::apply_commands(&h.app, d).unwrap();
        assert_eq!(cmds.len(), 1);
        let m = transform(&h.app, &cmds[0].1).unwrap();
        assert!((apply_point(&m, centre) - at).len() < 1e-6, "{:?}, expected {at:?}", apply_point(&m, centre));
        near(apply_vector(&m, Vec3::X), Vec3::Y);
    };
    let corner = || Sel::Vertex { body: "Body2".into(), point: Vec3::new(70.0, 0.0, 0.0) };
    // Along X only the corner's X counts.
    set_travel(&mut d, 1);
    d.inputs[2].items = vec![corner()];
    lands(&h, &d, Vec3::new(70.0, 27.0, 10.0));

    // A picked direction goes between From and To. Until it is there, the preview is the move so far.
    set_travel(&mut d, PICK_DIRECTION);
    assert_eq!((d.inputs.len(), d.active), (4, 2));
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    let shown = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    near(apply_point(&transform(&h.app, &shown[0].1).unwrap(), centre), Vec3::new(20.0, 27.0, 10.0));
    d.inputs[3].items.clear();
    d.pick(&h.app.session, Sel::Axis { name: "Travel".into(), feature: None });
    assert_eq!(d.active, 3);
    d.pick(&h.app.session, corner());
    // (50, -27, -10) along (2, 1, 0) is 73 / 5 of it.
    lands(&h, &d, Vec3::new(49.2, 41.6, 10.0));
    d.inputs[3].items = vec![Sel::Vertex { body: "Gone".into(), point: Vec3::ZERO }];
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    // 20 back to the plane X=0, 40 on to the face X=60, half as far along Y.
    d.inputs[3].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
    lands(&h, &d, Vec3::new(0.0, 17.0, 10.0));
    let face = crate::dialogs::face_sel(&h.app.session, Vec3::new(60.0, 7.0, 5.0)).unwrap();
    d.inputs[3].toggle(vec![face]);
    assert_eq!(items(&d, 3).len(), 1, "the pivot goes to one place");
    lands(&h, &d, Vec3::new(60.0, 47.0, 10.0));
    assert_shown_where_ok_puts_it(&mut h.app, &d);

    // Free again, it goes all the way to the point.
    let mut free = d.clone();
    set_travel(&mut free, 0);
    free.inputs[2].items = vec![corner()];
    lands(&h, &free, Vec3::new(70.0, 0.0, 0.0));
    let mut other = d.clone();
    other.inputs[0].items = vec![body("Body2")];
    assert!(crate::dialogs::apply_commands(&h.app, &other).is_err(), "the pivot was the first selection's");

    h.app.dialog = Some(d);
    press_ok(&mut h);
    let bounds = h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap();
    assert!((bounds.center() - Vec3::new(60.0, 47.0, 10.0)).len() < 1e-6);
}

#[test]
fn starting_from_the_pivot_after_a_direction_was_chosen_moves_freely() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, POINT_TO_POINT);
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    set_travel(&mut d, PICK_DIRECTION);
    d.inputs[2].items = vec![Sel::Axis { name: "Y".into(), feature: None }];
    d.inputs[3].items = vec![Sel::Vertex { body: String::new(), point: Vec3::new(3.0, 4.0, 5.0) }];
    switch_type(&h.app, &mut d, FREE);
    h.app.dialog = Some(d);
    h.settle();
    h.step(&json!({"click":{"handle":"dialog:action:move_from_pivot"}})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    assert_eq!((travel_mode(&d), d.inputs.len(), d.active), (0, 3, 2));
    // The box's centre (10, 15, 5) after 10 along X and 4 along Y.
    near(sel_point(&h.app, &d, items(&d, 1).first()).unwrap(), Vec3::new(20.0, 19.0, 5.0));
    let target = Vec3::new(1.0, 2.0, 3.0);
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: target }];
    let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    near(apply_point(&transform(&h.app, &cmds[0].1).unwrap(), Vec3::new(10.0, 15.0, 5.0)), target);
}

/// Apply leaves the window open for the next move, which starts from a picked point again and keeps
/// the direction that is shown.
#[test]
fn apply_after_starting_from_the_pivot_keeps_the_direction_for_the_next_move() {
    for mode in [1, PICK_DIRECTION] {
        let (mut h, mut d) = from_the_pivot();
        set_travel(&mut d, mode);
        let axis = Sel::Axis { name: "X".into(), feature: None };
        let to = to_index(&d);
        if mode == PICK_DIRECTION {
            d.inputs[2].items = vec![axis.clone()];
        }
        d.inputs[to].items = vec![Sel::Vertex { body: "Body2".into(), point: Vec3::new(70.0, 0.0, 0.0) }];
        h.app.dialog = Some(d);
        h.frames(2);
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.settle();
        let mut d = h.app.dialog.take().unwrap();
        assert_eq!((travel_mode(&d), d.inputs.len()), (mode, to + 1));
        assert!(d.inputs.iter().all(|input| input.items.is_empty()));
        let at = |x, y| Sel::Vertex { body: String::new(), point: Vec3::new(x, y, 0.0) };
        d.inputs[0].items = vec![body("Body2")];
        d.inputs[1].items = vec![at(60.0, 0.0)];
        if mode == PICK_DIRECTION {
            d.inputs[2].items = vec![axis];
        }
        // Several places again, a copy at each.
        d.inputs[to].toggle(vec![at(80.0, 5.0)]);
        d.inputs[to].toggle(vec![at(100.0, -5.0)]);
        let cmds = crate::dialogs::apply_commands(&h.app, &d).unwrap();
        let moved: Vec<_> = cmds.iter().map(|(_, p)| apply_point(&transform(&h.app, p).unwrap(), Vec3::ZERO)).collect();
        assert_eq!(moved.len(), 2, "direction {mode}");
        near(moved[0], Vec3::X * 20.0);
        near(moved[1], Vec3::X * 40.0);
    }
}

#[test]
fn zero_fields_keeps_the_preview_until_done_or_cancel() {
    for cancel in [false, true] {
        let mut h = translated_box();
        let mut d = h.app.dialog.take().unwrap();
        switch_type(&h.app, &mut d, FREE);
        if let Kind::Move { x, y, .. } = &mut d.kind {
            x.clear();
            *y = "12 mm".into();
        }
        let count = h.app.session.doc.features.len();
        let bottom = |h: &crate::scenario::Harness| h.app.session.world_state().unwrap().body("Body1").unwrap().body.exact_bounds().unwrap().min.y;
        let start = bottom(&h);
        let center = triad(&h.app, &d).unwrap().center;
        h.app.dialog = Some(d);
        h.settle();
        h.step(&json!({"click":{"handle":"dialog:action:zero_fields"}})).unwrap();
        h.settle();
        let mut d = h.app.dialog.take().unwrap();
        assert_eq!(h.app.session.doc.features.len(), count);
        assert_eq!(bottom(&h), start);
        assert_eq!(items(&d, 0), &[body("Body1")]);
        assert!(triad(&h.app, &d).unwrap().center.dist(center) < 1e-9);
        assert_eq!(params(&h.app, &d).unwrap()["translate"], json!(["0 mm", "12 mm", "0 mm"]));
        assert_shown_where_ok_puts_it(&mut h.app, &d);
        let Kind::Move { x, y, z, rx, ry, rz, .. } = &d.kind else { panic!() };
        assert!([x, y, z].into_iter().all(|v| len(&h.app, v).unwrap() == 0.0));
        assert!([rx, ry, rz].into_iter().all(|v| ang(&h.app, v).unwrap() == 0.0));
        if let Kind::Move { y, .. } = &mut d.kind {
            *y = "3 mm".into();
        }
        h.app.dialog = Some(d);
        if cancel {
            h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
            h.settle();
        } else {
            press_ok(&mut h);
            assert_eq!(h.app.session.doc.features.len(), count + 1);
            assert!((bottom(&h) - start - 15.0).abs() < 1e-6);
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.doc.features.len(), count);
        assert!((bottom(&h) - start).abs() < 1e-6);
    }
}

#[test]
fn zero_fields_keeps_a_picked_pivot_and_turns_in_order() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, FREE);
    let at = Vec3::new(2.0, 3.0, 4.0);
    d.inputs[1].items = vec![Sel::Vertex { body: String::new(), point: at }];
    let shown = at + Vec3::new(10.0, 0.0, 0.0);
    for first in [true, false] {
        let Kind::Move { rx, rz, .. } = &mut d.kind else { panic!() };
        let angle = if first { rz } else { rx };
        *angle = "90 deg".into();
        let total = numeric_increment(&h.app, &d).unwrap();
        keep_increment(&h.app, &mut d, total);
        assert!(triad(&h.app, &d).unwrap().center.dist(shown) < 1e-9);
        assert_shown_where_ok_puts_it(&mut h.app, &d);
    }
    // Z turns X into Y, then X turns Y into Z, both about the displayed point.
    let m = transform(&h.app, &params(&h.app, &d).unwrap()).unwrap();
    assert!(apply_point(&m, at).dist(shown) < 1e-6);
    assert!(apply_point(&m, at + Vec3::X).dist(shown + Vec3::Z) < 1e-6);
}

#[test]
fn zero_fields_keeps_the_picked_rim_on_the_moving_body() {
    let mut h = holed_plate_picking_from();
    let mut d = h.app.dialog.take().unwrap();
    switch_type(&h.app, &mut d, FREE);
    let rim = crate::dialogs::edge_sel(&h.app.session, Vec3::new(49.0, 20.0, 10.0)).unwrap();
    d.inputs[1].items = vec![rim];
    for (delta, shown_x) in [("2 mm", 47.0), ("3 mm", 50.0)] {
        let Kind::Move { x, .. } = &mut d.kind else { panic!() };
        *x = delta.into();
        let total = numeric_increment(&h.app, &d).unwrap();
        keep_increment(&h.app, &mut d, total);
        assert!(matches!(items(&d, 1), [Sel::Edge { .. }]));
        near(triad(&h.app, &d).unwrap().center, Vec3::new(shown_x, 20.0, 10.0));
    }
    let Kind::Move { rz, .. } = &mut d.kind else { panic!() };
    *rz = "90 deg".into();
    near(triad(&h.app, &d).unwrap().center, Vec3::new(50.0, 20.0, 10.0));
    apply_rotate(&mut h, &d);
    // The 60 by 40 plate turns about the translated hole centre (50, 20).
    let (min, max) = world_bounds(&h, "Body1");
    near(min, Vec3::new(30.0, -25.0, 0.0));
    near(max, Vec3::new(70.0, 35.0, 10.0));
}

fn rotate_after_zeroing(increments: &[&str]) -> (crate::scenario::Harness, Dialog) {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    h.app.run("parameters.change", json!({"name":"gap", "expression":"12 mm"})).unwrap();
    switch_type(&h.app, &mut d, FREE);
    for &delta in increments {
        let Kind::Move { x, .. } = &mut d.kind else { panic!() };
        *x = delta.into();
        let total = numeric_increment(&h.app, &d).unwrap();
        keep_increment(&h.app, &mut d, total);
    }
    switch_type(&h.app, &mut d, ROTATE);
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let Kind::Move { angle, .. } = &mut d.kind else { panic!() };
    *angle = "90 deg".into();
    (h, d)
}

#[test]
fn zero_fields_checks_only_the_effective_rotate_pivot_before_apply_or_switch() {
    let (h, mut d) = rotate_after_zeroing(&["10 mm"]);
    for (key, value) in [("pivot_x", "gap"), ("pivot_y", "gap / 2"), ("pivot_z", "new_gap = 2 mm")] {
        d.extra.insert(key.into(), json!(value));
        assert_eq!(params(&h.app, &d).unwrap_err(), solidcraft_ui_text::tr_by_id("move.zero_fields_parameter").to_string());
        assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
        switch_type(&h.app, &mut d, FREE);
        assert!(matches!(&d.kind, Kind::Move { mode: ROTATE, angle, .. } if angle == "90 deg"));
        assert_eq!(d.extra.remove(key), Some(json!(value)));
    }
    // The translated origin is on the typed axis, then turns about the picked origin instead.
    d.extra.insert("pivot_x".into(), json!("10 mm"));
    let m = transform(&h.app, &params(&h.app, &d).unwrap()).unwrap();
    near(apply_point(&m, Vec3::ZERO), Vec3::X * 10.0);
    d.extra.insert("pivot_x".into(), json!("gap"));
    d.extra.insert("pivot_y".into(), json!("new_gap = 2 mm"));
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: Vec3::ZERO }];
    switch_type(&h.app, &mut d, FREE);
    assert!(matches!(d.kind, Kind::Move { mode: FREE, .. }));
    near(apply_point(&chain(&d).unwrap(), Vec3::ZERO), Vec3::Y * 10.0);
}

#[test]
fn zero_fields_keeps_the_rotate_pivot_linked_when_increments_cancel() {
    let (h, mut d) = rotate_after_zeroing(&["10 mm", "-10 mm"]);
    assert!(chain(&d).is_none());
    d.extra.insert("pivot_x".into(), json!("gap"));
    assert_eq!(params(&h.app, &d).unwrap()["origin"][0], "gap");
    switch_type(&h.app, &mut d, FREE);
    assert!(matches!(d.kind, Kind::Move { mode: ROTATE, .. }));
    assert_eq!(params(&h.app, &d).unwrap()["origin"][0], "gap");
}

#[test]
fn zero_fields_never_bakes_a_parameter_into_the_move() {
    let mut h = translated_box();
    let mut d = h.app.dialog.take().unwrap();
    h.app.run("parameters.change", json!({"name":"gap", "expression":"12 mm"})).unwrap();
    h.app.run("parameters.change", json!({"name":"tilt", "expression":"30 deg"})).unwrap();
    assert!(numeric_increment(&h.app, &d).is_none());
    switch_type(&h.app, &mut d, FREE);
    for value in ["gap", "new_gap = 2 mm", "1 mm +"] {
        if let Kind::Move { x, .. } = &mut d.kind {
            *x = value.into();
        }
        assert!(numeric_increment(&h.app, &d).is_none(), "{value}");
    }
    if let Kind::Move { x, rx, ry, .. } = &mut d.kind {
        *x = "10 mm".into();
        *rx = "tilt".into();
        *ry = "20 deg".into();
    }
    assert!(numeric_increment(&h.app, &d).is_none());
    assert!(chain(&d).is_none());
    if let Kind::Move { rx, .. } = &mut d.kind {
        rx.clear();
    }
    let total = numeric_increment(&h.app, &d).unwrap();
    keep_increment(&h.app, &mut d, total);
    if let Kind::Move { y, .. } = &mut d.kind {
        *y = "gap / 2".into();
    }
    assert!(crate::dialogs::apply_commands(&h.app, &d).is_err());
    switch_type(&h.app, &mut d, ROTATE);
    assert!(matches!(&d.kind, Kind::Move { mode: FREE, y, .. } if y == "gap / 2"));
}

#[test]
fn zero_fields_is_absent_for_joint_drives_and_feature_edits() {
    let (mut h, _, part, _) = jointed_pair_harness("slider", [1.0, 0.0, 0.0]);
    open_on_occurrence(&mut h.app, vec![part], false);
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Move { mode: FREE, .. }));
    assert!(crate::scenario::rect_of("dialog:action:zero_fields").is_none());

    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let p = json!({"bodies":["Body1"], "translate":["1 mm", "0 mm", "0 mm"], "axis":[0, 0, 1], "angle":"30 deg"});
    let id = h.app.run("solid.move", p).unwrap()["feature"].as_u64().unwrap();
    h.app.edit_feature(id);
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::Move { mode: FREE, .. }));
    assert!(crate::scenario::rect_of("dialog:action:zero_fields").is_none());
}

/// #42112: with Add to Timeline off, a turn by a parameter is not frozen at its value: it stays pending, as an entry
/// alone can hold what it follows. The question before a save then makes that entry, or it would come back for ever.
#[test]
fn a_turn_that_follows_a_parameter_waits_for_an_entry_and_the_question_makes_it() {
    let (mut h, occurrence) = click_cube_in_move(true, false);
    h.app.run("parameters.add", json!({"name": "turn", "expression": "30 deg"})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:Add to Timeline"}})).unwrap();
    h.frames(2);
    set_angles(&mut h, ["0 deg", "0 deg", "turn"]);
    let features = h.app.session.doc.features.len();
    press_ok(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(h.app.session.pending_moves.keys().copied().collect::<Vec<_>>(), [occurrence], "it is not kept as a number");
    assert_eq!(h.app.session.doc.features.len(), features);

    h.app.start("solid.extrude");
    crate::browser::answer_capture(&mut h.app, "capture").unwrap();
    assert!(h.app.session.pending_moves.is_empty() && h.app.tree.capture_prompt.is_none(), "the question is answered");
    assert_eq!(h.app.session.doc.features.len(), features + 1, "an entry holds the turn");
    let turned = |h: &crate::scenario::Harness| {
        let placement = h.app.session.occurrence_placement(&[occurrence]).unwrap().world;
        placement[0][1].det_atan2(placement[0][0]).to_degrees().abs()
    };
    assert!((turned(&h) - 30.0).abs() < 1e-6, "{}", turned(&h));
    h.app.run("parameters.change", json!({"name": "turn", "expression": "50 deg"})).unwrap();
    assert!((turned(&h) - 50.0).abs() < 1e-6, "and it still follows: {}", turned(&h));
}

/// A component pattern's copies chosen with their seed go where the pattern takes them: a move of
/// one on its own would be refused and undo the whole OK.
#[test]
fn a_pattern_seed_and_its_copies_move_together() {
    let mut h = crate::scenario::Harness::new();
    let seed = h.app.run("component.create", json!({"name": "Pin", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": 0})).unwrap();
    h.app.run("solid.pattern.rectangular", json!({"components": ["Pin"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 30})).unwrap();
    let row: Vec<u64> = h.app.session.doc.occurrences.iter().map(|o| o.id).collect();
    assert_eq!((row.len(), row[0]), (3, seed));
    open_on_occurrences(&mut h.app, row.iter().map(|&id| vec![id]).collect(), false);
    h.settle();
    if let Kind::Move { y, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *y = "5 mm".into();
    }
    press_ok(&mut h);
    let ys: Vec<f64> = h.app.session.doc.occurrences.iter().map(|o| o.transform[3][1]).collect();
    assert_eq!(ys, [5.0, 5.0, 5.0]);
}

/// The fields of World, Parent or Reference hold where the part is: zeroed, they would put it at the
/// frame's origin. The same move typed as offsets has the button.
#[test]
fn zero_fields_is_absent_while_the_fields_hold_a_place() {
    for world in [false, true] {
        let (mut h, part) = part_harness();
        open_on_occurrence(&mut h.app, vec![part], false);
        let mut d = h.app.dialog.take().unwrap();
        if world {
            coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
        }
        *d.primary().unwrap().2 = "30 mm".into();
        let shown = made(&h.app, &d).unwrap();
        assert!((apply_point(&shown, Vec3::ZERO) - Vec3::X * 30.0).len() < 1e-8);
        h.app.dialog = Some(d);
        h.frames(3);
        assert_eq!(crate::scenario::rect_of("dialog:action:zero_fields").is_none(), world);
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(coordinates::active(d), world);
        assert!(!joints::placement_moved(&made(&h.app, d).unwrap(), &shown), "the preview stays");
    }
}

/// From Pivot with World coordinates on starts from the pivot where it is shown, and the part lands
/// with its pivot on the point picked.
#[test]
fn move_from_pivot_starts_at_the_place_world_coordinates_show() {
    let (mut h, part) = part_harness();
    open_on_occurrence(&mut h.app, vec![part], false);
    let mut d = h.app.dialog.take().unwrap();
    coordinates::set(&mut h.app, &mut d, coordinates::WORLD, coordinates::ORIGIN_PIVOT);
    *d.primary().unwrap().2 = "30 mm".into();
    let shown = triad(&h.app, &d).unwrap().center;
    assert!((shown - Vec3::X * 30.0).len() < 1e-8);
    h.app.dialog = Some(d);
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:action:move_from_pivot"}})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    assert!(!coordinates::active(&d));
    assert!((sel_point(&h.app, &d, items(&d, 1).first()).unwrap() - shown).len() < 1e-8);
    let target = Vec3::new(50.0, 5.0, 7.0);
    d.inputs[2].items = vec![Sel::Vertex { body: String::new(), point: target }];
    h.app.dialog = Some(d);
    press_ok(&mut h);
    let placed = h.app.session.occurrence_placement(&[part]).unwrap().world;
    assert!((apply_point(&placed, Vec3::ZERO) - target).len() < 1e-8);
}

/// A change of Direction starts the distances over, so as a change of Move Type it is refused
/// while a parameter is typed after Zero Fields. A plain length goes on to the picked direction.
#[test]
fn zero_fields_keeps_a_parameter_from_a_change_of_direction() {
    let (h, mut d) = rotate_after_zeroing(&["10 mm"]);
    switch_type(&h.app, &mut d, TRANSLATE);
    for (typed, changes) in [("gap", false), ("5 mm", true)] {
        let Kind::Move { x, .. } = &mut d.kind else { panic!("not a move") };
        *x = typed.into();
        switch_direction(&h.app, &mut d, true);
        assert_eq!(along_picked(&d.kind, &d.inputs), changes, "{typed}");
        let Kind::Move { x, .. } = &d.kind else { panic!("not a move") };
        assert_eq!(x == typed, !changes, "{x}");
    }
}

/// Turns the picked bodies or component a quarter turn about the world Z axis, then sets Translate
/// to a picked direction.
fn turned_then_along(h: &crate::scenario::Harness) -> Dialog {
    let mut d = h.app.dialog.clone().unwrap();
    switch_type(&h.app, &mut d, ROTATE);
    d.inputs[1].items = vec![Sel::Axis { name: "Z".into(), feature: None }];
    let Kind::Move { angle, .. } = &mut d.kind else { panic!("not a move") };
    *angle = "90 deg".into();
    switch_direction(&h.app, &mut d, true);
    d
}

/// After a turn in the same Move, a parameter typed as the distance still drives the translation,
/// also when the Direction or the Move Type changes once more. The turn stays.
#[test]
fn a_parameter_still_drives_a_picked_direction_after_a_turn_or_a_change_of_type() {
    let world_y = || Sel::Axis { name: "Y".into(), feature: None };
    for turned in [false, true] {
        for change in ["none", "world", "free"] {
            let (mut h, _) = along_a_rail();
            h.app.run("parameters.add", json!({"name": "travel", "expression": "20 mm"})).unwrap();
            let mut d = if turned { turned_then_along(&h) } else { h.app.dialog.clone().unwrap() };
            d.inputs[1].items = vec![world_y()];
            type_distance(&mut d, "travel");
            match change {
                "world" => switch_direction(&h.app, &mut d, false),
                "free" => switch_type(&h.app, &mut d, FREE),
                _ => {}
            }
            apply_rotate(&mut h, &d);
            let x = if turned { -10.0 } else { 0.0 };
            near(world_bounds(&h, "Slide").0, Vec3::new(x, 20.0, 0.0));
            h.app.run("parameters.change", json!({"name": "travel", "expression": "50 mm"})).unwrap();
            h.settle();
            let (min, max) = world_bounds(&h, "Slide");
            near(min, Vec3::new(x, 50.0, 0.0));
            near(max - min, Vec3::new(10.0, 10.0, 10.0));
        }
    }
}

/// A distance with no direction picked is refused by OK, also after an earlier turn, which OK would
/// otherwise make alone. The preview keeps showing the turn. With no distance, OK makes the turn.
#[test]
fn a_distance_without_a_direction_is_refused_after_an_earlier_turn() {
    let (mut h, _) = along_a_rail();
    let mut d = turned_then_along(&h);
    type_distance(&mut d, "20 mm");
    let refused = crate::dialogs::apply_commands(&h.app, &d).unwrap_err();
    assert_eq!(refused, solidcraft_ui_text::tr_by_id("move.translate_direction_needed"));
    let preview = crate::dialogs::preview_commands(&h.app, &d).unwrap();
    let [(id, params)] = preview.as_slice() else { panic!("expected one move: {preview:?}") };
    assert_eq!(id, "solid.move");
    let turn = transform(&h.app, params).unwrap();
    near(apply_point(&turn, Vec3::ZERO), Vec3::ZERO);
    near(apply_point(&turn, Vec3::X), Vec3::Y);
    type_distance(&mut d, "0 mm");
    apply_rotate(&mut h, &d);
    near(world_bounds(&h, "Slide").0, Vec3::new(-10.0, 0.0, 0.0));
}

/// A component's own origin axis turns with the component: after a quarter turn about Z its X axis
/// points along the world's Y. A parameter as the distance drives the component too.
#[test]
fn a_moved_components_origin_axis_points_where_the_turn_put_it() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.add", json!({"name": "travel", "expression": "12 mm"})).unwrap();
    h.app.run("component.create", json!({"name": "A", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "body_name": "Part"})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    let id = h.app.session.doc.occurrences.iter().map(|o| o.id).next().unwrap();
    h.app.start("solid.move");
    let mut d = h.app.dialog.clone().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![Sel::Occurrence { path: vec![id] }];
    h.app.dialog = Some(d);
    let mut d = turned_then_along(&h);
    d.inputs[1].items = vec![Sel::Axis { name: solidcraft_engine::origins::key(&[id], "X"), feature: None }];
    type_distance(&mut d, "travel");
    near(triad(&h.app, &d).unwrap().frame[0], Vec3::Y);
    apply_rotate(&mut h, &d);
    near(world_bounds(&h, "Part").0, Vec3::new(-5.0, 12.0, 0.0));
    h.app.run("parameters.change", json!({"name": "travel", "expression": "30 mm"})).unwrap();
    h.settle();
    near(world_bounds(&h, "Part").0, Vec3::new(-5.0, 30.0, 0.0));
}

/// An arrow drag adds its steps to a typed distance and keeps the digits of that distance, though
/// Length decimals shows fewer (#44496).
#[test]
fn an_arrow_drag_keeps_the_digits_of_a_typed_distance() {
    let mut s = solidcraft_engine_app::session();
    s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20})).unwrap();
    let mut app = SolveApp::new(s, Services::default());
    app.cam.distance = 200.0;
    app.preferences.length_decimals = 0;
    crate::tool_modifiers::set_manipulator_free(false);
    let mut d = move_dialog(FREE);
    let Kind::Move { x, .. } = &mut d.kind else { panic!("not a move") };
    *x = "1.2345 mm".into();
    let arrow =
        crate::gizmo::Drag { handle: crate::gizmo::Handle::Axis(0), change: Change::Translate(Vec3::new(4.0, 0.0, 0.0)), started: true, done: true };
    drag(&app, &mut d, arrow, solidcraft_engine::view::GridDrawContext::default());
    let Kind::Move { x, .. } = &d.kind else { panic!("not a move") };
    assert_eq!(x, "5.2345 mm");
}

/// The issue's bodies: a 10 x 4 x 2 mm Slider at the origin and a 10 x 8 x 4 mm Stop with its
/// corner at (40, 0, 0), each in a component of that name. Move/Copy is open on Translate with
/// the slider picked. The gap along +X is 40 - 10 = 30 mm.
fn slider_and_stop() -> (crate::scenario::Harness, u64, u64) {
    let mut h = crate::scenario::Harness::new();
    let mut made = Vec::new();
    for (name, size, x) in [("Slider", [10, 4, 2], 0), ("Stop", [10, 8, 4], 40)] {
        made.push(h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap()["occurrence"].as_u64().unwrap());
        let block = json!({"length": size[0], "width": size[1], "height": size[2], "corner": [x, 0, 0], "body_name": format!("{name} body")});
        h.app.run("solid.box", block).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
    }
    h.app.start("solid.move");
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    d.inputs = inputs(TRANSLATE);
    d.inputs[0].items = vec![occurrence(&[made[0]])];
    h.frames(2);
    (h, made[0], made[1])
}

fn stop_at_contact(h: &mut crate::scenario::Harness, clearance: &str) {
    let d = h.app.dialog.as_mut().unwrap();
    d.extra.insert("stop_at_contact".into(), json!(true));
    d.extra.insert("stop_clearance".into(), json!(clearance));
}

/// Issue 37737: 100 mm along +X ends at the 30 mm gap, at 30 - 2 = 28 mm with 2 mm clearance, and
/// a longest travel of 20 mm is free. The search ends at most its 0.001 mm tolerance short.
#[test]
fn translate_stops_a_component_at_first_contact_or_at_the_clearance() {
    let text = |id: &str, travel: &str| {
        let args = [
            ("travel", travel),
            ("requested", if id == "move.stop_free" { travel } else { "100.00 mm" }),
            ("clearance", "2.00 mm"),
            ("part", "Stop:1"),
        ];
        solidcraft_ui_text::format(id, &args)
    };
    for (x, clearance, far, id, travel) in [
        ("100 mm", "0 mm", 30.0, "move.stop_touches", "30.00 mm"),
        ("100 mm", "2 mm", 28.0, "move.stop_clear_of", "28.00 mm"),
        ("20 mm", "0 mm", 20.0, "move.stop_free", "20.00 mm"),
    ] {
        let stopped = x == "100 mm";
        let (mut h, slider, _) = slider_and_stop();
        // Only once the app is made is there a language to look the text up in.
        let says = text(id, travel);
        type_x(&mut h, x);
        stop_at_contact(&mut h, clearance);
        h.frames_after_preview(3);
        assert_eq!(command_ids(&h), ["occurrence.move"], "the command captures it");
        let reached = |mm: f64| mm <= far + 1e-9 && mm >= far - 0.001 - 1e-9;

        let shown = made(&h.app, h.app.dialog.as_ref().unwrap()).expect("a previewed stop");
        assert!(reached(shown[3][0]), "{x}, {clearance}: previewed at {}", shown[3][0]);
        // Both bodies that limit the move are lit: the stop by the view, the slider, a box of 12
        // triangles, by the preview that draws it where it ends.
        let lit: Vec<Sel> = if stopped { vec![body("Stop body")] } else { Vec::new() };
        assert_eq!(contact::highlighted(&h.app), lit, "{x}, {clearance}");
        let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let colors = crate::preview::colors(&h.app);
        let scene = crate::preview::compute(&h.app.session, &cmds, colors).unwrap().scene;
        let selected = scene.tris.chunks(crate::gpu::TRI_SIZE).filter(|vertex| {
            let colour = u32::from_le_bytes(vertex[24..28].try_into().unwrap());
            scene.palette.get(crate::gpu::PaletteIndex(colour)) == Some(colors.selected)
        });
        assert_eq!(selected.count(), if stopped { 3 * 12 } else { 0 }, "{x}, {clearance}");
        assert!(h.widget(&says).is_some(), "the form says: {says}");
        assert!(placement_x(&h, slider).abs() < 1e-9, "nothing moves until OK");

        press_ok(&mut h);
        assert!(h.app.dialog.is_none());
        assert!(reached(placement_x(&h, slider)), "{x}, {clearance}: moved to {}", placement_x(&h, slider));
        assert!(h.app.session.pending_moves.is_empty(), "captured");
        assert_eq!(h.app.status.clone().map(|s| s.0), Some(says), "the status line says it too");

        h.app.run("edit.undo", json!({})).unwrap();
        assert!(placement_x(&h, slider).abs() < 1e-9, "one Undo takes it back");
        assert!(h.app.session.pending_moves.is_empty());
    }
}

/// Off when Move/Copy opens, also after a move that stopped at contact: the whole distance is
/// moved. Cancel leaves the component where it stood.
#[test]
fn stop_at_contact_is_off_on_opening_and_cancel_moves_nothing() {
    let (mut h, slider, _) = slider_and_stop();
    assert!(!contact::active(&h.app, h.app.dialog.as_ref().unwrap()));
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    h.settle();
    crate::dialogs::cancel(&mut h.app);
    h.settle();
    assert!(h.app.dialog.is_none() && h.app.session.pending_moves.is_empty());
    assert!(placement_x(&h, slider).abs() < 1e-9);

    h.app.start("solid.move");
    pick(&mut h, occurrence(&[slider]));
    let d = h.app.dialog.as_mut().unwrap();
    d.kind = kind(TRANSLATE, &h.app.session.doc);
    type_x(&mut h, "100 mm");
    assert!(!contact::active(&h.app, h.app.dialog.as_ref().unwrap()));
    press_ok(&mut h);
    assert!((placement_x(&h, slider) - 100.0).abs() < 1e-9, "{}", placement_x(&h, slider));
}

/// Bodies, several components and joined components can't stop at contact, and the form says why.
/// Ticked for one component before, the option then does nothing.
#[test]
fn stop_at_contact_needs_one_free_component() {
    let (mut h, slider, stop) = slider_and_stop();
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    let why = |h: &crate::scenario::Harness| contact::unavailable(&h.app, h.app.dialog.as_ref().unwrap());
    assert_eq!(why(&h), None);
    for (items, want) in
        [(vec![body("Slider body")], "move.stop_needs_component"), (vec![occurrence(&[slider]), occurrence(&[stop])], "move.stop_one_component")]
    {
        h.app.dialog.as_mut().unwrap().inputs[0].items = items;
        h.frames(2);
        assert_eq!(why(&h), Some(want));
        assert!(!contact::active(&h.app, h.app.dialog.as_ref().unwrap()));
        let cmds = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(cmds.iter().all(|(_, p)| p.get("until_contact").is_none()), "{cmds:?}");
        assert!(h.widget(solidcraft_ui_text::tr_by_id(want)).is_some(), "the form says {want}");
    }
    let dialog = h.app.dialog.take();
    h.app.run("joint.rigid_group", json!({"occurrences": [slider, stop]})).unwrap();
    h.app.dialog = dialog;
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![occurrence(&[slider])];
    h.frames(2);
    assert_eq!(why(&h), Some("move.stop_joined"));
    assert!(!contact::active(&h.app, h.app.dialog.as_ref().unwrap()));
}

/// A Move Type chosen while the stop is still looked for waits for it, and the switch then keeps
/// how far the slider goes: the 30 mm gap along +X, and all 100 mm along -X, where nothing is.
/// The stop found for +100 mm is never kept for the -100 mm typed after it.
#[test]
fn changing_the_move_type_waits_for_the_stop_at_contact() {
    let choose = |h: &mut crate::scenario::Harness| {
        let mut d = h.app.dialog.take().unwrap();
        assert!(contact::type_after(&h.app, &mut d, ROTATE), "the stop is not known yet");
        assert_eq!(contact::reached(&h.app, &d), None);
        h.app.dialog = Some(d);
        h.frames_after_preview(5);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(matches!(d.kind, Kind::Move { mode: ROTATE, .. }), "switched once the stop is found");
        assert_eq!(contact::type_chosen(d), None);
        chain(d).expect("the move made so far")[3][0]
    };
    let reached = |x: f64| (30.0 - 0.001 - 1e-9..=30.0 + 1e-9).contains(&x);

    // Before any stop is found.
    let (mut h, ..) = slider_and_stop();
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    let kept = choose(&mut h);
    assert!(reached(kept), "{kept}");

    // After the distance changed, with the stop found for the last one still shown.
    let (mut h, ..) = slider_and_stop();
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    h.frames_after_preview(3);
    let shown = |h: &crate::scenario::Harness| contact::drawn(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[3][0];
    assert!(reached(shown(&h)), "{}", shown(&h));
    type_x(&mut h, "-100 mm");
    assert!(reached(shown(&h)), "drawn there until the next stop is found: {}", shown(&h));
    let kept = choose(&mut h);
    assert!((kept + 100.0).abs() < 1e-9, "{kept}");
}

/// A Direction chosen while the stop is still looked for waits for it as a Move Type does: the
/// 30 mm gap along +X is kept, not dropped and not the 100 mm typed.
#[test]
fn changing_the_direction_waits_for_the_stop_at_contact() {
    let (mut h, ..) = slider_and_stop();
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    let mut d = h.app.dialog.take().unwrap();
    assert!(contact::direction_after(&h.app, &mut d, 1, 0), "the stop is not known yet");
    h.app.dialog = Some(d);
    h.frames_after_preview(5);
    let d = h.app.dialog.as_ref().unwrap();
    assert!(along_picked(&d.kind, &d.inputs), "switched once the stop is found");
    assert_eq!(contact::direction_chosen(d), None);
    let kept = chain(d).expect("the move made so far")[3][0];
    assert!((30.0 - 0.001 - 1e-9..=30.0 + 1e-9).contains(&kept), "{kept}");
}

/// Along a picked direction the slider stops too: 100 mm along the X axis ends at the 30 mm gap.
#[test]
fn a_move_along_a_picked_direction_stops_at_contact() {
    let (mut h, ..) = slider_and_stop();
    let mut d = h.app.dialog.take().unwrap();
    switch_direction(&h.app, &mut d, true);
    d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
    h.app.dialog = Some(d);
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    h.frames_after_preview(3);
    let shown = contact::drawn(&h.app, h.app.dialog.as_ref().unwrap()).expect("the stop")[3];
    assert!((30.0 - 0.001 - 1e-9..=30.0 + 1e-9).contains(&shown[0]), "{shown:?}");
    assert!(shown[1].abs() < 1e-9 && shown[2].abs() < 1e-9, "{shown:?}");
}

/// The command keeps no expression for the clearance, so `gap = 2 mm` is refused there as in the
/// distances beside it, rather than making no parameter without a word. A type is then changed at
/// once: there is no stop to wait for.
#[test]
fn stop_at_contact_refuses_a_definition_in_the_clearance() {
    let (mut h, ..) = slider_and_stop();
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "gap = 2 mm");
    let refusal = commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(refusal.contains("cannot define `gap`"), "{refusal}");
    let mut d = h.app.dialog.take().unwrap();
    assert!(!contact::type_after(&h.app, &mut d, ROTATE));
}

/// An earlier move of the slider left pending, 5 mm by the parameter `dx`, is captured before the
/// slider goes on to the stop at 30 mm, so it still follows `dx`: at 8 mm the slider is
/// 8 - 5 = 3 mm further on. One Undo of the move leaves the earlier one pending again.
#[test]
fn stop_at_contact_keeps_the_expression_of_a_move_left_pending() {
    let (mut h, slider, _) = slider_and_stop();
    let dialog = h.app.dialog.take();
    h.app.run("parameters.add", json!({"name": "dx", "expression": "5 mm"})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence": slider, "translate": ["dx", 0, 0], "capture": false})).unwrap();
    h.app.dialog = dialog;
    type_x(&mut h, "100 mm");
    stop_at_contact(&mut h, "0 mm");
    assert_eq!(command_ids(&h), ["component.capture_position", "occurrence.move"]);
    h.frames_after_preview(3);
    press_ok(&mut h);
    let stands_at = |h: &crate::scenario::Harness, want: f64| {
        let x = placement_x(h, slider);
        assert!(x <= want + 1e-9 && x >= want - 0.001 - 1e-9, "at {x}, not {want}");
    };
    stands_at(&h, 30.0);
    assert!(h.app.session.pending_moves.is_empty(), "both are captured");
    h.app.run("parameters.change", json!({"name": "dx", "expression": "8 mm"})).unwrap();
    stands_at(&h, 33.0);
    h.app.run("edit.undo", json!({})).unwrap();
    stands_at(&h, 30.0);
    h.app.run("edit.undo", json!({})).unwrap();
    stands_at(&h, 5.0);
    assert!(h.app.session.pending_moves.contains_key(&slider));
}
