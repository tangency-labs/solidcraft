use crate::scenario::Harness;
use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, kernel};
use solidcraft_engine::geom::MeshGeom;

fn fixture(mut h: Harness, extra: Value) -> Harness {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[15,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut params = json!({"sketch":"Profile","axis":"Y","angle":"90 deg","operation":"new","name":"Turn","body_name":"Main"});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    h.app.run("solid.revolve", params).unwrap();
    h.frames(4);
    h
}
fn open(h: &mut Harness) {
    h.step(&json!({"call":"ui.view","params":{"view":"front"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.step(&json!({"call":"ui.scroll","params":{"x":700,"y":450,"delta":-400}})).unwrap();
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Turn"}})).unwrap();
    h.frames(8);
}
fn at_angle(degrees: f64) -> Value {
    let a = degrees.to_radians();
    json!([12.5 * a.det_cos(), 2.5, 12.5 * a.det_sin()])
}
fn handle_at(h: &mut Harness, name: &str, world: Value) {
    let actual = h.at(&json!({"handle":name})).unwrap();
    let expected = h.at(&json!({"world":world})).unwrap();
    assert!((actual[0] - expected[0]).det_hypot(actual[1] - expected[1]) < 1.0, "{actual:?} != {expected:?}");
}
fn volume(h: &Harness) -> f64 {
    kernel::measure(&h.app.session.world_state().unwrap().body("Main").unwrap().body).unwrap().volume
}
fn angle(h: &Harness) -> String {
    let FeatureKind::Revolve { angle, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    angle.to_string()
}
fn expected_volume(degrees: f64) -> f64 {
    0.5 * (225.0 - 100.0) * 5.0 * degrees.to_radians()
}

#[test]
fn actual_positive_negative_axis_and_negative_sweep_drags_follow_geometry() {
    for (params, sign) in [(json!({}), 1.0), (json!({"axis":{"origin":[0,0,0],"dir":[0,-2,0]}}), 1.0), (json!({"angle":"-90 deg"}), -1.0)] {
        let mut h = fixture(Harness::new(), params.clone());
        let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
        let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
        let undo = h.app.session.undo.len();
        open(&mut h);
        handle_at(&mut h, "revolve", at_angle(sign * 90.0));
        h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(sign * 60.0)}]})).unwrap();
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let preview = h.app.session.preview_world(&commands).unwrap();
        assert!((kernel::measure(&preview.after.body("Main").unwrap().body).unwrap().volume - expected_volume(60.0)).abs() < 0.03);
        let bounds = preview.after.body("Main").unwrap().mesh().bounds();
        if sign > 0.0 {
            assert!(bounds.min.z > -1e-8 && bounds.max.z > 12.9);
        } else {
            assert!(bounds.max.z < 1e-6 && bounds.min.z < -12.9, "{params}: {bounds:?}");
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(angle(&h), if params.get("angle").is_some() { "-60 deg" } else { "60 deg" });
        assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
        assert!((volume(&h) - expected_volume(60.0)).abs() < 0.03);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    }
}

#[test]
fn symmetric_boundary_drags_edit_included_angle_and_cancel_is_lossless() {
    for (handle, sign) in [("revolve", 1.0), ("revolve2", -1.0)] {
        let mut h = fixture(Harness::new(), json!({"angle":"120 deg","direction":"symmetric"}));
        let original = serde_json::to_value(&*h.app.session.doc).unwrap();
        let undo = h.app.session.undo.len();
        open(&mut h);
        handle_at(&mut h, "revolve", at_angle(60.0));
        handle_at(&mut h, "revolve2", at_angle(-60.0));
        h.step(&json!({"drag":[{"handle":handle},{"world":at_angle(sign * 45.0)}]})).unwrap();
        let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
        assert_eq!(entered, "90 deg");
        h.step(&json!({"widget":"Cancel"})).unwrap();
        assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), original);
        assert_eq!(h.app.session.undo.len(), undo);
        open(&mut h);
        h.step(&json!({"drag":[{"handle":handle},{"world":at_angle(sign * 45.0)}]})).unwrap();
        let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
        assert_eq!(entered, "90 deg", "second {handle} drag");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!((volume(&h) - expected_volume(90.0)).abs() < 0.1, "{handle}: {} angle {}", volume(&h), angle(&h));
        let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
        assert!((bounds.max.z - 15.0 / 2.0f64.sqrt()).abs() < 0.03 && (bounds.min.z + 15.0 / 2.0f64.sqrt()).abs() < 0.03);
        let path = h.dir.join("symmetric.solidcraft");
        h.app.run("file.save", json!({"path":path})).unwrap();
        h.app.run("doc.open", json!({"path":path})).unwrap();
        assert_eq!(angle(&h), "90 deg");
        assert!((volume(&h) - expected_volume(90.0)).abs() < 0.1);
    }
}

