#![allow(clippy::unwrap_used)]
use crate::scenario::Harness;
use crate::sketch_modify_ui::{Mod, candidate};
use crate::viewport::Hit;
use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;

fn step(h: &mut Harness, value: Value) {
    h.step(&value).unwrap();
}
fn fixture() -> Harness {
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    h.app.preferences.sketch_mirror_auto_line = false; // Exercise manual reference picking.
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.line", json!({"points":[[-30,10],[-15,10]]})),
        ("sketch.line", json!({"points":[[-15,10],[-15,25]]})),
        ("sketch.line", json!({"points":[[0,-10],[0,40]],"construction":true})),
    ] {
        step(&mut h, json!({"call":"engine.execute","params":{"command":command,"params":params}}));
    }
    step(&mut h, json!({"call":"ui.view","params":{"view":"top"}}));
    h
}
fn pick(h: &mut Harness, xy: [f64; 2], ctrl: bool) {
    step(h, json!({"click":{"sketch":xy},"ctrl":ctrl}));
}
fn preview(h: &mut Harness, curves: usize) {
    step(h, json!({"until":{"count":{"name":"sketch_preview_curves","value":curves}}}));
}

#[test]
fn sketch_dialog_mirror_toggles_clears_references_previews_and_cancels() {
    let mut h = fixture();
    // Keep the source curves and reference left of the floating editor.
    step(&mut h, json!({"call":"ui.camera","params":{"target":[-15,0,0],"distance":150}}));
    let original = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let revision = h.app.session.revision;
    step(&mut h, json!({"start":"sketch.mirror"}));
    assert!(h.app.tool.is_none());
    pick(&mut h, [-22.5, 10.0], false);
    pick(&mut h, [-15.0, 17.5], false);
    pick(&mut h, [-22.5, 10.0], true);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1);
    pick(&mut h, [-22.5, 10.0], true);
    step(&mut h, json!({"call":"ui.dialogInput","params":{"index":1}}));
    pick(&mut h, [0.0, 20.0], false);
    preview(&mut h, 2);
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.revision, revision);
    step(&mut h, json!({"click":{"handle":"dialog:clear:Mirror line"}}));
    assert!(h.app.dialog.as_ref().unwrap().inputs[1].items.is_empty());
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
    pick(&mut h, [0.0, 20.0], false);
    preview(&mut h, 2);
    step(&mut h, json!({"key":"Escape"}));
    h.frames(3);
    assert!(h.app.dialog.is_none());
    assert!(!h.app.preview.active);
    assert_eq!(h.app.session.doc.to_json(), original);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn sketch_dialog_patterns_update_counts_and_place_an_unsnapped_centre() {
    let mut h = fixture();
    // Keep the picked geometry clear of the two-column rectangular-pattern form.
    step(&mut h, json!({"call":"ui.camera","params":{"target":[-25,0,0],"distance":180}}));
    step(&mut h, json!({"start":"sketch.pattern.rectangular"}));
    pick(&mut h, [-22.5, 10.0], false);
    if let crate::dialogs::Kind::SketchModify(Mod::PatternRect { count, count2, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        *count = "4".into();
        *count2 = "2".into();
    }
    h.frames(3);
    preview(&mut h, 7);
    step(&mut h, json!({"click":{"handle":"dialog:OK"}}));
    assert_eq!(h.app.session.world_state().unwrap().sketch(1).unwrap().sketch.curves.len(), 10);
    step(&mut h, json!({"start":"sketch.pattern.circular"}));
    pick(&mut h, [-22.5, 10.0], false);
    step(&mut h, json!({"call":"ui.dialogInput","params":{"index":1}}));
    pick(&mut h, [-40.0, -20.0], false);
    if let crate::dialogs::Kind::SketchModify(Mod::PatternCirc { count, angle, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        *count = "4".into();
        *angle = "180 deg".into();
    }
    h.frames(3);
    preview(&mut h, 3);
    step(&mut h, json!({"click":{"handle":"dialog:OK"}}));
    assert_eq!(h.app.session.world_state().unwrap().sketch(1).unwrap().sketch.curves.len(), 13);
}

#[test]
fn sketch_dialog_offset_precise_distance_flip_and_editable_dimension() {
    let mut h = fixture();
    // The floating browser shifts the dialog over the source curve at the default camera.
    step(&mut h, json!({"call":"ui.camera","params":{"target":[-40,0,0],"distance":150}}));
    step(&mut h, json!({"start":"sketch.offset"}));
    pick(&mut h, [-22.5, 10.0], false);
    if let crate::dialogs::Kind::SketchModify(Mod::Offset { distance, flip, chain, .. }) = &mut h.app.dialog.as_mut().unwrap().kind {
        *distance = "2 mm".into();
        *flip = true;
        *chain = false;
    }
    h.frames(3);
    preview(&mut h, 1);
    step(&mut h, json!({"click":{"handle":"dialog:OK"}}));
    let param = h.app.session.doc.params.iter().find(|p| p.name.starts_with('d')).unwrap().name.clone();
    step(&mut h, json!({"call":"engine.execute","params":{"command":"parameters.change","params":{"name":param,"expression":"3 mm"}}}));
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(1).unwrap().sketch;
    assert_eq!(sk.offsets[0].distance, -3.0);
    assert!(sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::OffsetDistance { .. })));
}

#[test]
fn sketch_dialog_mirror_refuses_external_and_curved_references() {
    let mut h = fixture();
    h.app.start("sketch.mirror");
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 1;
    assert!(
        candidate(d, &h.app.session, &Hit::SketchCurve { sketch: 2, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None }).is_none()
    );
    assert!(
        candidate(d, &h.app.session, &Hit::SketchCurve { sketch: 1, id: "c1".into(), straight: false, point: Vec3::ZERO, ink_frame: None }).is_none()
    );
}