#[test]
fn to_object_displays_derived_sweep_without_dormant_edit_until_angle_selected() {
    let mut h = fixture(Harness::new(), json!({"angle":"45 deg","angle2":"30 deg","to":[0,2,12]}));
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    open(&mut h);
    assert!(h.widget("Sweep 90.0°").is_some());
    assert!(crate::scenario::handle_at("revolve").is_none());
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"180 deg"})).unwrap();
    let crate::dialogs::Kind::Revolve { angle, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
    assert_eq!(angle, "45 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:Angle"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"90 deg"})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    let FeatureKind::Revolve { to, angle2, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert!(to.is_none());
    assert_eq!(angle2.as_deref(), Some("30 deg"));
    assert!((volume(&h) - expected_volume(120.0)).abs() < 0.03);
}

#[test]
fn two_side_boundary_preserves_other_angle_and_parameter_binding() {
    let mut h = fixture(Harness::new(), json!({"angle":"60 deg","angle2":"30 deg"}));
    h.app.run("solid.box", json!({"length":1,"width":1,"height":"(d2 / (1 rad)) * 1 mm","corner":[30,0,0],"body_name":"Dependent"})).unwrap();
    let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
    open(&mut h);
    handle_at(&mut h, "revolve", at_angle(60.0));
    handle_at(&mut h, "revolve2", at_angle(-30.0));
    h.step(&json!({"drag":[{"handle":"revolve2"},{"world":at_angle(-45.0)}]})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    let FeatureKind::Revolve { angle, angle2, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert_eq!(angle, "60 deg");
    assert_eq!(angle2.as_deref(), Some("45 deg"));
    assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
    assert!((h.app.session.world_state().unwrap().body("Dependent").unwrap().mesh().bounds().max.z - std::f64::consts::FRAC_PI_4).abs() < 1e-8);
    assert!((volume(&h) - expected_volume(105.0)).abs() < 0.03);
}

#[test]
fn selected_second_placement_custom_axis_handle_and_preview_stay_in_its_frame() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner"})).unwrap();
    let mut h = fixture(h, json!({"axis":{"origin":[0,0,0],"dir":[0,2,0]}}));
    let second = h.app.run("occurrence.copy", json!({"component":owner["component"],"translate":[100,0,20]})).unwrap()["occurrence"].clone();
    h.app.run("occurrence.move", json!({"occurrence":second,"axis":[0,0,1],"angle":"17 deg"})).unwrap();
    h.app.run("component.activate", json!({"component":owner["component"],"occurrence":second,"path":[second]})).unwrap();
    let frame = h.app.session.active_component_frame();
    let world = |degrees: f64| {
        let a = degrees.to_radians();
        let p = solidcraft_engine::doc::apply_point(&frame, cad_values::Vec3::new(12.5 * a.det_cos(), 2.5, 12.5 * a.det_sin()));
        json!([p.x, p.y, p.z])
    };
    let axis = match &h.app.session.doc.find_feature("Turn").unwrap().kind {
        FeatureKind::Revolve { axis, .. } => axis.clone(),
        _ => panic!("revolve"),
    };
    open(&mut h);
    assert_eq!(crate::scenario::count_of("dialog:selection:Axis:filled"), Some(1.0), "the stored custom axis stays selected");
    handle_at(&mut h, "revolve", world(90.0));
    h.step(&json!({"drag":[{"handle":"revolve"},{"world":world(60.0)}]})).unwrap();
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let preview = h.app.session.preview_world(&commands).unwrap();
    let placed = preview.after.bodies.iter().find(|body| body.mesh().bounds().center().x > 50.0).unwrap();
    assert!((kernel::measure(&placed.body).unwrap().volume - expected_volume(60.0)).abs() < 0.03);
    h.step(&json!({"widget":"OK"})).unwrap();
    let FeatureKind::Revolve { axis: after, angle, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert_eq!(after, &axis);
    assert_eq!(angle, "60 deg");
    assert_eq!(h.app.session.active_occurrence_path.as_deref(), Some(&[second.as_u64().unwrap()][..]));
}

#[test]
fn curved_to_object_has_surface_feedback_without_an_angular_handle_or_input() {
    let mut h = Harness::new();
    h.app.run("solid.cylinder", json!({"radius":3,"height":5,"base":[0,0,12],"axis":"Y","operation":"new","body_name":"Target"})).unwrap();
    let mut h = fixture(h, json!({}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:To Object"}})).unwrap();
    let mut dialog = h.app.dialog.take().unwrap();
    dialog.active = dialog.inputs.iter().position(|input| input.label == "To Object").unwrap();
    dialog.pick(&h.app.session, solidcraft_engine::Sel::Vertex { body: "Target".into(), point: cad_values::Vec3::new(0.0, 2.0, 15.0) });
    h.app.dialog = Some(dialog);
    h.frames(8);
    assert!(h.widget("To surface").is_some());
    assert!(crate::scenario::handle_at("revolve").is_none());
    assert!(crate::scenario::handle_at("revolve2").is_none());
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"180 deg"})).unwrap();
    let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
    assert_eq!(entered, "90 deg");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(angle(&h), "90 deg");
}

#[test]
fn to_object_pick_row_shows_right_below_the_type_row() {
    let mut h = fixture(Harness::new(), json!({}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:To Object"}})).unwrap();
    h.frames(4);
    let rect = |name: &str| crate::scenario::rect_of(name).unwrap_or_else(|| panic!("{name} not drawn"));
    let (axis, ty, to) = (rect("dialog:field:Axis"), rect("dialog:segments:Type"), rect("dialog:field:To Object"));
    assert!(axis.bottom() <= ty.top() && ty.bottom() <= to.top(), "Axis {axis:?}, Type {ty:?}, To Object {to:?}");
}

#[test]
fn free_drag_and_invalid_expression_stay_editable_before_commit() {
    let mut h = fixture(Harness::new(), json!({}));
    open(&mut h);
    h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(37.3)}],"ctrl":true})).unwrap();
    let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
    assert!((h.app.session.doc.eval(entered, solidcraft_engine::doc::expr::Kind::Angle).unwrap().to_degrees() - 37.3).abs() < 0.2);
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"unknown_angle"})).unwrap();
    h.frames(4);
    assert!(h.widget("unknown_angle").is_some());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_some());
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"60 deg"})).unwrap();
    let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
    assert_eq!(entered, "60 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|dialog| &dialog.error));
    assert_eq!(angle(&h), "60 deg");
    assert!((volume(&h) - expected_volume(60.0)).abs() < 0.03);
}

/// Typing 0° builds no solid, and the dialog keeps the range error. The grab point stays on
/// the profile, and dragging it brings the angle back.
#[test]
fn zero_angle_keeps_the_grab_point_and_a_drag_brings_the_angle_back() {
    for (params, handle, drag_to, entered_angle, committed) in
        [(json!({}), "revolve", 45.0, "45 deg", 45.0), (json!({"direction": "symmetric"}), "revolve2", -45.0, "90 deg", 90.0)]
    {
        let mut h = fixture(Harness::new(), params.clone());
        open(&mut h);
        h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"0 deg"})).unwrap();
        h.frames(4);
        handle_at(&mut h, "revolve", at_angle(0.0));
        // A preview refusal stays on the preview while the angle field is still being typed in.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the preview did not finish");
            h.frames(1);
        }
        let error = h.app.dialog.as_ref().and_then(|dialog| dialog.error.clone()).or_else(|| h.app.preview.error.clone()).unwrap_or_default();
        assert!(error.contains("more than 0"), "{error}");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_some(), "a zero angle still builds no solid");
        h.step(&json!({"drag":[{"handle":handle},{"world":at_angle(drag_to)}]})).unwrap();
        let crate::dialogs::Kind::Revolve { angle: entered, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
        assert_eq!(entered, entered_angle);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|dialog| &dialog.error));
        assert_eq!(angle(&h), entered_angle);
        let got = volume(&h);
        let want = expected_volume(committed);
        // A symmetric drag that starts with both handles stacked at 0° lands within a tenth of a
        // cubic millimetre of the analytic quarter turn.
        assert!((got - want).abs() < 0.1, "params={params} got={got} want={want}");
    }
}

#[test]
fn second_side_can_be_dragged_to_zero_without_becoming_full_turn() {
    let mut h = fixture(Harness::new(), json!({"angle":"60 deg","angle2":"30 deg"}));
    open(&mut h);
    h.step(&json!({"drag":[{"handle":"revolve2"},{"world":at_angle(0.0)}]})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("angle2"), Some(&json!("0 deg")));
    h.step(&json!({"widget":"OK"})).unwrap();
    let FeatureKind::Revolve { angle2, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert_eq!(angle2.as_deref(), Some("0 deg"));
    assert!((volume(&h) - expected_volume(60.0)).abs() < 0.03);
}

#[test]
fn edge_on_ring_drag_uses_nearest_projected_branch() {
    let mut h = fixture(Harness::new(), json!({}));
    open(&mut h);
    h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
    handle_at(&mut h, "revolve", at_angle(90.0));
    h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(60.0)}]})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(angle(&h), "60 deg");
    assert!((volume(&h) - expected_volume(60.0)).abs() < 0.03);
}