#[test]
fn sketch_dialog_box_selection_adds_replaces_and_preserves_reference() {
    let mut h = fixture();
    // Keep the selection boxes left of the floating editor and Sketch Options.
    step(&mut h, json!({"call":"ui.camera","params":{"target":[-15,0,0],"distance":150}}));
    step(&mut h, json!({"call":"engine.execute","params":{"command":"sketch.line","params":{"points":[[-50,-20],[-40,-20]]}}}));
    step(&mut h, json!({"start":"sketch.mirror"}));
    step(&mut h, json!({"call":"ui.dialogInput","params":{"index":1}}));
    pick(&mut h, [0.0, 20.0], false);
    step(&mut h, json!({"call":"ui.dialogInput","params":{"index":0}}));
    step(&mut h, json!({"drag":[{"sketch":[-32,8]},{"sketch":[-13,27]}]}));
    let sources = |h: &Harness| {
        h.app.dialog.as_ref().unwrap().inputs[0]
            .items
            .iter()
            .filter_map(|s| if let Sel::SketchCurve { id, .. } = s { Some(id.clone()) } else { None })
            .collect::<Vec<_>>()
    };
    assert_eq!(sources(&h), vec!["l1", "l2"]);
    step(&mut h, json!({"drag":[{"sketch":[-52,-22]},{"sketch":[-38,-18]}],"shift":true}));
    assert_eq!(sources(&h), vec!["l1", "l2", "l4"]);
    step(&mut h, json!({"drag":[{"sketch":[-32,8]},{"sketch":[-13,12]}]}));
    assert_eq!(sources(&h), vec!["l1"]);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[1].items, vec![Sel::SketchCurve { id: "l3".into(), sketch: None }]);
    step(&mut h, json!({"key":"Escape"}));
    step(&mut h, json!({"start":"sketch.offset"}));
    step(&mut h, json!({"drag":[{"sketch":[-32,8]},{"sketch":[-13,27]}]}));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2, "Offset accepts curves, not their endpoints or dimensions");
}

#[test]
fn sketch_modify_inputs_refuse_other_sketches_without_changing_hole_points() {
    let mut h = fixture();
    for command in ["sketch.mirror", "sketch.pattern.rectangular", "sketch.pattern.circular", "sketch.offset", "sketch.move", "sketch.scale"] {
        h.app.start(command);
        let d = h.app.dialog.as_ref().unwrap();
        assert!(
            candidate(d, &h.app.session, &Hit::SketchCurve { sketch: 2, id: "l1".into(), straight: true, point: Vec3::ZERO, ink_frame: None })
                .is_none()
        );
        assert!(candidate(d, &h.app.session, &Hit::SketchPoint { sketch: 2, id: "p1".into(), at: cad_values::Vec2::ZERO }).is_none());
        if command != "sketch.offset" {
            assert!(d.inputs[0].accept & crate::selection::SKETCH_POINTS != 0);
            assert_eq!(d.inputs[0].accept & crate::selection::POINTS, 0);
        }
    }
    let input = crate::selection::SelInput::new("Hole points", crate::selection::POINTS, true);
    assert_eq!(
        input.accepts(&Hit::SketchPoint { sketch: 2, id: "p1".into(), at: cad_values::Vec2::ZERO }, None, |_, _| false),
        Some(Sel::SketchPoint { id: "2:p1".into() })
    );
    h.app.start("sketch.pattern.circular");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }];
    d.inputs[1].items = vec![Sel::SketchPoint { id: "2:p1".into() }];
    assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
}

#[test]
fn sketch_modify_dialogs_ignore_preselected_and_boxed_curves_from_other_sketches() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    let first_sketch = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();

    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    assert_ne!(h.app.session.active_sketch, Some(first_sketch));

    let foreign = vec![
        Sel::ExternalSketchCurve { sketch: first_sketch, id: "l2".into() },
        Sel::ExternalSketchCurve { sketch: first_sketch, id: "l4".into() },
        Sel::SketchCurve { id: "l1".into(), sketch: Some(first_sketch) },
        Sel::Profile { sketch: first_sketch, index: 0 },
    ];
    for command in ["sketch.offset", "sketch.mirror", "sketch.move", "sketch.scale", "sketch.pattern.rectangular", "sketch.pattern.circular"] {
        h.app.session.selection = foreign.clone();
        h.app.start(command);
        let d = h.app.dialog.as_mut().unwrap();
        assert!(d.inputs[0].items.is_empty(), "{command} must not preselect curves or profiles from another sketch");
        d.take_box(&h.app.session, foreign.clone(), false);
        assert!(d.inputs[0].items.is_empty(), "{command} must ignore foreign curves from box selection");
        d.pick(&h.app.session, Sel::SketchCurve { id: "l2".into(), sketch: Some(first_sketch) });
        assert!(d.inputs[0].items.is_empty(), "{command} must ignore direct picks from another sketch");
    }

    // Even if a foreign curve ends up in an Offset input directly, apply_commands refuses it
    // cleanly rather than forwarding foreign ids to `sketch.offset`.
    h.app.start("sketch.offset");
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::SketchCurve { id: "l2".into(), sketch: Some(first_sketch) }];
    let err = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(err.contains("sketch being edited"), "{err}");
}

#[test]
fn sketch_preselected_points_toggle_once_and_empty_shift_box_keeps_reference() {
    let mut h = fixture();
    let state = h.app.session.world_state().unwrap();
    let point = state.sketch(1).unwrap().sketch.points[1].id.clone();
    h.app.session.selection = vec![Sel::SketchPoint { id: point.clone() }];
    h.app.start("sketch.mirror");
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.inputs[0].items, vec![Sel::SketchPoint { id: point.clone() }]);
    d.active = 0;
    let selected = candidate(d, &h.app.session, &Hit::SketchPoint { sketch: 1, id: point, at: cad_values::Vec2::ZERO }).unwrap();
    d.pick(&h.app.session, selected);
    assert!(d.inputs[0].items.is_empty(), "clicking a preselection removes it instead of duplicating it");
    d.active = 1;
    let reference = Sel::SketchCurve { id: "l3".into(), sketch: None };
    d.pick(&h.app.session, reference.clone());
    d.take_box(&h.app.session, Vec::new(), true);
    assert_eq!(d.inputs[1].items, vec![reference]);
    d.take_box(&h.app.session, vec![Sel::SketchCurve { id: "l1".into(), sketch: None }, Sel::SketchCurve { id: "l2".into(), sketch: None }], true);
    assert_eq!(d.inputs[1].items, vec![Sel::SketchCurve { id: "l1".into(), sketch: None }], "a box replaces a single reference with one item");
}

#[test]
fn sketch_modify_previews_use_the_active_occurrences_world_placement() {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    let sid = h.app.session.active_sketch.unwrap();
    h.app.run("sketch.line", json!({"points":[[-30,0],[-20,0]]})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0,-10],[0,10]],"construction":true})).unwrap();
    h.app
        .run("occurrence.move", json!({"occurrence":part["occurrence"],"translate":[100,30,20],"axis":[0,0,1],"angle":"35 deg","capture":false}))
        .unwrap();
    let original = h.app.session.doc.to_json();
    let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
    for (command, params) in [
        ("sketch.mirror", json!({"entities":["l1"],"line":"l2"})),
        ("sketch.pattern.rectangular", json!({"entities":["l1"],"count":3,"spacing":10})),
        ("sketch.pattern.circular", json!({"entities":["l1"],"center":[0,0],"count":4})),
        ("sketch.offset", json!({"curves":["l1"],"distance":2,"chain":false})),
    ] {
        let built = crate::preview::compute(&h.app.session, &[(command.into(), params.clone())], colors).unwrap();
        let mut scratch = h.app.session.scratch();
        scratch.execute(command, &params).unwrap();
        let state = scratch.world_state().unwrap();
        let expected = state.sketch(sid).unwrap().plane;
        assert!(expected.origin.len() > 50.0, "the fixture must exercise a moved occurrence");
        assert_eq!(built.sketches.len(), 1);
        assert!(!built.sketches[0].curves.is_empty());
        assert_eq!(built.sketches[0].sketch.plane, expected, "{command}");
        assert_eq!(h.app.session.doc.to_json(), original);
    }
}

#[test]
fn sketch_corner_preselected_point_uses_the_same_identity_as_corner_picking() {
    let mut h = fixture();
    let state = h.app.session.world_state().unwrap();
    let sk = &state.sketch(1).unwrap().sketch;
    let index = sk.resolve_point("l1.end").unwrap();
    let point = sk.points[index].id.clone();
    h.app.session.selection = vec![Sel::SketchPoint { id: point }];
    h.app.start("sketch.fillet");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 1);
    pick(&mut h, [-15.0, 10.0], true);
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
}

#[test]
fn sketch_modify_keeps_custom_point_ids_that_contain_colons() {
    let mut h = fixture();
    h.app.run("sketch.point", json!({"point":[-40,0],"id":"2:centre"})).unwrap();
    h.app.start("sketch.pattern.circular");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::SketchCurve { id: "l1".into(), sketch: None }];
    d.inputs[1].items = vec![Sel::SketchPoint { id: "2:centre".into() }];
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["center"], "2:centre");
    for (command, params) in commands {
        h.app.run(&command, params).unwrap();
    }
    assert_eq!(h.app.session.world_state().unwrap().sketch(1).unwrap().sketch.curves.len(), 8);
}

fn tracking_fixture() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.rectangle.two_point", json!({"p0":[-30,-20],"p1":[30,20]})),
        ("sketch.circle.center", json!({"center":[-10,3],"radius":7})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[-30,0,0],"distance":180}));
    h.frames(3);
    h
}

#[test]
fn centre_and_midpoint_tracking_is_visual_in_idle_and_drawing_modes() {
    use cad_values::Vec2;
    let mut h = tracking_fixture();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    for tool in [None, Some("sketch.line"), Some("sketch.circle.center")] {
        if let Some(tool) = tool {
            h.app.start(tool);
        }
        for (anchor, end) in [([-10.0, 3.0], [20.0, 3.0]), ([0.0, 20.0], [0.0, -10.0]), ([30.0, 0.0], [-10.0, 0.0])] {
            step(&mut h, json!({"move":{"sketch":anchor}}));
            step(&mut h, json!({"move":{"sketch":end}}));
            let (a, b) = h.app.viewport.tracking.guide.expect("centre/MID guide");
            assert!(a.dist(Vec2::new(anchor[0], anchor[1])) < 1e-4);
            assert!(b.dist(Vec2::new(end[0], end[1])) < 1e-4);
            step(&mut h, json!({"move":{"sketch":[15,12]}}));
            assert!(h.app.viewport.tracking.guide.is_none(), "off-axis hides the guide");
        }
        step(&mut h, json!({"key":"Escape"}));
    }
    assert_eq!(h.app.session.doc.to_json(), before, "guides add no geometry or constraints");
    assert_eq!(h.app.session.undo.len(), undo);
}

/// #9105: while a drawing tool waits for a point, a rectangle corner starts a guide as a
/// midpoint does; idle hovering and the preference turned off keep the old centre/MID-only guides.
#[test]
fn a_corner_starts_a_guide_while_drawing_unless_turned_off() {
    use cad_values::Vec2;
    let mut h = tracking_fixture();
    assert!(h.app.preferences.sketch_tracking_points, "on by default");
    let before = h.app.session.doc.to_json();
    let corner = Vec2::new(30.0, 20.0);
    let hover_corner_then_level = |h: &mut Harness| {
        step(h, json!({"move":{"sketch":[30,20]}}));
        step(h, json!({"move":{"sketch":[45,20]}}));
        h.app.viewport.tracking.guide
    };
    assert!(hover_corner_then_level(&mut h).is_none(), "idle: a corner is no reference");
    for tool in ["sketch.line", "sketch.rectangle.two_point", "sketch.circle.center"] {
        h.app.start(tool);
        let (a, b) = hover_corner_then_level(&mut h).unwrap_or_else(|| panic!("{tool}: a guide from the corner"));
        assert!(a.dist(corner) < 1e-9 && b.dist(Vec2::new(45.0, 20.0)) < 1e-4, "{tool}: {a:?} {b:?}");
        step(&mut h, json!({"key":"Escape"}));
    }
    h.call("ui.prefs", json!({"sketch_tracking_points": false}));
    h.app.start("sketch.line");
    assert!(hover_corner_then_level(&mut h).is_none(), "the preference keeps the old guides");
    step(&mut h, json!({"move":{"sketch":[0,20]}}));
    step(&mut h, json!({"move":{"sketch":[0,-10]}}));
    assert!(h.app.viewport.tracking.guide.is_some(), "midpoints still guide");
    step(&mut h, json!({"key":"Escape"}));
    assert_eq!(h.app.session.doc.to_json(), before, "guides add no geometry or constraints");
}

#[test]
fn a_rectangle_snaps_to_an_infinite_line_crossing() {
    use cad_values::Vec2;
    let mut h = Harness::new();
    h.app.preferences.navigation.look_at_anim = false;
    for (command, params) in [
        ("sketch.create", json!({"plane":"XY"})),
        ("sketch.construction_line.vertical", json!({"at":[20,40]})),
        ("sketch.construction_line.horizontal", json!({"at":[40,15]})),
    ] {
        h.app.run(command, params).unwrap();
    }
    h.call("ui.camera", json!({"target":[20,15,0],"yaw":0,"pitch":std::f64::consts::FRAC_PI_2,"distance":120}));
    step(&mut h, json!({"start":"sketch.rectangle.two_point"}));
    step(&mut h, json!({"move":{"sketch":[20.4,15.4]}}));
    step(&mut h, json!({"click":{"sketch":[20.4,15.4]}}));
    let corner = h.app.tool.as_ref().unwrap().pts[0].0;
    assert!(corner.dist(Vec2::new(20.0, 15.0)) < 1e-9, "the infinite lines cross beyond their defining segments: {corner:?}");
    step(&mut h, json!({"click":{"sketch":[30,25]}}));
    step(&mut h, json!({"key":"Escape"}));
    let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    assert_eq!(sk.curves.len(), 6, "two construction lines and the rectangle");
    assert!(sk.points.iter().any(|p| p.pos.dist(Vec2::new(20.0, 15.0)) < 1e-9), "the committed rectangle keeps the snapped corner");
}