#[test]
fn legacy_reversed_axis_symmetric_interval_is_shown_and_preserved_exactly() {
    let mut h = fixture(
        Harness::new(),
        json!({"axis":{"origin":[0,0,0],"dir":[0,-2,0]},"direction":"symmetric","angle":"120 deg","convention":"legacy_axis_start"}),
    );
    // Exercise an actual older design: no convention marker was stored by version 10.
    let mut saved: Value = serde_json::from_str(&h.app.session.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/10");
    for feature in saved["features"].as_array_mut().unwrap() {
        feature.as_object_mut().unwrap().remove("convention");
    }
    let path = h.dir.join("legacy-revolve.solidcraft");
    std::fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    let FeatureKind::Revolve { convention, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert_eq!(*convention, solidcraft_engine::doc::RevolveConvention::LegacyAxisStart);
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    let before = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    assert!(before.min.x < -14.9 && before.max.x < 7.6 && before.min.z > -1e-6 && before.max.z > 14.9);
    open(&mut h);
    handle_at(&mut h, "revolve", at_angle(180.0));
    handle_at(&mut h, "revolve2", at_angle(60.0));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), before);
    open(&mut h);
    h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(135.0)}]})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(angle(&h), "90 deg");
    let after = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    assert!((after.min.x + 15.0 / 2.0f64.sqrt()).abs() < 0.03 && (after.max.x - 15.0 / 2.0f64.sqrt()).abs() < 0.03);
    assert!(after.min.z > 7.0 && after.max.z > 14.9);
    assert!((volume(&h) - expected_volume(90.0)).abs() < 0.1);
}

#[test]
fn canonical_symmetric_ring_preview_drag_and_reopen_match_material() {
    for axis in [json!("Y"), json!({"origin":[0,0,0],"dir":[0,-2,0]})] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[4,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app
            .run("solid.revolve", json!({"sketch":"Profile","axis":axis,"angle":"90 deg","direction":"symmetric","name":"Turn","body_name":"Main"}))
            .unwrap();
        let before = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
        let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
        open(&mut h);
        let at = |degrees: f64| {
            let a = degrees.to_radians();
            json!([3.0 * a.det_cos(), 5.0, 3.0 * a.det_sin()])
        };
        handle_at(&mut h, "revolve", at(45.0));
        handle_at(&mut h, "revolve2", at(-45.0));
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let preview = h.app.session.preview_world(&commands).unwrap();
        let body = &preview.after.body("Main").unwrap().body;
        assert_eq!(body.classify_point(cad_values::Vec3::new(3.0, 5.0, 0.0)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
        assert_eq!(body.classify_point(cad_values::Vec3::new(0.0, 5.0, 3.0)).unwrap(), solidcraft_engine::kernel::PointClass::Outside);
        let bounds = preview.after.body("Main").unwrap().mesh().bounds();
        assert!((bounds.min.x - 2.0f64.sqrt()).abs() < 0.02 && (bounds.max.x - 4.0).abs() < 0.02, "{bounds:?}");
        assert!((bounds.min.z + 2.0 * 2.0f64.sqrt()).abs() < 0.02 && (bounds.max.z - 2.0 * 2.0f64.sqrt()).abs() < 0.02);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), before);
        open(&mut h);
        h.step(&json!({"drag":[{"handle":"revolve2"},{"world":at(-30.0)}]})).unwrap();
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(angle(&h), "60 deg");
        assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
        assert!((volume(&h) - 60.0 * std::f64::consts::FRAC_PI_3).abs() < 0.03);
        let path = h.dir.join("canonical-revolve.solidcraft");
        h.app.run("file.save", json!({"path":path})).unwrap();
        h.app.run("doc.open", json!({"path":path})).unwrap();
        open(&mut h);
        handle_at(&mut h, "revolve", at(30.0));
        handle_at(&mut h, "revolve2", at(-30.0));
        let FeatureKind::Revolve { convention, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
        assert_eq!(*convention, solidcraft_engine::doc::RevolveConvention::SketchNormal);
        h.step(&json!({"widget":"Cancel"})).unwrap();
    }
}

#[test]
fn reversed_axis_to_object_canvas_sweep_and_preview_follow_the_quarter_target() {
    let mut h = fixture(Harness::new(), json!({"axis":{"origin":[0,0,0],"dir":[0,-2,0]},"to":[0,2,12],"angle":"45 deg"}));
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
    let before = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    let p = 12.5 / 2.0f64.sqrt();
    open(&mut h);
    assert!(h.widget("Sweep 90.0°").is_some());
    assert!(crate::scenario::handle_at("revolve").is_none());
    assert!(crate::scenario::handle_at("revolve2").is_none());
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let preview = h.app.session.preview_world(&commands).unwrap();
    let result = preview.after.body("Main").unwrap();
    assert_eq!(result.mesh().bounds(), before);
    assert_eq!(result.body.classify_point(cad_values::Vec3::new(p, 2.5, p)).unwrap(), solidcraft_engine::kernel::PointClass::Inside);
    for (x, z) in [(-p, p), (-p, -p), (p, -p)] {
        assert_eq!(result.body.classify_point(cad_values::Vec3::new(x, 2.5, z)).unwrap(), solidcraft_engine::kernel::PointClass::Outside);
    }
    assert!((kernel::measure(&result.body).unwrap().volume - expected_volume(90.0)).abs() < 0.03);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
    let path = h.dir.join("reversed-to-object.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    open(&mut h);
    assert!(h.widget("Sweep 90.0°").is_some());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), before);
}

#[test]
fn angle_step_arrows_move_a_revolve_angle() {
    let mut h = fixture(Harness::new(), json!({}));
    open(&mut h);
    let shown = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        crate::dialogs::Kind::Revolve { angle, .. } => angle.clone(),
        other => panic!("revolve: {other:?}"),
    };
    assert_eq!(shown(&h), "90 deg");
    h.step(&json!({"click":{"handle":"dialog:Angle up"}})).unwrap();
    assert_eq!(shown(&h), "100 deg");
    h.step(&json!({"click":{"handle":"dialog:Angle down"}})).unwrap();
    assert_eq!(shown(&h), "90 deg");
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"360 deg"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Angle up"}})).unwrap();
    assert_eq!(shown(&h), "360 deg", "the up arrow stops at 360 deg");
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"359,5 deg"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Angle up"}})).unwrap();
    assert_eq!(shown(&h), "359,5 deg", "the up arrow stops past 360 deg written with a decimal comma");
    h.step(&json!({"click":{"handle":"dialog:Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"6.2 rad"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Angle up"}})).unwrap();
    assert_eq!(shown(&h), "6.2 rad", "the up arrow stops past 360 deg written in radians");
}

/// Turn's To Object as the edit window opens it, with the reference under `hit` clicked as the
/// view clicks it: the dialog's candidate, then its pick. The pick it holds, and the `to` OK
/// sends.
fn revolve_to(h: &mut Harness, hit: crate::viewport::Hit) -> (Option<solidcraft_engine::Sel>, Value) {
    open(h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:To Object"}})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    d.active = d.inputs.iter().position(|input| input.label == "To Object").unwrap();
    if let Some(sel) = d.candidate(&h.app.session, &hit) {
        d.pick(&h.app.session, sel);
    }
    let picked = d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()).cloned();
    // An edit sends the command's parameters inside `timeline.redefine`.
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let to = commands[0].1["params"]["to"].clone();
    h.app.dialog = Some(d);
    h.frames(4);
    (picked, to)
}

/// Type: Length (#8785): the point picked moves the typed length along its arc. The handle drags
/// that length, and Edit Feature shows both again.
#[test]
fn length_turns_a_picked_point_along_its_arc_and_edit_shows_it_again() {
    let mut h = fixture(Harness::new(), json!({}));
    let sketch = h.app.session.doc.find_feature("Profile").unwrap().id;
    // The rectangle's corner at x = 10, y = 0.
    let id = {
        let state = h.app.session.world_state().unwrap();
        let solved = state.sketch(sketch).unwrap();
        solved.sketch.points.iter().find(|p| (p.pos.x - 10.0).abs() < 1e-9 && p.pos.y.abs() < 1e-9).unwrap().id.clone()
    };
    let point = solidcraft_engine::Sel::ExternalSketchPoint { sketch, id: id.clone() };
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:Length"}})).unwrap();
    let label = crate::dialogs::REVOLVE_LENGTH_POINT;
    let no_point = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert_eq!(no_point, crate::tr!("ui.revolve_length_point_needed"));
    let mut d = h.app.dialog.take().unwrap();
    assert_eq!(d.inputs[d.active].label, label, "the point is picked next");
    let hit = crate::viewport::Hit::SketchPoint { sketch, id: id.clone(), at: cad_values::Vec2::new(10.0, 0.0) };
    let sel = d.candidate(&h.app.session, &hit).expect("a sketch point is taken");
    assert_eq!(sel, point);
    d.pick(&h.app.session, sel);
    let crate::dialogs::Kind::Revolve { length, .. } = &mut d.kind else { panic!("revolve") };
    // A quarter of the circle of radius 10 mm.
    *length = "5 mm * PI".into();
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    let params = &commands[0].1["params"];
    assert_eq!(params["length_at"], json!({"sketch": sketch, "point": id}));
    assert!(params.get("angle").is_none(), "{params}");
    h.app.dialog = Some(d);
    h.frames(4);
    handle_at(&mut h, "revolve", at_angle(90.0));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!((volume(&h) - expected_volume(90.0)).abs() < 1e-6, "{}", volume(&h));

    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == label).and_then(|i| i.items.first()), Some(&point));
    h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(60.0)}]})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    // The length is written to the hundredth of a millimetre, a turn of 0.03 degrees.
    assert!((volume(&h) - expected_volume(60.0)).abs() < expected_volume(0.1), "{}", volume(&h));
    let FeatureKind::Revolve { length: Some(length), .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("by length") };
    assert!(length.starts_with("10.47"), "{length}");
}