#[test]
fn two_recent_midpoints_snap_where_their_guides_meet() {
    use cad_values::Vec2;
    let mut h = tracking_fixture();
    // Grid snap at this zoom already rounds a nearby cursor onto the origin. Snap off leaves
    // the cursor where it is, so only the remembered crossing can pull it to (0, 0).
    h.app.run("sketch.options", json!({"snap": false})).unwrap();
    h.app.start("sketch.line");
    // Top midpoint (0, 20) and the circle centre (-10, 3) meet at (0, 3), which is not the
    // model origin and not a sketch point. A cursor a fraction of a millimetre away stays put
    // until both references have been hovered.
    let cross = Vec2::new(0.0, 3.0);
    let near = json!({"sketch":[0.4,3.3]});
    step(&mut h, json!({"move":{"sketch":[0,20]}}));
    let [x, y] = h.at(&near).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("viewport"));
    let (at, _) = crate::viewport::sketch_point_at(&h.app, &proj, pos).unwrap();
    assert!(at.dist(cross) > 0.2, "one reference does not pin both coordinates: {at:?}");
    step(&mut h, json!({"move":{"sketch":[-10,3]}}));
    step(&mut h, json!({"move":{"sketch":[0.4,3.3]}}));
    let (a, b) = h.app.viewport.tracking.guide.expect("current guide");
    let (c, d) = h.app.viewport.tracking.remembered_guide.expect("remembered guide");
    assert!(b.dist(cross) < 1e-6 && d.dist(cross) < 1e-6, "{a:?} {b:?} {c:?} {d:?}");
    let [x, y] = h.at(&near).unwrap();
    let pos = egui::pos2(x as f32, y as f32);
    let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("viewport"));
    let (at, _) = crate::viewport::sketch_point_at(&h.app, &proj, pos).unwrap();
    assert!(at.dist(cross) > 0.2, "the crossing snap is off until asked for: {at:?}");
    h.call("ui.prefs", json!({"sketch_recent_snap": true}));
    let (at, id) = crate::viewport::sketch_point_at(&h.app, &proj, pos).unwrap();
    assert!(id.is_none(), "{id:?}");
    assert!(at.dist(cross) < 1e-6, "{at:?}");
    crate::tool_modifiers::set_target_midpoint(true);
    let shifted = crate::viewport::sketch_point_at(&h.app, &proj, pos);
    crate::tool_modifiers::set_target_midpoint(false);
    let (at, _) = shifted.unwrap();
    assert!(at.dist(cross) > 0.2, "shift midpoint mode skips the crossing: {at:?}");
    step(&mut h, json!({"click":{"sketch":[0.4,3.3]}}));
    let placed = h.app.tool.as_ref().unwrap().pts[0].0;
    assert!(placed.dist(cross) < 1e-6, "{placed:?}");
    let curves = crate::open_meshing::session_world(&h.app.session).sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.len();
    assert_eq!(curves, 5, "the snap adds no construction geometry");
    h.call("ui.prefs", json!({"sketch_tracking_guides":false}));
    h.frames(2);
    let (at, _) = crate::viewport::sketch_point_at(&h.app, &proj, pos).unwrap();
    assert!(at.dist(cross) > 0.2, "the preference keeps the old cursor: {at:?}");
}

#[test]
fn a_single_guide_pulls_the_cursor_onto_its_axis_25163() {
    let mut h = tracking_fixture();
    // An end off the grid, so only the guide can place a point exactly in line with it.
    let end = Vec2::new(6.52, -5.37);
    h.app.run("sketch.line", json!({"points":[[6.52,-5.37],[14,-5.37]]})).unwrap();
    h.app.start("sketch.line");
    let point_held = |h: &mut Harness, at: [f64; 2], shift: bool| {
        let [x, y] = h.at(&json!({ "sketch": at })).unwrap();
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("viewport"));
        crate::tool_modifiers::set_target_midpoint(shift);
        let point = crate::viewport::sketch_point_at(&h.app, &proj, egui::pos2(x as f32, y as f32));
        crate::tool_modifiers::set_target_midpoint(false);
        point.unwrap().0
    };
    let point_at = |h: &mut Harness, at: [f64; 2]| point_held(h, at, false);
    step(&mut h, json!({"move":{"sketch":[6.52,-5.37]}}));
    step(&mut h, json!({"move":{"sketch":[6.6,10]}}));
    let (from, _) = h.app.viewport.tracking.guide.expect("the vertical guide shows");
    assert!(from.dist(end) < 1e-12);
    assert_eq!(point_at(&mut h, [6.6, 10.0]).x, end.x, "on the vertical guide");
    step(&mut h, json!({"move":{"sketch":[-2,-5.3]}}));
    assert_eq!(point_at(&mut h, [-2.0, -5.3]).y, end.y, "on the horizontal guide");
    step(&mut h, json!({"move":{"sketch":[6.6,10]}}));
    assert_ne!(point_held(&mut h, [6.6, 10.0], true).x, end.x, "Shift midpoint mode skips the guide");
    h.app.run("sketch.options", json!({"snap": false})).unwrap();
    assert_ne!(point_at(&mut h, [6.6, 10.0]).x, end.x, "Snap off leaves the cursor where it is");
    h.app.run("sketch.options", json!({"snap": true})).unwrap();
    // A changed document lets the references go: the end is hovered again.
    step(&mut h, json!({"move":{"sketch":[6.52,-5.37]}}));
    step(&mut h, json!({"move":{"sketch":[20,20]}}));
    assert_ne!(point_at(&mut h, [20.0, 20.0]).x, end.x, "no guide, no pull");
    step(&mut h, json!({"move":{"sketch":[6.6,10]}}));
    step(&mut h, json!({"click":{"sketch":[6.6,10]}}));
    assert_eq!(h.app.tool.as_ref().unwrap().pts[0].0.x, end.x, "the click lands on the guide");
}

#[test]
fn tracking_clears_on_escape_sketch_exit_and_preference_and_respects_suppression() {
    let mut h = tracking_fixture();
    for action in ["suppression", "preference", "escape", "exit"] {
        step(&mut h, json!({"move":{"sketch":[-10,3]}}));
        step(&mut h, json!({"move":{"sketch":[20,3]}}));
        assert!(h.app.viewport.tracking.guide.is_some());
        match action {
            "suppression" => step(&mut h, json!({"move":{"sketch":[20,3]},"alt":true})),
            "preference" => {
                h.call("ui.prefs", json!({"sketch_tracking_guides":false}));
                h.frames(2);
            }
            "escape" => step(&mut h, json!({"key":"Escape"})),
            _ => {
                h.app.run("sketch.finish", json!({})).unwrap();
                h.frames(2);
            }
        }
        assert!(h.app.viewport.tracking.guide.is_none(), "{action}");
        if action == "exit" {
            break;
        }
        if action == "preference" {
            h.call("ui.prefs", json!({"sketch_tracking_guides":true}));
        }
        step(&mut h, json!({"move":{"sketch":[15,12]}}));
    }
}