/// A Length revolve measured at `point`, with its length set to `length`.
fn length_at(h: &mut Harness, point: solidcraft_engine::Sel, by: &str) {
    open(h);
    h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Type:Length"}})).unwrap();
    let mut d = h.app.dialog.take().unwrap();
    d.pick(&h.app.session, point);
    let crate::dialogs::Kind::Revolve { length, .. } = &mut d.kind else { panic!("revolve") };
    *length = by.into();
    h.app.dialog = Some(d);
    h.frames(4);
}

/// Type: Length measured at a construction point (#8785), picked by its feature or by its name.
#[test]
fn length_is_measured_at_a_construction_point() {
    for by_name in [false, true] {
        let mut h = fixture(Harness::new(), json!({}));
        h.app.run("construct.point.vertex", json!({"point": {"point": [20, 0, 0]}, "name": "Gauge"})).unwrap();
        h.app.run("timeline.reorder", json!({"feature": "Gauge", "before": "Turn"})).unwrap();
        let id = h.app.session.doc.find_feature("Gauge").unwrap().id;
        let point = solidcraft_engine::Sel::ConstructionPoint { name: "Gauge".into(), feature: (!by_name).then_some(id) };
        // A quarter of the circle of radius 20 mm.
        length_at(&mut h, point, "10 mm * PI");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{by_name}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let FeatureKind::Revolve { length_at: Some(at), .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("by length") };
        assert_eq!(serde_json::to_value(at).unwrap()["feature"], json!(id), "{by_name}");
        assert!((volume(&h) - expected_volume(90.0)).abs() < 1e-6, "{by_name}: {}", volume(&h));
    }
}

/// Dragged to the whole circle, the length stays within it (#8785): at a radius of 15 mm the
/// circle is 94.2478 mm long, and 94.25 mm would be refused. The handle is still there after it.
#[test]
fn a_length_dragged_to_the_whole_circle_stays_within_it() {
    for sign in [1.0, -1.0] {
        let mut h = fixture(Harness::new(), json!({}));
        h.app.run("construct.point.vertex", json!({"point": {"point": [15, 0, 0]}, "name": "Gauge"})).unwrap();
        h.app.run("timeline.reorder", json!({"feature": "Gauge", "before": "Turn"})).unwrap();
        let id = h.app.session.doc.find_feature("Gauge").unwrap().id;
        let point = solidcraft_engine::Sel::ConstructionPoint { name: "Gauge".into(), feature: Some(id) };
        length_at(&mut h, point, &format!("{} mm", sign * 60.0));
        h.step(&json!({"drag":[{"handle":"revolve"},{"world":at_angle(sign * 359.9)}]})).unwrap();
        let crate::dialogs::Kind::Revolve { length, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("revolve") };
        let written = length.clone();
        assert!(written.trim_start_matches('-').starts_with("94.2477796"), "{sign}: {written}");
        h.frames(4);
        handle_at(&mut h, "revolve", at_angle(0.0));
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{sign}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        assert!((volume(&h) - expected_volume(360.0)).abs() < 1e-3, "{sign}: {}", volume(&h));
    }
}

/// To Object takes a plane through the axis (#8527): YZ holds Y, and the profile on XY meets its
/// half a quarter turn round, either way. Edit Feature shows the plane again.
#[test]
fn to_object_takes_a_plane_through_the_axis_and_edit_shows_it_again() {
    let mut h = fixture(Harness::new(), json!({}));
    let plane = solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None };
    let (picked, to) =
        revolve_to(&mut h, crate::viewport::Hit::Plane { name: "YZ".into(), point: cad_values::Vec3::new(0.0, 2.0, 12.0), feature: None });
    assert_eq!(picked.as_ref(), Some(&plane));
    assert_eq!(to, json!({"plane": "YZ"}));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!((volume(&h) - expected_volume(90.0)).abs() < 1e-6, "{}", volume(&h));
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()), Some(&plane));
}

/// To Object takes a construction point (#8527): the revolve turns to it, as to a picked point.
#[test]
fn to_object_takes_a_construction_point() {
    let mut h = Harness::new();
    h.app.run("construct.point.vertex", json!({"point": {"point": [0, 2, 12]}, "name": "Stop"})).unwrap();
    let mut h = fixture(h, json!({}));
    let stop = h.app.session.doc.find_feature("Stop").unwrap().id;
    let point = solidcraft_engine::Sel::ConstructionPoint { name: "Stop".into(), feature: Some(stop) };
    let (picked, to) = revolve_to(&mut h, crate::viewport::Hit::ConstructionPoint { name: "Stop".into(), feature: Some(stop) });
    assert_eq!(picked.as_ref(), Some(&point));
    assert_eq!(to, json!({"construct_point": stop.to_string()}));
    // The window shows the sweep to the point, as to a picked point.
    assert!(h.widget("Sweep 90.0°").is_some());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!((volume(&h) - expected_volume(90.0)).abs() < 1e-6, "{}", volume(&h));
    // Edit Feature shows the point again, kept by its id (#28953), as for Extrude.
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()), Some(&point));
}

/// To Object takes a part's origin plane, as the view names it (`o:<ids>/origin/YZ`) (#8527): a
/// part moved along the axis keeps its YZ through the axis, and Edit Feature shows the plane again.
#[test]
fn to_object_takes_a_parts_origin_plane_and_edit_shows_it_again() {
    let mut h = fixture(Harness::new(), json!({}));
    let created = h.app.run("component.create", json!({"name": "Gauge", "grounded": false})).unwrap();
    let occurrence = created["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [0, 8, 0]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.frames(4);
    let key = solidcraft_engine::origins::key(&[occurrence], "YZ");
    let plane = solidcraft_engine::Sel::Plane { name: key.clone(), feature: None };
    let (picked, to) =
        revolve_to(&mut h, crate::viewport::Hit::Plane { name: key.clone(), point: cad_values::Vec3::new(0.0, 2.0, 12.0), feature: None });
    assert_eq!(picked.as_ref(), Some(&plane));
    assert_eq!(to, json!({"plane": key}));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert!((volume(&h) - expected_volume(90.0)).abs() < 1e-6, "{}", volume(&h));
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()), Some(&plane));
}