#[test]
fn tracking_does_not_leak_outside_the_viewport_or_into_another_sketch() {
    let mut h = tracking_fixture();
    step(&mut h, json!({"move":{"sketch":[-10,3]}}));
    step(&mut h, json!({"move":{"sketch":[20,3]}}));
    assert!(h.app.viewport.tracking.guide.is_some());
    h.call("ui.move", json!({"x":0,"y":0}));
    assert!(h.app.viewport.tracking.guide.is_none());
    step(&mut h, json!({"move":{"sketch":[20,3]}}));
    assert!(h.app.viewport.tracking.guide.is_none(), "leaving requires acquiring a reference again");
    step(&mut h, json!({"move":{"sketch":[-10,3]}}));
    step(&mut h, json!({"move":{"sketch":[20,3]}}));
    assert!(h.app.viewport.tracking.guide.is_some());
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.frames(3);
    assert!(h.app.viewport.tracking.guide.is_none());
}

/// Lining up while drawing (#7828), turned on (it is off by default): a fixture whose points sit
/// off the grid, so that only lining up can place a point exactly on them, seen from the top at
/// about 1 mm of snap tolerance.
fn lining_up_fixture(points: &[(&str, Value)]) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.navigation.look_at_anim = false;
    assert!(!h.app.preferences.sketch_align_points, "off unless turned on");
    h.app.preferences.sketch_align_points = true;
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    for (command, params) in points {
        h.app.run(command, params.clone()).unwrap();
    }
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[25,0,0],"distance":180}));
    h.frames(3);
    h
}

/// The active sketch's point at `at`, and the points level (`Horizontal`) or plumb (`Vertical`)
/// constraints tie it to.
fn point_and_alignments(h: &Harness, at: [f64; 2]) -> Option<(String, Vec<(&'static str, String)>)> {
    use solidcraft_engine::sketch::ConstraintKind::{HorizontalPoints, VerticalPoints};
    let st = crate::open_meshing::session_world(&h.app.session);
    let sk = &st.sketch(h.app.session.active_sketch?)?.sketch;
    let at = cad_values::Vec2::new(at[0], at[1]);
    let i = sk.points.iter().position(|p| p.pos.dist(at) < 1e-9)?;
    let id = |k: usize| sk.points.get(k).map(|p| p.id.clone()).unwrap_or_default();
    let tied = sk
        .constraints
        .iter()
        .filter_map(|c| match c.kind {
            HorizontalPoints { p, q } if p == i || q == i => Some(("Horizontal", id(if p == i { q } else { p }))),
            VerticalPoints { p, q } if p == i || q == i => Some(("Vertical", id(if p == i { q } else { p }))),
            _ => None,
        })
        .collect();
    Some((id(i), tied))
}

#[test]
fn line_up_takes_the_nearest_point_on_each_axis_on_its_own() {
    use crate::sketch_tools::{Lined, line_up};
    use cad_values::Vec2;
    let points = [(Some("a".to_string()), Vec2::new(0.0, 10.4)), (Some("b".to_string()), Vec2::new(50.3, -30.0)), (None, Vec2::new(5.0, 10.2))];
    let (level, plumb) = line_up(&points, Vec2::new(50.0, 10.0), 0.5);
    assert_eq!(level, Some(Lined { id: None, at: Vec2::new(5.0, 10.2), horizontal: true }), "the nearer of the two level points");
    assert_eq!(plumb, Some(Lined { id: Some("b".into()), at: Vec2::new(50.3, -30.0), horizontal: false }));
    // Right on a point is a point snap's business, not lining up; far from all, nothing.
    assert_eq!(line_up(&points, Vec2::new(50.3, -30.1), 0.5), (None, None));
    assert_eq!(line_up(&points, Vec2::new(25.0, -10.0), 0.5), (None, None));
}

/// #8089, a duplicate of #7828: a rectangle drawn beside another takes its height from one
/// rectangle and its width from a point below, both at once, and keeps both alignments, in the
/// rectangle's one undo step. With the preference off, only one axis lines up, as before.
#[test]
fn a_rectangle_corner_lines_up_with_two_points_at_once_and_keeps_both() {
    for aligning in [true, false] {
        let mut h = lining_up_fixture(&[
            ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20.37,10.43]})),
            ("sketch.point", json!({"point":[50.37,-30.21]})),
        ]);
        h.app.preferences.sketch_align_points = aligning;
        let undo = h.app.session.undo.len();
        let below = point_and_alignments(&h, [50.37, -30.21]).unwrap().0;
        step(&mut h, json!({"start":"sketch.rectangle.two_point"}));
        step(&mut h, json!({"click":{"sketch":[30,0.3]}}));
        step(&mut h, json!({"move":{"sketch":[50.2,10.6]}}));
        if aligning {
            step(&mut h, json!({"expect":{"count":{"name":"sketch_align_guides","value":2}}}));
        }
        step(&mut h, json!({"click":{"sketch":[50.2,10.6]}}));
        let corner = point_and_alignments(&h, [50.37, 10.43]);
        if !aligning {
            assert!(corner.is_none(), "off: the corner follows the grid, not the other points");
            continue;
        }
        let (_, tied) = corner.expect("the corner lands level with the rectangle's top and plumb with the point");
        assert!(tied.iter().any(|(kind, to)| *kind == "Vertical" && *to == below), "{tied:?}");
        assert!(tied.iter().any(|(kind, _)| *kind == "Horizontal"), "{tied:?}");
        let (_, start) = point_and_alignments(&h, [30.0, 0.0]).expect("the first corner lines up with the bottom");
        assert!(start.iter().any(|(kind, _)| *kind == "Horizontal"), "{start:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "the alignments are in the rectangle's undo step");
    }
}