/// Turn's To Object reference as stored.
fn stored_to_ref(h: &Harness) -> Option<solidcraft_engine::doc::ObjectRef> {
    let FeatureKind::Revolve { to_ref, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    to_ref.clone()
}

/// A Revolve whose To Object is `to`, over a box with its -z face on z=8 at `corner` (if any):
/// Edit Feature with the To Object untouched sends the `to` that keeps the stored reference
/// (`sent` says it, from the stored reference when `None`), and OK leaves the reference and the
/// volume as they were. The angle is dormant under To Object; changing it makes OK redefine.
fn edit_keeps_to_object(corner: Option<[i32; 3]>, to: Value, sent: Option<Value>) {
    let mut h = Harness::new();
    if let Some(corner) = corner {
        h.app.run("solid.box", json!({"length":40,"width":40,"height":8,"corner":corner,"body_name":"Stop"})).unwrap();
    }
    let mut h = fixture(h, json!({ "to": to }));
    // A form the schema refuses is a refusal for a control or MCP client too.
    h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    let before = stored_to_ref(&h);
    assert!(before.is_some(), "{to}: the reference is stored");
    let volume_before = volume(&h);
    open(&mut h);
    if let Some(crate::dialogs::Kind::Revolve { angle, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *angle = "45 deg".into();
    }
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let FeatureKind::Revolve { to: Some(at), .. } = h.app.session.doc.find_feature("Turn").unwrap().kind.clone() else { panic!("revolve") };
    match sent {
        Some(want) => assert_eq!(commands[0].1["params"]["to"], want, "{to}: OK sends the face"),
        // Any other reference is sent as its point: the redefine puts the stored reference back.
        None => {
            let sent: Vec<f64> = serde_json::from_value(commands[0].1["params"]["to"].clone()).expect("a point");
            let at = [at.0.x, at.0.y, at.0.z];
            assert!(sent.iter().zip(at).all(|(a, b)| (a - b).abs() < 1e-9), "{to}: OK sends the stored point: {sent:?} {at:?}");
        }
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{to}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
    assert_eq!(stored_to_ref(&h), before, "{to}: an unchanged OK keeps the reference");
    assert!((volume(&h) - volume_before).abs() < 1e-6, "{to}: {} != {volume_before}", volume(&h));
}

/// A Revolve that ends in a planar face's plane (`to: {face: [..]}`) keeps that face when Edit
/// Feature is opened and OK is pressed unchanged: it is not turned into "turn to that point".
#[test]
fn edit_feature_ok_keeps_a_revolves_face_to_object() {
    edit_keeps_to_object(Some([-20, -20, 8]), json!({"face": [12, 2, 8]}), Some(json!({"face": [12.0, 2.0, 8.0]})));
}

/// A fixed plane from a face (its origin is not on the face), a script plane over a face and one
/// with an expression keep their kind: none is refused or re-attached to the face.
#[test]
fn edit_feature_ok_keeps_a_revolves_fixed_and_script_plane_to_object() {
    edit_keeps_to_object(Some([5, -20, 8]), json!({"face": [12, 2, 8], "fixed": true}), None);
    edit_keeps_to_object(Some([-20, -20, 8]), json!({"face": [12, 2, 8], "fixed": true}), None);
    edit_keeps_to_object(Some([5, -20, 8]), json!({"plane": {"origin": [0, 0, 8], "normal": [0, 0, 1]}}), None);
    edit_keeps_to_object(Some([-20, -20, 8]), json!({"plane": {"origin": [0, 0, 8], "normal": [0, 0, 1]}}), None);
    edit_keeps_to_object(None, json!({"plane": {"origin": [0, 0, "8 mm"], "normal": [0, 0, 1]}}), None);
    // Offset and At Angle planes, saved as such.
    let offset = json!({"type": "plane", "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "8 mm"}});
    edit_keeps_to_object(None, offset.clone(), None);
    let at_angle = json!({"type": "plane", "plane": {"type": "at_angle", "base": offset["plane"], "axis_origin": [0, 0, 8], "axis_dir": [1, 0, 0], "angle": "5 deg"}});
    edit_keeps_to_object(None, at_angle, None);
    // A plane through a point.
    use solidcraft_engine::doc::{PlaneRef, construct::GeoRef};
    let through = PlaneRef::ThroughPoint {
        base: Box::new(PlaneRef::Origin { name: "XY".into() }),
        point: Box::new(GeoRef::Point { p: cad_values::Vec3::new(30.0, 30.0, 8.0) }),
    };
    edit_keeps_to_object(None, json!({"type": "plane", "plane": serde_json::to_value(through).unwrap()}), None);
}

/// A Placed plane To Object in a moved component, and one whose construction plane was deleted:
/// the reference survives Edit Feature with the To Object untouched (a moved component's frame
/// is not applied twice), and a reference that no longer resolves still lets OK succeed.
#[test]
fn edit_feature_ok_keeps_a_revolves_placed_plane_in_a_moved_component() {
    for (translate, turn) in [(json!([0, 0, 2]), None), (json!([100, 0, 20]), Some(17.0))] {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "H", "expression": "8 mm"})).unwrap();
        let created = h.app.run("component.create", json!({"name": "Owner", "grounded": false})).unwrap();
        let occurrence = created["occurrence"].as_u64().unwrap();
        let mut h = fixture(h, json!({"to": {"plane": {"origin": [0, 0, "H"], "normal": [0, 0, 1]}}}));
        h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        let mut moved = json!({"occurrence": occurrence, "translate": translate});
        if let Some(degrees) = turn {
            moved["axis"] = json!([0, 0, 1]);
            moved["angle"] = json!(format!("{degrees} deg"));
        }
        h.app.run("occurrence.move", moved).unwrap();
        h.frames(4);
        let feature = |h: &Harness| h.app.session.doc.find_feature("Turn").unwrap().kind.clone();
        let before = feature(&h);
        let volume_before = volume(&h);
        open(&mut h);
        if let Some(crate::dialogs::Kind::Revolve { angle, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *angle = "45 deg".into();
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{translate}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let (FeatureKind::Revolve { to, to_ref, .. }, FeatureKind::Revolve { to: to0, to_ref: ref0, .. }) = (feature(&h), before) else {
            panic!("revolve")
        };
        assert_eq!((to, to_ref), (to0, ref0), "{translate}: the reference is kept as it was stored");
        assert!((volume(&h) - volume_before).abs() < 1e-6, "{translate}: {} != {volume_before}", volume(&h));
    }
}

#[test]
fn edit_feature_ok_sends_the_point_of_a_deleted_construction_plane_to_object() {
    let mut h = Harness::new();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 8, "name": "Stop"})).unwrap();
    let mut h = fixture(h, json!({"to": "Stop"}));
    h.app.run("timeline.delete", json!({"feature":"Stop"})).unwrap();
    h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
    assert!(h.app.session.doc.find_feature("Turn").is_some(), "the revolve stays");
    h.frames(4);
    open(&mut h);
    if let Some(crate::dialogs::Kind::Revolve { angle, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *angle = "45 deg".into();
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let FeatureKind::Revolve { to, to_ref, angle, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert!(to_ref.is_none() && to.is_some_and(|p| (p.0.z - 8.0).abs() < 1e-6), "the shown point stays: {to:?} {to_ref:?}");
    assert_eq!(format!("{angle:?}"), r#"Expr("45 deg")"#);
}