/// #13413: a point placed on the dotted guide from a line's midpoint stays plumb with that
/// midpoint, through a Midpoint point on the line, in the point's one undo step. With the
/// preference off, the guide only places the point, as before.
#[test]
fn a_point_on_a_midpoint_guide_stays_lined_up_with_the_midpoint() {
    use solidcraft_engine::sketch::ConstraintKind::{Midpoint, VerticalPoints};
    for aligning in [true, false] {
        let mut h = lining_up_fixture(&[("sketch.line", json!({"points":[[10.37,5.21],[30.37,5.21]],"infer":false}))]);
        h.app.preferences.sketch_align_points = aligning;
        h.app.preferences.sketch_tracking_guides = true;
        let undo = h.app.session.undo.len();
        step(&mut h, json!({"start":"sketch.point"}));
        step(&mut h, json!({"move":{"sketch":[20.37,5.21]}}));
        step(&mut h, json!({"move":{"sketch":[20.2,30.4]}}));
        assert!(h.app.viewport.tracking.guide.is_some(), "the midpoint's guide is showing");
        step(&mut h, json!({"click":{"sketch":[20.2,30.4]}}));
        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let placed = sk.points.iter().position(|p| p.pos.y > 25.0).expect("the point is placed");
        let plumb: Vec<usize> = sk
            .constraints
            .iter()
            .filter_map(|c| match c.kind {
                VerticalPoints { p, q } if p == placed => Some(q),
                VerticalPoints { p, q } if q == placed => Some(p),
                _ => None,
            })
            .collect();
        if !aligning {
            assert!(plumb.is_empty(), "off: no constraint, {plumb:?}");
            continue;
        }
        assert!((sk.points[placed].pos.x - 20.37).abs() < 1e-6, "on the midpoint's guide: {:?}", sk.points[placed].pos);
        assert_eq!(plumb.len(), 1, "one Vertical constraint");
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, Midpoint { p, .. } if p == plumb[0])), "it ties to the line's midpoint");
        drop(st);
        assert_eq!(h.app.session.undo.len(), undo + 1, "the constraint is in the point's undo step");
    }
}

/// #20859: a point placed where the guides from two edges' midpoints cross, at a rectangle's
/// centre, stays plumb with the top edge's midpoint and level with the right edge's, also when
/// "Snap to where two guides cross" takes the point there first, and not with a free point
/// that happens to be level or plumb with it. With lining up off, the crossing snap only places
/// the point, as before.
#[test]
fn a_point_where_two_midpoint_guides_cross_stays_lined_up_with_both() {
    use solidcraft_engine::sketch::ConstraintKind::Midpoint;
    for (aligning, crossing) in [(true, true), (true, false), (false, true)] {
        let mut h = lining_up_fixture(&[
            ("sketch.rectangle.two_point", json!({"p0":[20,10],"p1":[100,50]})),
            ("sketch.point", json!({"point":[130,30]})),
            ("sketch.point", json!({"point":[60,75]})),
        ]);
        h.app.preferences.sketch_align_points = aligning;
        h.app.preferences.sketch_recent_snap = crossing;
        h.app.preferences.sketch_tracking_guides = true;
        h.call("ui.camera", json!({"target":[60,30,0],"distance":180}));
        h.frames(2);
        let undo = h.app.session.undo.len();
        step(&mut h, json!({"start":"sketch.point"}));
        step(&mut h, json!({"move":{"sketch":[60,50]}}));
        step(&mut h, json!({"move":{"sketch":[100,30]}}));
        step(&mut h, json!({"move":{"sketch":[60.3,30.2]}}));
        step(&mut h, json!({"click":{"sketch":[60.3,30.2]}}));
        let case = format!("aligning {aligning}, crossing {crossing}");
        let Some((_, tied)) = point_and_alignments(&h, [60.0, 30.0]) else {
            assert!(!aligning && !crossing, "{case}: the point lands on the centre");
            continue;
        };
        if !aligning {
            assert!(tied.is_empty(), "{case}: no constraint, {tied:?}");
            continue;
        }
        let st = crate::open_meshing::session_world(&h.app.session);
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        let at = |id: &str| sk.points.iter().position(|p| p.id == id).map(|i| (i, sk.points[i].pos));
        let midpoint = |i: usize| sk.constraints.iter().any(|c| matches!(c.kind, Midpoint { p, .. } if p == i));
        assert_eq!(tied.len(), 2, "{case}: {tied:?}");
        for (kind, other) in &tied {
            let (i, pos) = at(other).expect("the tied point is in the sketch");
            assert!(midpoint(i), "{case}: {kind} ties to an edge's midpoint");
            let expected = if *kind == "Vertical" { [60.0, 50.0] } else { [100.0, 30.0] };
            assert!(pos.dist(cad_values::Vec2::new(expected[0], expected[1])) < 1e-6, "{case}: {kind} to {pos:?}");
        }
        drop(st);
        assert_eq!(h.app.session.undo.len(), undo + 1, "{case}: the constraints are in the point's undo step");
    }
}

/// #7828: a line kept horizontal from its start also lines up under a point above, and the
/// click keeps both: the line's Horizontal and the end's alignment with that point.
#[test]
fn a_horizontal_line_ends_plumb_with_a_point_above_and_keeps_both() {
    let mut h = lining_up_fixture(&[("sketch.point", json!({"point":[20.37,30.13]}))]);
    let above = point_and_alignments(&h, [20.37, 30.13]).unwrap().0;
    step(&mut h, json!({"start":"sketch.line"}));
    step(&mut h, json!({"click":{"sketch":[0,0]}}));
    step(&mut h, json!({"move":{"sketch":[20.2,0.15]}}));
    step(&mut h, json!({"expect":{"count":{"name":"sketch_align_guides","value":1}}}));
    step(&mut h, json!({"click":{"sketch":[20.2,0.15]}}));
    step(&mut h, json!({"key":"Escape"}));
    let (_, tied) = point_and_alignments(&h, [20.37, 0.0]).expect("the end is level with the start and plumb with the point");
    assert_eq!(tied, [("Vertical", above)]);
    let st = crate::open_meshing::session_world(&h.app.session);
    let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(
        sk.constraints.iter().any(|c| matches!(c.kind, solidcraft_engine::sketch::ConstraintKind::Horizontal { .. })),
        "the line stays horizontal"
    );
}

/// #7114: a point placed near a visible grid intersection lands on that intersection. The
/// sketch snapped to a tenth of the drawn grid's spacing, a hidden lattice between the lines
/// the user can see, so a point placed on an intersection landed beside it.
#[test]
fn a_point_near_a_visible_grid_intersection_snaps_to_it_7114() {
    use cad_values::Vec2;
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.settle();
    h.step(&json!({"start":"sketch.point"})).unwrap();
    // The drawn grid's own spacing, and a crossing of its lines.
    let minor = solidcraft_engine::view::grid_step(h.app.cam.half_height()).0;
    let at = Vec2::new(minor * 4.0, minor * 4.0);
    // A little off that crossing: on the hidden finer lattice the point would land beside it,
    // on the grid the user can see it lands on it.
    let off = Vec2::new(at.x + minor / 16.0, at.y);
    h.step(&json!({"move":{"sketch":[off.x, off.y]}})).unwrap();
    let hover = h.app.tool.as_ref().unwrap().hover.as_ref().unwrap().0;
    assert_eq!(hover, at, "the point lands on the visible grid intersection");
}

/// #41286: with "Snap to the grid's visible crossings" off, a point and the free coordinate of a
/// lined-up point land on a tenth of the drawn step, not on the drawn lines. Snap off (Sketch
/// Palette) only frees the point that lines up with nothing.
#[test]
fn a_point_between_the_grid_lines_snaps_to_a_tenth_with_the_preference_off_41286() {
    let mut h = lining_up_fixture(&[("sketch.point", json!({"point":[3.7,100.3]}))]);
    h.call("ui.camera", json!({"target":[25,60,0],"distance":1000}));
    h.frames(3);
    let drawn = solidcraft_engine::view::sketch_grid_step(h.app.cam.half_height()).0;
    assert!((drawn - 10.0).abs() < 1e-9, "the view draws the 10 mm lines: {drawn}");
    step(&mut h, json!({"start":"sketch.point"}));
    // (visible crossings, Snap, where a mid-cell pointer lands, where one level with the point lands)
    for (visible, snap, free, lined) in [
        (true, true, [40.0, 30.0], [40.0, 100.3]),
        (false, true, [43.0, 27.0], [43.0, 100.3]),
        (true, false, [43.2, 26.9], [40.0, 100.3]),
        (false, false, [43.2, 26.9], [43.0, 100.3]),
    ] {
        h.app.preferences.sketch_snap_to_visible_grid = visible;
        h.app.run("sketch.options", json!({"snap":snap})).unwrap();
        for (pointer, lands) in [([43.2, 26.9], free), ([43.2, 101.5], lined)] {
            step(&mut h, json!({"move":{"sketch":pointer}}));
            let at = h.app.tool.as_ref().unwrap().hover.as_ref().unwrap().0;
            // A point left at the cursor is only as exact as the screen position.
            let within = if snap { 1e-9 } else { 1e-3 };
            assert!(
                at.dist(Vec2::new(lands[0], lands[1])) < within,
                "visible crossings {visible}, snap {snap}: {pointer:?} landed at {at:?}, not {lands:?}"
            );
        }
    }
}

/// #2604: a fixed snap step holds at every zoom, for a free point and for the free coordinate of
/// a lined-up one, whichever way the grid snaps. Snap off frees the point that lines up with nothing.
#[test]
fn a_fixed_snap_step_holds_at_every_zoom_2604() {
    let mut h = lining_up_fixture(&[("sketch.point", json!({"point":[3.7,100.3]}))]);
    step(&mut h, json!({"start":"sketch.point"}));
    h.call("ui.prefs", json!({"sketch_snap_step_mm": 2.5}));
    for distance in [600, 1000] {
        h.call("ui.camera", json!({"target":[25,60,0],"distance":distance}));
        h.frames(3);
        for (visible, snap, free) in [(true, true, [42.5, 27.5]), (false, true, [42.5, 27.5]), (true, false, [43.2, 26.9])] {
            h.app.preferences.sketch_snap_to_visible_grid = visible;
            h.app.run("sketch.options", json!({"snap":snap})).unwrap();
            for (pointer, lands) in [([43.2, 26.9], free), ([43.2, 101.0], [42.5, 100.3])] {
                step(&mut h, json!({"move":{"sketch":pointer}}));
                let at = h.app.tool.as_ref().unwrap().hover.as_ref().unwrap().0;
                let within = if snap { 1e-9 } else { 1e-3 };
                assert!(
                    at.dist(Vec2::new(lands[0], lands[1])) < within,
                    "distance {distance}, visible crossings {visible}, snap {snap}: {pointer:?} landed at {at:?}, not {lands:?}"
                );
            }
        }
    }
    // The values the control channel refuses leave the step alone; zero goes back to the grid.
    for bad in [-1.0, 0.0001, 5000.0] {
        assert!(crate::prefs::control(&mut h.app, &json!({"sketch_snap_step_mm": bad})).is_err(), "{bad}");
        assert_eq!(h.app.preferences.sketch_snap_step_mm, 2.5);
    }
    h.call("ui.prefs", json!({"sketch_snap_step_mm": 0}));
    assert_eq!(crate::prefs::sketch_snap_step(&h.app.preferences), None);
    // A saved step out of range refuses no other setting, and goes back to the grid.
    h.app.preferences.sketch_snap_step_mm = 5000.0;
    h.call("ui.prefs", json!({"length_decimals": 4}));
    assert_eq!((h.app.preferences.length_decimals, h.app.preferences.sketch_snap_step_mm), (4, 0.0));
}

/// A box with a Ø6 hole at (15, 20), seen from the top, and a sketch on XY under it.
fn holed_box_sketch() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.ui.show_browser = false;
    h.app.preferences.navigation.look_at_anim = false;
    h.app.run("solid.box", json!({"length": 60, "width": 40, "height": 10})).unwrap();
    h.app.run("solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"})).unwrap();
    h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
    // Snap off: only a snap, not the grid, can put the point exactly on the centre.
    h.app.run("sketch.options", json!({"snap": false})).unwrap();
    step(&mut h, json!({"call":"ui.view","params":{"view":"top"}}));
    step(&mut h, json!({"call":"ui.camera","params":{"target":[30,20,0],"distance":160}}));
    h
}

fn sketch_points(h: &Harness) -> Vec<cad_values::Vec2> {
    let st = h.app.session.world_state().unwrap();
    st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.points.iter().map(|p| p.pos).collect()
}

/// Snap points in sketch tools (#11229): hovering a hole's rim wakes its centre, and a sketch
/// point clicked near it lands on the centre projected into the sketch. With the preference
/// off the click stays where it is.
#[test]
fn sketch_point_snaps_to_a_model_holes_woken_centre() {
    let centre = cad_values::Vec2::new(15.0, 20.0);
    for on in [true, false] {
        let mut h = holed_box_sketch();
        h.call("ui.prefs", json!({"snap_points": on}));
        h.app.start("sketch.point");
        step(&mut h, json!({"move":{"world":[18,20,10]}}));
        assert_eq!(h.app.viewport.woken.points.is_empty(), !on, "{:?}", h.app.viewport.woken);
        let before = sketch_points(&h).len();
        step(&mut h, json!({"click":{"world":[15.4,20.3,10]}}));
        let pts = sketch_points(&h);
        assert_eq!(pts.len(), before + 1, "{pts:?}");
        let placed = pts[before];
        assert_eq!(placed.dist(centre) < 1e-6, on, "snap points {on}: {placed:?}");
    }
}

/// #9678: on a plane above a round part that stands on the origin, a click on the part's woken
/// centre lands on the sketch's origin, where that centre projects to, seen from the side too.
#[test]
fn a_woken_centre_below_the_plane_lands_on_the_sketchs_origin() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":12,"height":10,"base":[0,0,0],"body_name":"Round","operation":"new"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","offset":20})).unwrap();
    h.call("ui.camera", json!({"target":[0,0,10],"yaw":-0.785,"pitch":0.9,"distance":120}));
    h.settle();
    h.app.start("sketch.circle.center");
    step(&mut h, json!({"move":{"world":[12,0,10]}}));
    assert!(!h.app.viewport.woken.points.is_empty(), "the rim wakes its centre");
    step(&mut h, json!({"click":{"world":[0.4,0.3,10]}}));
    step(&mut h, json!({"click":{"sketch":[-30,0]}}));
    let world = h.app.session.world_state().unwrap();
    let sketch = &world.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    let Some(solidcraft_engine::sketch::CurveKind::Circle { c, .. }) = sketch.curves.first().map(|c| c.kind.clone()) else { panic!("a circle") };
    assert!(sketch.points[c].pos.dist(Vec2::ZERO) < 1e-9, "{:?}", sketch.points[c].pos);
}

/// In a sketch, Shift targets a midpoint, so it doesn't keep the woken snap points the way it
/// does in a dialog's point input (#11809): with Shift held, the pointer going from the hole's
/// rim onto the box's top edge wakes the edge's points.
#[test]
fn shift_in_a_sketch_doesnt_keep_the_snap_points() {
    let mut h = holed_box_sketch();
    h.app.start("sketch.point");
    step(&mut h, json!({"move":{"world":[18,20,10]}}));
    let rim = h.app.viewport.woken.item.clone();
    assert!(rim.is_some(), "{:?}", h.app.viewport.woken);
    step(&mut h, json!({"move":{"world":[40,0,10]},"shift":true}));
    assert!(h.app.viewport.woken.item.is_some() && h.app.viewport.woken.item != rim, "{:?}", h.app.viewport.woken);
}

/// Draws a rectangle from `a` to `b` with the tool `cmd`, Shift held for the second corner when
/// `square` is set, and returns the corner points the new curves span (width, height) and whether
/// the sketch holds an Equal constraint.
fn drawn_rectangle(cmd: &str, a: [f64; 2], b: [f64; 2], square: bool, preference: bool) -> ((f64, f64), bool) {
    let mut h = fixture();
    h.app.preferences.sketch_square_rectangles = preference;
    step(&mut h, json!({"start": cmd}));
    step(&mut h, json!({"click":{"sketch":a}}));
    step(&mut h, json!({"move":{"sketch":b},"shift":square}));
    step(&mut h, json!({"click":{"sketch":b},"shift":square}));
    let world = crate::open_meshing::session_world(&h.app.session);
    let sketch = &world.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    // The fixture's three lines come first: the rectangle's curves follow them.
    let mut lo = Vec2::new(f64::MAX, f64::MAX);
    let mut hi = Vec2::new(f64::MIN, f64::MIN);
    for curve in sketch.curves.iter().skip(3) {
        for p in curve.kind.ends().into_iter().flat_map(|(a, b)| [sketch.point(a), sketch.point(b)]).flatten() {
            lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    }
    let equal = sketch.constraints.iter().any(|k| matches!(k.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. }));
    ((hi.x - lo.x, hi.y - lo.y), equal)
}

#[test]
fn shift_makes_a_two_point_rectangle_a_square_with_equal_sides() {
    let ((w, h), equal) = drawn_rectangle("sketch.rectangle.two_point", [20.0, -30.0], [50.0, -15.0], true, true);
    assert!((w - 30.0).abs() < 1e-6 && (h - 30.0).abs() < 1e-6, "{w} x {h}");
    assert!(equal, "a square keeps its sides equal");
    let ((w, h), equal) = drawn_rectangle("sketch.rectangle.two_point", [20.0, -30.0], [50.0, -15.0], false, true);
    assert!((w - 30.0).abs() < 1e-6 && (h - 15.0).abs() < 1e-6, "{w} x {h}");
    assert!(!equal, "without Shift nothing changes");
}

#[test]
fn square_rectangles_preference_off_keeps_shift_for_midpoints() {
    let ((w, h), equal) = drawn_rectangle("sketch.rectangle.two_point", [20.0, -30.0], [50.0, -15.0], true, false);
    assert!((w - 30.0).abs() < 1e-6 && (h - 15.0).abs() < 1e-6, "{w} x {h}");
    assert!(!equal);
}

#[test]
fn typed_sizes_win_over_shift_and_leave_no_failed_equal() {
    let mut h = fixture();
    h.app.preferences.sketch_square_rectangles = true;
    step(&mut h, json!({"start": "sketch.rectangle.two_point"}));
    step(&mut h, json!({"click":{"sketch":[20.0, -30.0]}}));
    step(&mut h, json!({"move":{"sketch":[50.0, -15.0]},"shift":true}));
    for (text, next) in [("10", Some("Tab")), ("25", None)] {
        step(&mut h, json!({"key": "A", "cmd": true}));
        step(&mut h, json!({"text": text}));
        if let Some(key) = next {
            step(&mut h, json!({"key": key}));
        }
    }
    step(&mut h, json!({"key": "Enter","shift":true}));
    h.settle();
    assert!(!matches!(&h.app.status, Some((_, _, true))), "no error: {:?}", h.app.status);
    let world = crate::open_meshing::session_world(&h.app.session);
    let sketch = &world.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
    assert!(sketch.curves.len() >= 7, "the 10 x 25 rectangle was drawn");
    assert!(
        !sketch.constraints.iter().any(|k| matches!(k.kind, solidcraft_engine::sketch::ConstraintKind::Equal { .. })),
        "the typed sizes define it, no Equal beside them"
    );
}

#[test]
fn shift_makes_a_centre_rectangle_a_square() {
    let ((w, h), equal) = drawn_rectangle("sketch.rectangle.center", [30.0, -30.0], [40.0, -25.0], true, true);
    assert!((w - 20.0).abs() < 1e-6 && (h - 20.0).abs() < 1e-6, "{w} x {h}");
    assert!(equal);
}

/// Finishing the sketch, by the command or either Finish button, closes an Offset dialog that
/// was open in it: Offset needs the sketch, so its OK could only be refused (#7424).
#[test]
fn finishing_the_sketch_closes_its_offset_dialog() {
    for finish in [None, Some("sketch_palette:finish"), Some("button:sketch.finish")] {
        let mut h = fixture();
        step(&mut h, json!({"call":"ui.camera","params":{"target":[-40,0,0],"distance":150}}));
        step(&mut h, json!({"start":"sketch.offset"}));
        step(&mut h, json!({"drag":[{"sketch":[-32,8]},{"sketch":[-13,27]}]}));
        h.frames(3);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2);
        match finish {
            None => {
                h.app.run("sketch.finish", json!({})).unwrap();
            }
            Some(handle) => step(&mut h, json!({"click":{"handle":handle}})),
        }
        h.settle();
        assert!(h.app.session.active_sketch.is_none(), "{finish:?}: the sketch is finished");
        assert!(h.app.dialog.is_none(), "{finish:?}: the Offset dialog closed with the sketch");
    }
}
