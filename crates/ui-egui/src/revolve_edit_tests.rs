use crate::dialogs::{Dialog, Kind, apply_commands};
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{AxisRef, FeatureKind};
use solidcraft_engine::geom::prelude::*;

fn make(h: Harness, axis: Value) -> Harness {
    make_params(h, axis, json!({}))
}
fn make_params(mut h: Harness, axis: Value, extra: Value) -> Harness {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[15,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut params = json!({"sketch":"Profile","axis":axis,"angle":"90 deg","operation":"new","name":"Turn","body_name":"Main"});
    params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    h.app.run("solid.revolve", params).unwrap();
    h.frames(4);
    h
}

#[test]
fn changing_only_the_revolve_angle_keeps_the_boundary_recovered_after_a_spline_cut() {
    check_angle_edit_after_spline_cut(false);
}

#[test]
fn changing_the_revolve_angle_keeps_a_recovered_boundary_in_a_mixed_pick() {
    check_angle_edit_after_spline_cut(true);
}

fn check_angle_edit_after_spline_cut(mixed: bool) {
    use solidcraft_engine::doc::{Document, ProfileSel};

    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap()["sketch"].as_u64().unwrap();
    for points in [[[0., 0.], [0.24, 0.48], [0.9, 0.02], [2., 0.]], [[2., 0.], [0.9, 0.018], [0.18, 0.36], [0., 0.]]] {
        h.app.run("sketch.spline.control_point", json!({"points":points})).unwrap();
    }
    h.app.run("sketch.line", json!({"points":[[2,0],[1,3],[0,0]]})).unwrap();
    let mut picks = vec![json!({"point":[1,0.7]})];
    if mixed {
        h.app.run("sketch.circle.center", json!({"center":[4,0.7],"radius":0.1})).unwrap();
        picks.push(json!({"curves":["c1"]}));
    }
    h.app.run("sketch.finish", json!({})).unwrap();
    let params = json!({
        "sketch":"S", "axis":{"origin":[-5,0,0],"dir":[0,1,0]}, "angle":"90 deg",
        "operation":"new", "profiles":picks, "name":"Turn"
    });
    h.app.run("solid.revolve", params).unwrap();
    let turn = h.app.session.doc.find_feature("Turn").unwrap();
    let FeatureKind::Revolve { profiles, .. } = &turn.kind else { panic!("revolve") };
    let saved = profiles.clone();
    assert_eq!(matches!(saved, ProfileSel::Mixed { .. }), mixed);

    // The closing line now cuts the first spline near its end. The same region
    // needs only part of that spline, but the saved boundary still excludes holes.
    h.app.run("sketch.edit", json!({"sketch":"S"})).unwrap();
    h.app.run("sketch.move_point", json!({"point":"l1.end","to":[1,1.8]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(sketch).unwrap();
    assert!(solidcraft_engine::doc::profile_selection_indices(ss, &saved).is_err());
    let (indices, notes) = solidcraft_engine::doc::profile_selection_indices_lenient(ss, &saved).unwrap();
    assert_eq!(indices.len(), picks.len());
    assert!(!notes.is_empty());
    open(&mut h);
    // A deliberate pick of the same regions still requests a new capture.
    let mut explicit = h.app.dialog.clone().unwrap();
    assert_eq!(explicit.inputs[0].items.len(), picks.len());
    let pick = explicit.inputs[0].items[0].clone();
    explicit.active = 0;
    explicit.pick(&h.app.session, pick.clone());
    explicit.pick(&h.app.session, pick);
    assert_eq!(explicit.inputs[0].items.len(), picks.len());
    assert!(apply_commands(&h.app, &explicit).unwrap()[0].1["params"]["profiles"].is_array());

    let d = h.app.dialog.as_mut().unwrap();
    let Kind::Revolve { angle, .. } = &mut d.kind else { panic!("revolve") };
    *angle = "120 deg".into();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());

    let mut reopened = solidcraft_engine::Session::new(Document::from_json(&h.app.session.doc.to_json()).unwrap());
    let turn = reopened.doc.find_feature("Turn").unwrap();
    let FeatureKind::Revolve { profiles, angle, .. } = &turn.kind else { panic!("revolve") };
    assert_eq!(angle.as_str(), "120 deg");
    assert_eq!(profiles, &saved);
    let id = turn.id;
    assert!(reopened.model.result(id).unwrap().error.is_none());
    reopened.doc_mut().sketch_mut(sketch).unwrap().add_circle(cad_values::Vec2::new(1., 0.7), 0.05, None, None).unwrap();
    reopened.refresh();
    assert!(reopened.model.result(id).unwrap().error.as_deref().is_some_and(|e| e.contains("complete source profile")));
}

#[test]
fn unchanged_all_profiles_retains_future_geometry_but_reselection_is_explicit() {
    for reselect in [false, true] {
        let mut h = make(Harness::new(), json!("Y"));
        open(&mut h);
        if reselect {
            let selection = h.app.dialog.as_ref().unwrap().inputs[0].items[0].clone();
            let mut dialog = h.app.dialog.take().unwrap();
            dialog.active = 0;
            dialog.pick(&h.app.session, selection.clone());
            dialog.pick(&h.app.session, selection);
            h.app.dialog = Some(dialog);
            h.frames(4);
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        let FeatureKind::Revolve { profiles, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
        assert_eq!(matches!(profiles, solidcraft_engine::doc::ProfileSel::All), !reselect);
        h.app.run("sketch.edit", json!({"sketch":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[25,5]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let volume: f64 = state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
        let expected = if reselect { 490.873852 } else { 1374.446786 };
        assert!((volume - expected).abs() < 0.3, "{volume} != {expected}");
    }
}

#[test]
fn to_object_noop_preserves_cut_targets_and_untargeted_body() {
    let mut h = Harness::new();
    for name in ["A", "B"] {
        h.app.run("solid.box", json!({"length":20,"width":5,"height":20,"corner":[0,0,0],"body_name":name})).unwrap();
    }
    let mut h = make_params(h, json!("Y"), json!({"to":[0,2,12],"angle":"45 deg","operation":"cut","targets":["A"]}));
    let state = h.app.session.world_state().unwrap();
    // A quarter annulus separates the stock into inner and outer solids. Both are
    // results of cutting A; checking only the first named solid loses material.
    let cut_volume = |state: &solidcraft_engine::doc::ModelState| -> f64 {
        state.bodies.iter().filter(|b| b.name != "B").map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum()
    };
    let before_a = cut_volume(&state);
    let removed = 0.5 * (15.0f64.det_powi(2) - 10.0f64.det_powi(2)) * 5.0 * std::f64::consts::FRAC_PI_2;
    assert!((before_a - (2000.0 - removed)).abs() < 0.2, "cut results {:?}: {before_a}", state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
    let in_cut_stock =
        |p| state.bodies.iter().filter(|b| b.name != "B").any(|b| b.body.classify_point(p).unwrap() == solidcraft_engine::kernel::PointClass::Inside);
    assert!(in_cut_stock(cad_values::Vec3::new(2.0, 2.0, 2.0)));
    assert!(in_cut_stock(cad_values::Vec3::new(18.0, 2.0, 18.0)));
    assert!(!in_cut_stock(cad_values::Vec3::new(9.0, 2.0, 9.0)));
    assert_eq!(
        state.body("B").unwrap().body.classify_point(cad_values::Vec3::new(9.0, 2.0, 9.0)).unwrap(),
        solidcraft_engine::kernel::PointClass::Inside
    );
    let before_bounds: Vec<_> = state.bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect();
    let undo = h.app.session.undo.len();
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    let state = h.app.session.world_state().unwrap();
    assert!((solidcraft_engine::doc::kernel::measure(&state.body("B").unwrap().body).unwrap().volume - 2000.0).abs() < 1e-7);
    assert!((cut_volume(&state) - before_a).abs() < 1e-7);
    assert_eq!(state.bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect::<Vec<_>>(), before_bounds);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let FeatureKind::Revolve { targets, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    assert_eq!(targets, &["A"]);
}

#[test]
fn to_object_noop_retains_dormant_secondary_angle_and_downstream_dimension() {
    let mut h = make_params(Harness::new(), json!("Y"), json!({"to":[0,2,12],"angle":"45 deg","angle2":"30 deg","direction":"symmetric"}));
    h.app.run("solid.box", json!({"length":2,"width":2,"height":"(d2 / (1 rad)) * 1 mm","corner":[30,0,0],"body_name":"Dependent"})).unwrap();
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
    assert!((h.app.session.world_state().unwrap().body("Dependent").unwrap().mesh().bounds().max.z - std::f64::consts::PI / 6.0).abs() < 1e-8);
}

#[test]
fn rotated_owner_to_point_remains_exact_on_noop_edit() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
    let mut h = make_params(h, json!({"origin":[0,0,0],"dir":[0,2,0]}), json!({"to":[0,2,12],"angle":"45 deg"}));
    h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[100,0,20],"axis":[0,0,1],"angle":"17 deg"})).unwrap();
    h.app.run("component.create", json!({"name":"Other","parent":0})).unwrap();
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), bounds);
}

#[test]
fn second_active_occurrence_noop_preserves_definition_axis_target_and_instances() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner"})).unwrap();
    let mut h = make_params(h, json!({"origin":[0,0,0],"dir":[0,2,0]}), json!({"to":[0,2,12],"angle":"45 deg"}));
    let second = h.app.run("occurrence.copy", json!({"component":owner["component"],"translate":[100,0,20]})).unwrap()["occurrence"].clone();
    h.app.run("occurrence.move", json!({"occurrence":second,"axis":[0,0,1],"angle":"17 deg"})).unwrap();
    h.app.run("component.activate", json!({"component":owner["component"],"occurrence":second,"path":[second]})).unwrap();
    let original = serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap();
    let frame = h.app.session.active_component_frame();
    let expected_origin = solidcraft_engine::doc::apply_point(&frame, cad_values::Vec3::ZERO);
    let before: Vec<_> = h.app.session.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect();
    open(&mut h);
    let (origin, _) = crate::canvas::revolve_axis(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!((origin - expected_origin).len() < 1e-8);
    assert!(origin.len() > 50.0, "fixture must distinguish first and second placements");
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let preview = h.app.session.preview_world(&commands).unwrap();
    let placed = preview.after.bodies.iter().find(|body| body.mesh().bounds().center().x > 50.0).unwrap();
    assert!(placed.mesh().triangles.len() > 10);
    assert_eq!(placed.mesh().bounds(), before.iter().find(|(_, bounds)| bounds.center().x > 50.0).unwrap().1);
    assert_eq!(crate::scenario::count_of("dialog:selection:Axis:filled"), Some(1.0), "the stored custom axis stays selected");
    // In the floating shell the read-only Sweep badge overlaps OK at this placement.
    // It must not intercept the dialog's click or leave the timeline rolled back.
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "OK must apply even underneath the Sweep badge");
    assert_eq!(serde_json::to_value(&h.app.session.doc.find_feature("Turn").unwrap().kind).unwrap(), original);
    let after: Vec<_> = h.app.session.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect();
    assert_eq!(after, before);
    assert_eq!(h.app.session.active_occurrence_path.as_ref(), Some(&vec![second.as_u64().unwrap()]));
}
fn axis(h: &Harness) -> Value {
    let FeatureKind::Revolve { axis, .. } = &h.app.session.doc.find_feature("Turn").unwrap().kind else { panic!("revolve") };
    serde_json::to_value(axis).unwrap()
}
fn open(h: &mut Harness) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Turn"}})).unwrap();
    h.frames(8);
}

#[test]
fn actual_noop_editor_retains_all_revolve_axis_kinds_and_analytic_volume() {
    for axis_value in [json!("Y"), json!("y"), json!("l4"), json!({"origin":[0,0,0],"dir":[0,2,0]})] {
        let mut h = make(Harness::new(), axis_value.clone());
        let original = axis(&h);
        let names = h.app.session.doc.find_feature("Turn").unwrap().param_names.clone();
        let state = h.app.session.world_state().unwrap();
        let body = state.body("Main").unwrap();
        let bounds = body.mesh().bounds();
        let radii = if axis_value == json!("l4") { 25.0 } else { 225.0 - 100.0 };
        let expected = 0.5 * radii * 5.0 * std::f64::consts::FRAC_PI_2;
        let volume = solidcraft_engine::doc::kernel::measure(&body.body).unwrap().volume;
        assert!((volume - expected).abs() < 0.03, "{axis_value}: {volume}");
        open(&mut h);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let preview = h.app.session.preview(&commands).unwrap();
        assert_eq!(preview.after.body("Main").unwrap().mesh().bounds(), bounds);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{axis_value}: {:?}", h.app.session.log);
        assert_eq!(axis(&h), original);
        assert_eq!(h.app.session.doc.find_feature("Turn").unwrap().param_names, names);
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), bounds);
    }
}

#[test]
fn revolve_angle_edit_preserves_axis_downstream_binding_and_one_undo() {
    let mut h = make(Harness::new(), json!({"origin":[0,0,0],"dir":[0,2,0]}));
    h.app.run("solid.box", json!({"length":2,"width":2,"height":"(d1 / (1 rad)) * 1 mm","corner":[30,0,0],"body_name":"Dependent"})).unwrap();
    let original = axis(&h);
    let undo = h.app.session.undo.len();
    open(&mut h);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"180 deg"})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(axis(&h), original);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!((h.app.session.world_state().unwrap().body("Dependent").unwrap().mesh().bounds().max.z - std::f64::consts::PI).abs() < 1e-8);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(axis(&h), original);
    assert!((h.app.session.world_state().unwrap().body("Dependent").unwrap().mesh().bounds().max.z - std::f64::consts::FRAC_PI_2).abs() < 1e-8);
}

#[test]
fn rotated_owner_explicit_axis_is_lossless_with_another_component_active() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
    let mut h = make(h, json!({"origin":[0,0,0],"dir":[0,2,0]}));
    h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[100,0,20],"axis":[0,0,1],"angle":"17 deg"})).unwrap();
    h.app.run("component.create", json!({"name":"Other","parent":0})).unwrap();
    let active = h.app.session.active_component;
    let original = axis(&h);
    let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    open(&mut h);
    let (origin, direction) = crate::canvas::revolve_axis(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!((origin.x - 100.0).abs() < 1e-8 && (origin.z - 20.0).abs() < 1e-8);
    let angle = 17.0f64.to_radians();
    assert!((direction.x + angle.det_sin()).abs() < 1e-8 && (direction.y - angle.det_cos()).abs() < 1e-8);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(axis(&h), original);
    assert_eq!(h.app.session.active_component, active);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), bounds);
}

/// The design's Y axis picked for a revolve in a moved component: the handles, the command and the
/// body all turn about the world's Y (#37646).
#[test]
fn a_picked_world_axis_is_the_worlds_in_a_moved_component() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
    let mut h = make(h, json!("Y"));
    h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[-4,0,0]})).unwrap();
    open(&mut h);
    let mut dialog = h.app.dialog.take().unwrap();
    // The saved axis is the component's own Y, shown as the line it is; the world's is picked.
    assert!(dialog.inputs[1].items.is_empty(), "{:?}", dialog.inputs[1].items);
    dialog.active = 1;
    dialog.pick(&h.app.session, Sel::Axis { name: "Y".into(), feature: None });
    h.app.dialog = Some(dialog);
    h.frames(4);
    let (origin, direction) = crate::canvas::revolve_axis(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert!(origin.len() < 1e-9 && direction.dist(Vec3::Y) < 1e-9, "{origin:?} {direction:?}");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    // A quarter turn of the profile, now 6 to 11 mm from the world's Y and 5 mm high.
    let state = h.app.session.world_state().unwrap();
    let volume = solidcraft_engine::doc::kernel::measure(&state.body("Main").unwrap().body).unwrap().volume;
    let expected = std::f64::consts::FRAC_PI_4 * (121.0 - 36.0) * 5.0;
    assert!((volume - expected).abs() < 0.3, "{volume} != {expected}");
}

/// Edit Feature shows the design as it was at the revolve, OK runs on all of it. A component moved
/// and captured after the revolve stands in two places then: the axis stays the component's own,
/// left alone or picked again, and another one picked is the one that was shown (#37646).
#[test]
fn a_revolves_axis_stays_when_its_component_was_moved_and_captured_later() {
    let capture = |h: &mut Harness, by: [f64; 3]| {
        h.app.run("occurrence.move", json!({"occurrence":"Owner:1","translate":by,"axis":[0,0,1],"angle":"90 deg","capture":false})).unwrap();
        h.app.run("component.capture_position", json!({})).unwrap();
    };
    for command in ["solid.revolve", "surface.revolve"] {
        // Moved before the revolve as well, or not; and the axis picked, or left alone.
        for (before, pick) in [(false, None), (false, Some("Y")), (false, Some("X")), (true, None)] {
            let what = format!("{command}, moved before {before}, picked {pick:?}");
            let mut h = Harness::new();
            h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
            h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[10,2],"p1":[15,5]})).unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            if before {
                capture(&mut h, [30.0, 0.0, 0.0]);
            }
            let own = json!({"type":"world","axis":"Y"});
            let line = json!({"origin":[30,0,0],"dir":[-1,0,0]});
            let mut params = json!({"sketch":"Profile","profiles":[0],"axis":if before { line } else { json!("Y") },"angle":"90 deg","name":"Turn","body_name":"Main"});
            if command == "solid.revolve" {
                params["operation"] = json!("new");
            }
            h.app.run(command, params.clone()).unwrap();
            if before {
                // As a design saved before #37646 has it: by name in a moved component.
                params["axis"] = own.clone();
                h.app.run("timeline.redefine", json!({"feature":"Turn","command":command,"params":params})).unwrap();
            }
            let saved = |h: &Harness| match &h.app.session.doc.find_feature("Turn").unwrap().kind {
                FeatureKind::Revolve { axis, .. } | FeatureKind::SurfaceRevolve { axis, .. } => serde_json::to_value(axis).unwrap(),
                other => panic!("{other:?}"),
            };
            assert_eq!(saved(&h), own, "{what}: the premise");
            capture(&mut h, [0.0, 40.0, 0.0]);
            let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
            let was = bounds(&h);
            h.frames(4);
            open(&mut h);
            if let Some(name) = pick {
                let mut dialog = h.app.dialog.take().unwrap();
                dialog.active = 1;
                dialog.pick(&h.app.session, Sel::Axis { name: name.into(), feature: None });
                if dialog.inputs[1].items.is_empty() {
                    // Picking the one that was there took it off.
                    dialog.pick(&h.app.session, Sel::Axis { name: name.into(), feature: None });
                }
                h.app.dialog = Some(dialog);
                h.frames(4);
            }
            h.step(&json!({"widget":"OK"})).unwrap();
            assert!(h.app.dialog.is_none(), "{what}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
            assert_eq!(saved(&h), json!({"type":"world","axis":pick.unwrap_or("Y")}), "{what}");
            if pick != Some("X") {
                let now = bounds(&h);
                assert!(now.min.dist(was.min) < 1e-9 && now.max.dist(was.max) < 1e-9, "{what}: {was:?} -> {now:?}");
            }
        }
    }
}

/// A revolve about the design's Y in a component that was moved before it, moved and captured again
/// after it, or moved back: Edit Feature with OK turns about the line that was shown, with the axis
/// left alone or Y picked again (#37646).
#[test]
fn a_revolves_line_axis_stays_when_its_component_is_moved_again_and_captured() {
    let capture = |h: &mut Harness, by: [f64; 3], angle: &str| {
        h.app.run("occurrence.move", json!({"occurrence":"Owner:1","translate":by,"axis":[0,0,1],"angle":angle,"capture":false})).unwrap();
        h.app.run("component.capture_position", json!({})).unwrap();
    };
    let mut wrong = Vec::new();
    for command in ["solid.revolve", "surface.revolve"] {
        for back in [false, true] {
            for (pick, angle) in [(false, None), (false, Some("45 deg")), (true, None)] {
                let what = format!("{command}, moved back {back}, Y picked again {pick}, angle {angle:?}");
                let mut h = Harness::new();
                h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
                h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
                h.app.run("sketch.rectangle.two_point", json!({"p0":[10,2],"p1":[15,5]})).unwrap();
                h.app.run("sketch.finish", json!({})).unwrap();
                capture(&mut h, [30.0, 0.0, 0.0], "90 deg");
                let mut params = json!({"sketch":"Profile","profiles":[0],"axis":"Y","angle":"90 deg","name":"Turn","body_name":"Main"});
                if command == "solid.revolve" {
                    params["operation"] = json!("new");
                }
                h.app.run(command, params).unwrap();
                let turn = |h: &Harness| match &h.app.session.doc.find_feature("Turn").unwrap().kind {
                    FeatureKind::Revolve { axis, angle, .. } | FeatureKind::SurfaceRevolve { axis, angle, .. } => {
                        (serde_json::to_value(axis).unwrap(), angle.to_string())
                    }
                    other => panic!("{other:?}"),
                };
                let axis = turn(&h).0;
                assert!(axis.get("origin").is_some(), "{what}: the premise, a line: {axis}");
                if back {
                    capture(&mut h, [0.0, 30.0, 0.0], "-90 deg");
                    let owner = h.app.session.doc.find_feature("Turn").unwrap().component;
                    assert!(solidcraft_engine::doc::is_identity(&h.app.session.doc.component_transform(owner)), "{what}: the premise, moved back");
                } else {
                    capture(&mut h, [0.0, 40.0, 0.0], "90 deg");
                }
                let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
                let was = bounds(&h);
                h.frames(4);
                open(&mut h);
                let mut dialog = h.app.dialog.take().unwrap();
                if pick {
                    dialog.active = 1;
                    dialog.pick(&h.app.session, Sel::Axis { name: "Y".into(), feature: None });
                    assert_eq!(dialog.inputs[1].items.len(), 1, "{what}");
                }
                if let Some(angle) = angle {
                    match &mut dialog.kind {
                        Kind::Revolve { angle: typed, .. } | Kind::Surface(crate::dialogs_surface::Surf::Revolve { angle: typed, .. }) => {
                            *typed = angle.into();
                        }
                        other => panic!("{other:?}"),
                    }
                }
                h.app.dialog = Some(dialog);
                h.frames(4);
                h.step(&json!({"widget":"OK"})).unwrap();
                assert!(h.app.dialog.is_none(), "{what}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
                let (now, turned) = turn(&h);
                if angle.is_some() {
                    assert!(turned.starts_with("45"), "{what}: {turned}");
                }
                if !pick && now != axis {
                    wrong.push(format!("{what}: {axis} -> {now}"));
                }
                let after = bounds(&h);
                if angle.is_none() && (after.min.dist(was.min) > 1e-6 || after.max.dist(was.max) > 1e-6) {
                    wrong.push(format!("{what}: {was:?} -> {after:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The part is also moved by a parameter, for the whole history or in a step after the revolve, and
/// the parameter is changed while Edit Feature is open: OK leaves the revolve's axis as it was saved
/// (#37646).
#[test]
fn a_revolves_line_axis_stays_when_a_moves_parameter_changes_in_the_editor() {
    let mut wrong = Vec::new();
    for (command, step) in [("solid.revolve", false), ("solid.revolve", true), ("surface.revolve", false), ("surface.revolve", true)] {
        let what = format!("{command}, moved in a step {step}");
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name":"station","expression":"10 mm"})).unwrap();
        h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,2],"p1":[15,5]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":"Owner:1","translate":[20,0,0]})).unwrap();
        let mut params = json!({"sketch":"Profile","profiles":[0],"axis":"Y","angle":"90 deg","name":"Turn","body_name":"Main"});
        if command == "solid.revolve" {
            params["operation"] = json!("new");
        }
        h.app.run(command, params).unwrap();
        let axis = |h: &Harness| match &h.app.session.doc.find_feature("Turn").unwrap().kind {
            FeatureKind::Revolve { axis, .. } | FeatureKind::SurfaceRevolve { axis, .. } => serde_json::to_value(axis).unwrap(),
            other => panic!("{other:?}"),
        };
        let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
        let saved = axis(&h);
        assert!(saved.get("origin").is_some(), "{what}: the premise, a line: {saved}");
        h.app.run("occurrence.move", json!({"occurrence":"Owner:1","translate":["station",0,0],"capture":!step})).unwrap();
        if step {
            h.app.run("component.capture_position", json!({})).unwrap();
        }
        let was = bounds(&h);
        h.frames(4);
        open(&mut h);
        h.app.run("parameters.change", json!({"name":"station","expression":"30 mm"})).unwrap();
        h.frames(4);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{what}: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        if axis(&h) != saved {
            wrong.push(format!("{what}: {saved} -> {}", axis(&h)));
        }
        // The part goes 20 mm further with its parameter, and the revolve with it.
        let (now, further) = (bounds(&h), Vec3::new(20.0, 0.0, 0.0));
        if now.min.dist(was.min + further) > 1e-6 || now.max.dist(was.max + further) > 1e-6 {
            wrong.push(format!("{what}: {was:?} -> {now:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A revolve in the root of a sketch in a part that is moved and not captured: X picked in Edit
/// Feature gives what the command gives with X (#37646).
#[test]
fn a_root_revolves_picked_axis_is_the_worlds_while_its_sketchs_part_is_moved() {
    let made = || {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,2],"p1":[15,5]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        h.app.run("solid.revolve", turn_about("Y")).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":"Owner:1","translate":[0,20,0],"capture":false})).unwrap();
        assert!(!h.app.session.pending_moves.is_empty(), "the move is not captured");
        h
    };
    fn turn_about(axis: &str) -> serde_json::Value {
        json!({"sketch":"Profile","profiles":[0],"axis":axis,"angle":"90 deg","operation":"new","name":"Turn","body_name":"Main"})
    }
    let axis = |h: &Harness| match &h.app.session.doc.find_feature("Turn").unwrap().kind {
        FeatureKind::Revolve { axis, .. } => serde_json::to_value(axis).unwrap(),
        other => panic!("{other:?}"),
    };
    let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    let mut script = made();
    script.app.run("timeline.redefine", json!({"feature":"Turn","command":"solid.revolve","params":turn_about("X")})).unwrap();
    let mut h = made();
    h.frames(4);
    open(&mut h);
    let mut dialog = h.app.dialog.take().unwrap();
    dialog.active = 1;
    dialog.pick(&h.app.session, Sel::Axis { name: "X".into(), feature: None });
    assert_eq!(dialog.inputs[1].items, vec![Sel::Axis { name: "X".into(), feature: None }]);
    h.app.dialog = Some(dialog);
    h.frames(4);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
    let (window, command) = (bounds(&h), bounds(&script));
    assert_eq!(axis(&h), axis(&script));
    assert!(window.min.dist(command.min) < 1e-9 && window.max.dist(command.max) < 1e-9, "{window:?}, by command {command:?}");
}

#[test]
fn world_and_sketch_axis_handles_follow_authoring_occurrence() {
    for selected in [json!("Y"), json!("y")] {
        let mut h = Harness::new();
        let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
        let mut h = make(h, selected);
        h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[100,0,20],"axis":[0,0,1],"angle":"17 deg"})).unwrap();
        let original = axis(&h);
        open(&mut h);
        let (origin, direction) = crate::canvas::revolve_axis(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let angle = 17.0f64.to_radians();
        assert!((origin.x - 100.0).abs() < 1e-8 && (origin.z - 20.0).abs() < 1e-8);
        assert!((direction.x + angle.det_sin()).abs() < 1e-8 && (direction.y - angle.det_cos()).abs() < 1e-8);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(axis(&h), original);
    }
}

#[test]
fn sketch_axis_cancel_restores_original_document_and_history() {
    let mut h = make(Harness::new(), json!("y"));
    let original = serde_json::to_value(&*h.app.session.doc).unwrap();
    let undo = h.app.session.undo.len();
    open(&mut h);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"180 deg"})).unwrap();
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(matches!(&h.app.session.doc.find_feature("Turn").unwrap().kind,FeatureKind::Revolve{axis:AxisRef::SketchAxis{axis},..} if axis=="y"));
}

#[test]
fn only_the_active_selection_field_looks_active() {
    let mut h = make(Harness::new(), json!("Y"));
    open(&mut h);
    let t = solidcraft_theme::Tokens::get();
    let border = |h: &Harness, label: &str| {
        let field = crate::scenario::rect_of(&format!("dialog:field:{label}")).unwrap();
        h.shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect == field || r.rect == field.shrink(t.space_2) => Some(r.stroke.color),
                _ => None,
            })
            .unwrap()
    };
    let click = |h: &mut Harness, handle: &str| {
        let at = crate::scenario::rect_of(handle).map(|r| r.center()).or_else(|| crate::scenario::handle_at(handle)).unwrap();
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
        h.frames(2);
    };
    for label in ["Profile", "Axis"] {
        assert_eq!(crate::scenario::count_of(&format!("dialog:selection:{label}:filled")), Some(1.0), "{label} holds its item");
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
    assert_eq!((border(&h, "Profile") == t.form_primary, border(&h, "Axis") == t.form_primary), (true, false));
    click(&mut h, "dialog:field:Axis");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    assert_eq!((border(&h, "Profile") == t.form_primary, border(&h, "Axis") == t.form_primary), (false, true));
    let filled = border(&h, "Profile");
    click(&mut h, "dialog:Angle");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1, "picks still go to Axis while Angle is typed into");
    assert_ne!(border(&h, "Axis"), t.form_primary, "only the field with the keyboard looks active (#10066)");
    click(&mut h, "dialog:clear:Axis");
    click(&mut h, "dialog:field:Profile");
    assert_eq!(crate::scenario::count_of("dialog:selection:Axis:filled"), Some(0.0));
    assert_eq!((border(&h, "Profile"), border(&h, "Axis")), (t.form_primary, t.control_border));
    click(&mut h, "dialog:field:Axis");
    assert_eq!(border(&h, "Profile"), filled, "filled inactive");
    assert_ne!(filled, t.control_border, "filled inactive differs from empty inactive");
}

/// Shift+Tab goes from the Angle back to the pick fields. Enter or Space there makes the field the
/// active one, and Enter on its clear button empties it; none of them presses OK (#39320).
#[test]
fn the_keyboard_reaches_activates_and_clears_a_pick_field() {
    let mut h = make(Harness::new(), json!("Y"));
    open(&mut h);
    // As the open window has it: editing a feature rolls the history back to it.
    let before = serde_json::to_value(&*h.app.session.doc).unwrap();
    let focused_rect = |h: &Harness| h.ctx.memory(|m| m.focused()).and_then(|id| h.ctx.read_response(id)).map(|r| r.rect);
    let on_field = |h: &Harness, label: &str| focused_rect(h).is_some_and(|r| crate::scenario::rect_of(&format!("dialog:field:{label}")) == Some(r));
    let key = |h: &mut Harness, name: &str, shift: bool| {
        h.step(&json!({"key": name, "shift": shift})).unwrap();
        h.frames(2);
    };
    let back_to = |h: &mut Harness, label: &str| {
        for _ in 0..32 {
            key(h, "Tab", true);
            if on_field(h, label) {
                return;
            }
        }
        panic!("Shift+Tab did not reach {label}");
    };
    let active = |h: &Harness| h.app.dialog.as_ref().expect("the key left the window open").active;
    let look = |label: &str| crate::scenario::count_of(&format!("dialog:selection:{label}:active"));

    let angle = crate::scenario::rect_of("dialog:Angle").map(|r| r.center()).or_else(|| crate::scenario::handle_at("dialog:Angle")).unwrap();
    h.step(&json!({"click": [angle.x, angle.y]})).unwrap();
    h.frames(2);
    assert_eq!(look("Profile"), Some(0.0), "the Angle has the keyboard");
    back_to(&mut h, "Axis");
    assert_eq!(active(&h), 0, "the focus alone changes no active field");
    assert_eq!((look("Profile"), look("Axis")), (Some(1.0), Some(0.0)), "the active field keeps its look beside the focus");
    key(&mut h, "Enter", false);
    assert_eq!(active(&h), 1);
    assert_eq!((look("Profile"), look("Axis")), (Some(0.0), Some(1.0)));
    assert!(on_field(&h, "Axis"), "the keyboard stays on the field");
    back_to(&mut h, "Profile");
    key(&mut h, "Space", false);
    assert_eq!(active(&h), 0);

    let clear = crate::scenario::handle_at("dialog:clear:Axis").unwrap();
    let on_clear = |h: &Harness| focused_rect(h).is_some_and(|r| r.center().distance(clear) < 0.5);
    for _ in 0..8 {
        if on_clear(&h) {
            break;
        }
        key(&mut h, "Tab", false);
    }
    assert!(on_clear(&h), "Tab reaches the clear button");
    key(&mut h, "Enter", false);
    assert_eq!(active(&h), 1);
    assert_eq!(crate::scenario::count_of("dialog:selection:Axis:filled"), Some(0.0));
    assert!(on_field(&h, "Axis"), "the emptied field has the keyboard");
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), before, "nothing was applied");
}

/// A solid (or surface) revolve named `Turn` about `axis`, made in a new component `Owner` that is
/// turned and moved afterwards when `moved`, with parameter `W` = 40 mm.
fn expression_axis_design(surface: bool, moved: bool) -> Harness {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"W","expression":"40 mm"})).unwrap();
    let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
    let axis = json!({"origin":["W / 2", "5 mm", 0],"dir":[0,1,0]});
    let mut h = if surface {
        h.app.run("sketch.create", json!({"plane":"XY","name":"Profile"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[15,5]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.revolve", json!({"sketch":"Profile","axis":axis,"angle":"90 deg","name":"Turn"})).unwrap();
        h
    } else {
        make(h, axis)
    };
    if moved {
        h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[100,0,20],"axis":[0,0,1],"angle":"17 deg"})).unwrap();
        h.app.run("component.create", json!({"name":"Other","parent":0})).unwrap();
    }
    h
}

fn saved_axis(h: &Harness) -> Value {
    match &h.app.session.doc.find_feature("Turn").unwrap().kind {
        FeatureKind::Revolve { axis, .. } | FeatureKind::SurfaceRevolve { axis, .. } => serde_json::to_value(axis).unwrap(),
        other => panic!("not a revolve: {other:?}"),
    }
}

#[test]
fn untouched_edit_keeps_an_explicit_axis_origin_expression_for_solid_and_surface_revolves() {
    for (surface, moved) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut h = expression_axis_design(surface, moved);
        let original = saved_axis(&h);
        assert_eq!(original["origin"][0], json!("W / 2"));
        open(&mut h);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "OK did not apply the edit (surface: {surface}, moved: {moved})");
        assert_eq!(saved_axis(&h), original, "surface: {surface}, moved: {moved}");
    }
}

#[test]
fn an_axis_origin_that_cannot_be_evaluated_is_kept_by_an_untouched_edit() {
    for (surface, moved) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut h = expression_axis_design(surface, moved);
        let original = saved_axis(&h);
        // W is no longer a length: the revolve fails and its origin cannot be shown as numbers.
        // (`parameters.change` refuses that, so the parameter is set directly.)
        let mut doc = (*h.app.session.doc).clone();
        doc.params.iter_mut().filter(|p| p.name == "W").for_each(|p| p.expr = "5 deg".into());
        h.app.session.doc = std::sync::Arc::new(doc);
        open(&mut h);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(saved_axis(&h), original, "surface: {surface}, moved: {moved}");
    }
}

fn xy_rectangle(h: &mut Harness, name: &str, p0: [f64; 2], p1: [f64; 2]) -> u64 {
    h.app.run("sketch.create", json!({"plane": "XY", "name": name})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": p0, "p1": p1})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.session.doc.find_feature(name).unwrap().id
}

fn revolve_dialog(app: &crate::SolveApp, profiles: Vec<Sel>, axis: Sel) -> Dialog {
    let mut d = Dialog::for_command(app, "solid.revolve").unwrap();
    d.inputs[0].items = profiles;
    d.inputs[1].items = vec![axis];
    if let Kind::Revolve { angle, operation, .. } = &mut d.kind {
        *angle = "120 deg".into();
        *operation = 0;
    }
    d
}

fn vertical_id(app: &crate::SolveApp, sketch: u64, x: f64) -> String {
    let st = app.session.world_state().unwrap();
    let ss = st.sketch(sketch).unwrap();
    ss.sketch
        .curves
        .iter()
        .find_map(|c| {
            let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { return None };
            let (pa, pb) = (ss.sketch.point(a)?, ss.sketch.point(b)?);
            ((pa.x - x).abs() < 1e-6 && (pb.x - x).abs() < 1e-6).then(|| c.id.clone())
        })
        .unwrap_or_else(|| panic!("no vertical line at x={x}"))
}

fn segment(app: &crate::SolveApp, sketch: u64, id: &str) -> (Vec3, Vec3) {
    let st = app.session.world_state().unwrap();
    let ss = st.sketch(sketch).unwrap();
    let i = ss.sketch.curve_index(id).unwrap_or_else(|| panic!("no curve {id}"));
    let c = &ss.sketch.curves[i];
    let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { panic!("{id} is not a line") };
    (ss.plane.to_world(ss.sketch.point(a).unwrap()), ss.plane.to_world(ss.sketch.point(b).unwrap()))
}

/// `(point_x, 5, 0)` rotated 80° about `x = axis_x` toward +Z.
fn lift_xy(axis_x: f64, point_x: f64) -> Vec3 {
    let dx = point_x - axis_x;
    let t = 80.0_f64.to_radians();
    Vec3::new(axis_x + dx * t.det_cos(), 5.0, dx.abs() * t.det_sin())
}

fn assert_pivots_on(preview: &solidcraft_engine::Preview, on_axis: Vec3, on_other: Vec3, what: &str) {
    let before: std::collections::BTreeSet<_> = preview.before.bodies.iter().map(|b| b.name.as_str()).collect();
    let body = preview
        .after
        .bodies
        .iter()
        .filter(|b| !before.contains(b.name.as_str()))
        .find(|b| b.body.classify_point(on_axis).is_ok_and(|c| c == solidcraft_engine::kernel::PointClass::Inside))
        .unwrap_or_else(|| panic!("{what}: no new body contains {on_axis:?}"));
    assert!(
        body.body.classify_point(on_other).is_ok_and(|c| c != solidcraft_engine::kernel::PointClass::Inside),
        "{what}: also contains the other edge's probe {on_other:?}"
    );
}

/// A dialog pick of the profile's own edge keeps that curve id, and the preview pivots on it
/// rather than on the opposite side. Naming the sketch and leaving it unnamed while that sketch
/// is active are the two ways a click stores the pick.
#[test]
fn dialog_axis_keeps_the_profile_line_when_it_is_the_highlighted_edge() {
    let mut h = Harness::new();
    let sketch = xy_rectangle(&mut h, "Profile", [10.0, 0.0], [30.0, 10.0]);
    let right = vertical_id(&h.app, sketch, 30.0);
    let left = vertical_id(&h.app, sketch, 10.0);
    assert_ne!(right, left);
    for named in [Some(sketch), None] {
        if named.is_none() {
            h.app.run("sketch.edit", json!({"sketch": "Profile"})).unwrap();
        }
        let d = revolve_dialog(&h.app, vec![Sel::Profile { sketch, index: 0 }], Sel::SketchCurve { id: right.clone(), sketch: named });
        let cmds = apply_commands(&h.app, &d).unwrap();
        assert_eq!(cmds[0].0, "solid.revolve");
        assert_eq!(cmds[0].1["axis"], json!(right), "named={named:?}");
        let preview = h.app.session.preview(&cmds).unwrap();
        assert_pivots_on(&preview, lift_xy(30.0, 10.5), lift_xy(10.0, 29.5), &format!("named={named:?}"));
        if named.is_none() {
            h.app.run("sketch.finish", json!({})).unwrap();
        }
    }
}

/// Curve ids repeat across sketches (#3726). The highlighted line is this sketch's `l2` (x = 10);
/// the profile sketch's line of the same id is the opposite edge (x = 30). The preview must pivot
/// on the highlighted line, and the command must not pass the bare id.
#[test]
fn dialog_revolve_follows_the_highlighted_edge_when_the_curve_id_collides() {
    let mut h = Harness::new();
    let profile = xy_rectangle(&mut h, "Profile", [10.0, 0.0], [30.0, 10.0]);
    let right = vertical_id(&h.app, profile, 30.0);
    h.app.run("sketch.create", json!({"plane": "XY", "name": "Axis"})).unwrap();
    h.app.run("sketch.line", json!({"points": [[10, 0], [10, 10]], "ids": [right]})).unwrap();
    let axis_sketch = h.app.session.active_sketch.unwrap();
    let (highlighted, _) = segment(&h.app, axis_sketch, &right);
    let (profile_line, _) = segment(&h.app, profile, &right);
    assert!((highlighted.x - 10.0).abs() < 1e-6, "{highlighted:?}");
    assert!((profile_line.x - 30.0).abs() < 1e-6, "{profile_line:?}");
    for named in [Some(axis_sketch), None] {
        let d = revolve_dialog(&h.app, vec![Sel::Profile { sketch: profile, index: 0 }], Sel::SketchCurve { id: right.clone(), sketch: named });
        let cmds = apply_commands(&h.app, &d).unwrap();
        let axis = &cmds[0].1["axis"];
        // A pick that names the sketch it came from is stored qualified by that owner (#6548);
        // an unnamed pick, whose line only the highlight knows, is stored as the geometric line.
        match axis.get("sketch") {
            Some(owner) => {
                assert_eq!(owner, &json!(named.unwrap()), "named={named:?}: {axis}");
                assert_eq!(axis["curve"], json!(&*right), "named={named:?}: {axis}");
            }
            None => {
                let origin_x = axis["origin"][0].as_f64().unwrap_or_else(|| panic!("named={named:?} stored {axis}, the colliding id"));
                assert!((origin_x - 10.0).abs() < 1e-6, "named={named:?}: {axis}");
            }
        }
        let preview = h.app.session.preview(&cmds).unwrap();
        // About the highlighted edge x = 10, from a point near the far edge. The other probe is
        // the same construction about the profile sketch's line of this id.
        assert_pivots_on(&preview, lift_xy(10.0, 29.5), lift_xy(30.0, 10.5), &format!("named={named:?}"));
    }
    let (kind, mut inputs) = crate::dialogs_surface::start(&h.app, "surface.revolve").unwrap();
    let Kind::Surface(mut surf) = kind else { panic!("surface revolve") };
    if let crate::dialogs_surface::Surf::Revolve { angle, .. } = &mut surf {
        *angle = "120 deg".into();
    }
    inputs[0].items = vec![Sel::Profile { sketch: profile, index: 0 }];
    inputs[1].items = vec![Sel::SketchCurve { id: right.clone(), sketch: Some(axis_sketch) }];
    let cmds = crate::dialogs_surface::commands(&h.app, &surf, &inputs, &serde_json::Map::new()).unwrap();
    assert_eq!(cmds[0].0, "surface.revolve");
    // The pick names its sketch, so the axis names the owner and follows it (#6548).
    assert_eq!(cmds[0].1["axis"], json!({"sketch": axis_sketch, "curve": right}), "{}", cmds[0].1["axis"]);
}

fn linked_span(app: &crate::SolveApp, sketch: u64) -> (f64, f64, f64, f64) {
    let st = app.session.world_state().unwrap();
    let ss = st.sketch(sketch).unwrap();
    let mut xs = Vec::new();
    let mut ys = Vec::new();
    for c in &ss.sketch.curves {
        if c.link.is_none() {
            continue;
        }
        let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { continue };
        for p in [ss.sketch.point(a), ss.sketch.point(b)].into_iter().flatten() {
            xs.push(p.x);
            ys.push(p.y);
        }
    }
    assert!(!xs.is_empty(), "the face sketch should project the face outline");
    (
        xs.iter().copied().fold(f64::MAX, f64::min),
        xs.iter().copied().fold(f64::MIN, f64::max),
        ys.iter().copied().fold(f64::MAX, f64::min),
        ys.iter().copied().fold(f64::MIN, f64::max),
    )
}

/// A rectangle drawn across a face edge splits the sketch into two profiles. The picked drawn
/// edge — and a second sketch's line that reuses that edge's id but lies on the other side —
/// must be the axis the preview revolves about (#7452).
#[test]
fn face_sketch_two_profiles_revolve_about_the_highlighted_edge() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0]})).unwrap();
    h.app.run("sketch.create", json!({"plane": {"face": [20, 0, 10]}, "name": "OnFace"})).unwrap();
    let sketch = h.app.session.active_sketch.unwrap();
    let (x0, _, y0, y1) = linked_span(&h.app, sketch);
    let mid_y = (y0 + y1) * 0.5;
    // Twelve millimetres outside the face, eight inside, so a point near either vertical side
    // stays inside a revolve about that side and outside a revolve about the other.
    let left_x = x0 - 12.0;
    let right_x = x0 + 8.0;
    h.app.run("sketch.rectangle.two_point", json!({"p0": [left_x, mid_y - 4.0], "p1": [right_x, mid_y + 4.0]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let st = h.app.session.world_state().unwrap();
    let ss = st.sketch(sketch).unwrap();
    assert!(ss.profiles.len() >= 2, "straddling the face edge should make two profiles, got {}", ss.profiles.len());
    let outside = ss
        .profiles
        .iter()
        .position(|p| p.centroid.x < x0 - 0.5)
        .unwrap_or_else(|| panic!("no profile outside the face: {:?}", ss.profiles.iter().map(|p| p.centroid).collect::<Vec<_>>()));
    let normal = ss.plane.normal();
    let drawn_at = |x: f64| {
        ss.sketch.curves.iter().find_map(|c| {
            if c.link.is_some() {
                return None;
            }
            let solidcraft_engine::sketch::CurveKind::Line { a, b } = c.kind else { return None };
            let (pa, pb) = (ss.sketch.point(a)?, ss.sketch.point(b)?);
            ((pa.x - x).abs() < 1e-6 && (pb.x - x).abs() < 1e-6).then(|| c.id.clone())
        })
    };
    let right_id = drawn_at(right_x).unwrap_or_else(|| panic!("no drawn edge at {right_x}"));
    let left_id = drawn_at(left_x).unwrap_or_else(|| panic!("no drawn edge at {left_x}"));
    let (right_a, right_b) = segment(&h.app, sketch, &right_id);
    let (left_a, left_b) = segment(&h.app, sketch, &left_id);
    let right_mid = (right_a + right_b) * 0.5;
    let left_mid = (left_a + left_b) * 0.5;
    let span = right_mid.dist(left_mid);
    assert!((span - (right_x - left_x)).abs() < 1e-4, "sketch millimetres should match the face plane, span {span}");
    let across = (right_mid - left_mid).normalized().unwrap();
    // 0.5 mm in from the left edge, and 0.5 mm short of the face edge (the far side of the
    // outside region when the axis is the left edge).
    let near_left = left_mid + across * 0.5;
    let near_face = left_mid + across * 11.5;
    let right_dir = (right_b - right_a).normalized().unwrap();
    let left_dir = (left_b - left_a).normalized().unwrap();
    let about_right = spin(normal, right_mid, right_dir, near_left, 80.0);
    let about_left = spin(normal, left_mid, left_dir, near_face, 80.0);

    let d = revolve_dialog(&h.app, vec![Sel::Profile { sketch, index: outside }], Sel::SketchCurve { id: right_id.clone(), sketch: Some(sketch) });
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["axis"], json!(right_id), "the drawn edge is this profile sketch's own line");
    let preview = h.app.session.preview(&cmds).unwrap();
    assert_pivots_on(&preview, about_right, about_left, "same-sketch face edge");

    // Another sketch on the same face reuses the drawn edge's id for the opposite side.
    h.app.run("sketch.create", json!({"plane": {"face": [20, 0, 10]}, "name": "Other", "project_edges": false})).unwrap();
    h.app.run("sketch.line", json!({"points": [[left_x, mid_y - 4.0], [left_x, mid_y + 4.0]], "ids": [right_id]})).unwrap();
    let other = h.app.session.active_sketch.unwrap();
    let (other_a, other_b) = segment(&h.app, other, cmds[0].1["axis"].as_str().unwrap());
    let other_mid = (other_a + other_b) * 0.5;
    assert!(other_mid.dist(left_mid) < 1e-4, "the colliding line should lie on the left edge, got {other_mid:?} vs {left_mid:?}");
    assert!(other_mid.dist(right_mid) > 1.0, "it must not be the profile line");
    let colliding = cmds[0].1["axis"].as_str().unwrap().to_string();
    let d = revolve_dialog(&h.app, vec![Sel::Profile { sketch, index: outside }], Sel::SketchCurve { id: colliding.clone(), sketch: Some(other) });
    let cmds = apply_commands(&h.app, &d).unwrap();
    // The pick names the other sketch, so the axis names that owner and follows it (#6548).
    assert_eq!(cmds[0].1["axis"], json!({"sketch": other, "curve": colliding}), "colliding pick stored {}", cmds[0].1["axis"]);
    let preview = h.app.session.preview(&cmds).unwrap();
    assert_pivots_on(&preview, about_left, about_right, "face sketch, colliding id");
}

fn spin(normal: Vec3, origin: Vec3, dir: Vec3, point: Vec3, deg: f64) -> Vec3 {
    let mut axis = dir.normalized().unwrap();
    if axis.cross(point - origin).dot(normal) < 0.0 {
        axis = -axis;
    }
    let t = deg.to_radians();
    let v = point - origin;
    origin + v * t.det_cos() + axis.cross(v) * t.det_sin() + axis * (axis.dot(v) * (1.0 - t.det_cos()))
}

/// #6548: the axis line lives in another sketch and shares its id with a line of the profile
/// sketch. The dialog must send the owning sketch with the id, and the solid must turn about
/// the picked line, not the profile sketch's colliding one.
#[test]
fn dialog_axis_from_another_sketch_keeps_its_sketch() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"AxisSketch"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[0.0,-20.0],[0.0,20.0]],"construction":true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"ProfileSketch"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[15.0,-10.0],[15.0,10.0]],"construction":true})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10.0,-5.0],"p1":[20.0,5.0]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let profile = h.app.session.doc.find_feature("ProfileSketch").unwrap().id;
    let axis_sketch = h.app.session.doc.find_feature("AxisSketch").unwrap().id;
    let mut dialog = crate::dialogs::Dialog::for_command(&h.app, "solid.revolve").unwrap();
    dialog.active = 0;
    // The field arrives prefilled with this very profile (#684), so a blind pick would toggle it
    // off: start from empty so the pick lands.
    dialog.inputs[0].items.clear();
    dialog.pick(&h.app.session, solidcraft_engine::Sel::Profile { sketch: profile, index: 0 });
    dialog.active = 1;
    dialog.inputs[1].items.clear();
    dialog.pick(&h.app.session, solidcraft_engine::Sel::SketchCurve { id: "l1".into(), sketch: Some(axis_sketch) });
    h.app.dialog = Some(dialog);
    h.frames(4);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(
        h.app.dialog.is_none(),
        "error={:?} preview={:?} log={:?}",
        h.app.dialog.as_ref().and_then(|d| d.error.clone()),
        h.app.preview.error,
        h.app.session.log
    );
    let FeatureKind::Revolve { axis, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("revolve") };
    assert!(matches!(axis, AxisRef::SketchLine { curve, sketch: Some(owner) } if curve == "l1" && *owner == axis_sketch), "kept qualified: {axis:?}");
    // π · (20² − 10²) · 10 about x = 0, not the crossing error the colliding id used to give.
    let state = h.app.session.world_state().unwrap();
    let volume: f64 = state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
    let expected = std::f64::consts::PI * 300.0 * 10.0;
    assert!((volume - expected).abs() / expected < 1e-4, "{volume} != {expected}");
}

/// #21969: Edit Feature on a Surface Revolve saved before `stays_surface`, whose closed full turn
/// made a solid, offers Keep as Surface. Left alone, an edit keeps the solid; ticked, the feature
/// saves `stays_surface` and the ring is a surface body. A new surface revolve, and a legacy one
/// that does not close, never show it.
#[test]
fn a_legacy_closed_surface_revolve_offers_keep_as_surface() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"S"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[10,-10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let turn = |name: &str, body: &str, angle: &str, stays: bool| json!({"sketch":"S","axis":{"origin":[0,0,0],"dir":[0,0,1]},"angle":angle,"name":name,"body_name":body,"stays_surface":stays});
    h.app.run("surface.revolve", turn("Turn", "Ring", "360 deg", false)).unwrap();
    h.app.run("surface.revolve", turn("Half", "Arc", "180 deg", false)).unwrap();
    h.app.run("surface.revolve", turn("New", "NewRing", "360 deg", true)).unwrap();
    h.frames(4);
    let offered = |h: &mut Harness, feature: &str| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":feature}})).unwrap();
        h.frames(8);
        let offered = h.app.dialog.as_ref().unwrap().legacy_closed_sheet;
        assert_eq!(offered, crate::scenario::rect_of("dialog:checkbox:ui.keep_as_surface").is_some(), "{feature}");
        offered
    };
    let stays = |h: &Harness| matches!(h.app.session.doc.find_feature("Turn").unwrap().kind, FeatureKind::SurfaceRevolve { stays_surface: true, .. });
    let ring = |h: &Harness| {
        let st = h.app.session.world_state().unwrap();
        let b = st.body("Ring").unwrap();
        (b.is_surface(), b.is_closed())
    };
    for (feature, want) in [("New", false), ("Half", false)] {
        assert_eq!(offered(&mut h, feature), want);
        h.step(&json!({"widget":"Cancel"})).unwrap();
    }
    assert!(offered(&mut h, "Turn"));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(!stays(&h), "an edit left alone keeps the legacy solid");
    assert_eq!(ring(&h), (false, true));
    assert!(offered(&mut h, "Turn"));
    h.step(&json!({"widget":"Keep as surface"})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(stays(&h), "Keep as surface saves stays_surface");
    assert_eq!(ring(&h), (true, false), "the ring is a closed surface body");
    // Saved, it is no longer a legacy feature, so the option is gone.
    assert!(!offered(&mut h, "Turn"));
}

/// #36288: a closed Surface Sweep along a body's edge that 0.69.0 saved says `stays_surface` and
/// is a solid, so its edit offers Keep as Surface. Redefined with the setting it is a surface
/// body, and the option is gone.
#[test]
fn a_closed_sweep_along_an_edge_saved_by_0_69_0_offers_keep_as_surface() {
    let mut h = Harness::new();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/tests/fixtures/edge-path-closed-sweep-0.69.0.sc");
    h.app.run("doc.open", json!({"path": path})).unwrap();
    let offered = |h: &Harness| crate::dialogs::legacy_closed_sheet(&h.app, h.app.session.doc.find_feature("RingSweep").unwrap());
    assert!(offered(&h));
    // The cut after it needs a solid, so it goes first.
    h.app.run("timeline.delete", json!({"feature": "Groove"})).unwrap();
    let params = json!({"sketch": "Prof", "path_body": "Cyl", "path_edges": [[10, 0, 20]], "stays_surface": true});
    h.app.run("timeline.redefine", json!({"feature": "RingSweep", "command": "surface.sweep", "params": params})).unwrap();
    assert!(!offered(&h));
}

/// The bodies the open window's Target Bodies hold.
fn target_bodies(h: &Harness) -> Option<Vec<String>> {
    crate::dialogs::targets::bodies(h.app.dialog.as_ref()?)
}

/// Start a Revolve of `sketch`'s first profile about `axis`, its operation Join picked by hand.
fn start_join(h: &mut Harness, sketch: u64, axis: &str) {
    h.app.start("solid.revolve");
    h.frames(4);
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[0].items = vec![Sel::Profile { sketch, index: 0 }];
    d.inputs[1].items = vec![Sel::Axis { name: axis.into(), feature: None }];
    let Kind::Revolve { operation, .. } = &mut d.kind else { panic!("revolve") };
    *operation = 1;
    h.app.dialog.as_mut().unwrap().op_auto.manual = true;
    h.frames(2);
}

/// The Revolve window shows the bodies a Join joins, and joins the body picked there (#17895).
/// With none picked (All), a Join takes every body the material meets.
#[test]
fn revolve_join_joins_the_target_bodies_picked_in_the_dialog() {
    for picked in [vec![], vec!["Left"]] {
        let mut h = Harness::new();
        // Two slabs the revolved ring passes through: All joins both of them.
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,-10,-10],"body_name":"Left"})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20,"corner":[30,-10,-10],"body_name":"Right"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Ring"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[40,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        start_join(&mut h, sketch, "Y");
        assert_eq!(target_bodies(&h), Some(vec![]), "a sketch on no body: All");
        if !picked.is_empty() {
            crate::dialogs::targets::pick(h.app.dialog.as_mut().unwrap(), &h.app.session, &picked);
            h.frames(2);
            assert_eq!(target_bodies(&h), Some(picked.iter().map(|n| n.to_string()).collect()));
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "error={:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let FeatureKind::Revolve { targets, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("revolve") };
        let targets: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
        let bodies = crate::open_meshing::session_world(&h.app.session).bodies.len();
        if picked.is_empty() {
            assert!(targets.is_empty(), "All stores no targets");
            assert_eq!(bodies, 1, "the ring joins both slabs");
        } else {
            assert_eq!(targets, picked, "the picked bodies");
            assert_eq!(bodies, 2, "the slab that was not picked stays apart");
        }
    }
}

/// A Revolve from a profile sketched on a body's face starts with that body in Target Bodies, as
/// an Extrude does, and OK stores it; the edit shows it again. Cleared, the box is All: the
/// feature then stores no targets and no participants, and joins every body it meets.
#[test]
fn a_revolve_from_a_bodys_face_shows_that_body_in_target_bodies() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"Base"})).unwrap();
    // Crossed by the ring on the other side of the Z axis, apart from Base.
    h.app.run("solid.box", json!({"length":4,"width":4,"height":4,"corner":[-12,-2,3],"body_name":"Under"})).unwrap();
    // On Base's side face in the XZ plane, which holds the Z axis: a ring of radii 5 to 10 about Z.
    let sketch = h.app.run("sketch.create", json!({"plane":{"face":[10,0,5]},"name":"Side"})).unwrap()["sketch"].as_u64().unwrap();
    let plane = h.app.session.model.state().sketch(sketch).unwrap().plane;
    let at = |x: f64, z: f64| {
        let p = plane.to_local(Vec3::new(x, 0.0, z));
        json!([p.x, p.y])
    };
    h.app.run("sketch.rectangle.two_point", json!({"p0": at(5.0, 2.0), "p1": at(10.0, 8.0)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    start_join(&mut h, sketch, "Z");
    assert_eq!(target_bodies(&h), Some(vec!["Base".to_string()]), "the body the sketch is on");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "error={:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let name = h.app.session.doc.features.last().unwrap().name.clone();
    let FeatureKind::Revolve { targets, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("revolve") };
    assert_eq!(targets, &["Base"]);
    assert!(crate::open_meshing::session_world(&h.app.session).body("Under").is_some(), "Under stays apart");
    h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
    h.frames(8);
    assert_eq!(target_bodies(&h), Some(vec!["Base".to_string()]), "the edit shows the stored body");
    {
        let d = h.app.dialog.as_mut().unwrap();
        if let Some(input) = d.inputs.iter_mut().find(|i| i.label == "Target Bodies") {
            input.items.clear();
        }
    }
    h.frames(2);
    assert_eq!(target_bodies(&h), Some(vec![]), "cleared, it stays All");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "error={:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    let f = h.app.session.doc.find_feature(&name).unwrap();
    let FeatureKind::Revolve { targets, .. } = &f.kind else { panic!("revolve") };
    assert!(targets.is_empty() && f.participants.is_empty(), "All: {targets:?}, {:?}", f.participants);
    assert!(crate::open_meshing::session_world(&h.app.session).body("Under").is_none(), "All joins Under too");
}

fn choose_operation(h: &mut Harness, chosen: usize) {
    let Some(Kind::Revolve { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("Revolve") };
    *operation = chosen;
    h.app.dialog.as_mut().unwrap().op_auto.manual = true;
    h.frames(4);
}

fn operation_shown(h: &Harness) -> usize {
    let Some(Kind::Revolve { operation, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("Revolve") };
    *operation
}

fn shows_component_name(h: &Harness) -> bool {
    let label = tr!("ui.component_name");
    h.output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some(label))
}

fn component_of(h: &Harness, body: &str) -> u64 {
    let state = h.app.session.model.state();
    h.app.session.doc.model_body_component(state.body(body).unwrap())
}

#[test]
fn editing_a_revolve_moves_it_into_a_new_component_and_back() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    let mut h = make(Harness::new(), json!("Y"));
    open(&mut h);
    assert_eq!(operation_shown(&h), 0);
    assert!(!shows_component_name(&h));
    choose_operation(&mut h, NEW_COMPONENT);
    assert!(shows_component_name(&h));
    h.app.dialog.as_mut().unwrap().extra.insert("component_name".into(), json!(" Washer "));
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let component = h.app.session.doc.find_component("Washer").unwrap();
    assert_eq!(component_of(&h, "Main"), component);
    assert_eq!(h.app.session.active_component, 0);

    // Edited again, the window opens on New Component with the component's name.
    open(&mut h);
    assert_eq!(operation_shown(&h), NEW_COMPONENT);
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("component_name").and_then(Value::as_str), Some("Washer"));
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert_eq!(component_of(&h, "Main"), component, "OK without a change keeps the component");
    assert!(h.app.dialog.is_none(), "unchanged OK left the window open");
    open(&mut h);
    choose_operation(&mut h, 0);
    assert!(!shows_component_name(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    assert_eq!(component_of(&h, "Main"), 0);
    assert!(!h.app.session.doc.components.iter().any(|c| c.id == component));
}

#[test]
fn revolve_dialog_centreline_closes_profile_and_edits_angle() {
    let mut h = Harness::new();
    let sketch = xy_rectangle(&mut h, "Profile", [0.0, 0.0], [10.0, 20.0]);
    let axis = vertical_id(&h.app, sketch, 0.0);
    h.app.run("sketch.edit", json!({"sketch":"Profile"})).unwrap();
    h.app.run("sketch.centerline", json!({"curves":[axis], "value":true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    // The centreline side closes the outline for every command (#3905).
    let profiles = h.app.session.world_state().unwrap().sketch(sketch).unwrap().profiles.clone();
    assert!(profiles.len() == 1 && profiles[0].outer_curves.contains(&axis), "{profiles:?}");
    h.app.session.selection = vec![Sel::Feature { id: sketch }, Sel::SketchCurve { id: axis.clone(), sketch: Some(sketch) }];
    let mut d = Dialog::for_command(&h.app, "solid.revolve").unwrap();
    if let Kind::Revolve { angle, .. } = &mut d.kind {
        *angle = "150 deg".into();
    }
    let cmds = apply_commands(&h.app, &d).unwrap();
    assert_eq!(cmds[0].1["profiles"], json!([0]));
    h.app.dialog = Some(d);
    h.frames(4);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    let turn = h.app.session.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Revolve { .. })).unwrap().name.clone();
    let volume = |h: &Harness| {
        h.app.session.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum::<f64>()
    };
    assert!((volume(&h) - std::f64::consts::PI * 100.0 * 20.0 * 150.0 / 360.0).abs() < 0.1);
    h.step(&json!({"call":"ui.editFeature","params":{"feature":turn}})).unwrap();
    h.frames(4);
    if let Kind::Revolve { angle, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
        *angle = "90 deg".into();
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!((volume(&h) - std::f64::consts::PI * 100.0 * 20.0 * 90.0 / 360.0).abs() < 0.1);
}

/// The Profile and Axis picks of a Revolve started while `sketch` is open.
fn revolve_started_in(h: &mut Harness, sketch: u64) -> (Vec<Sel>, Vec<Sel>, usize) {
    h.app.edit_sketch(sketch);
    h.frames(2);
    h.app.start("solid.revolve");
    h.frames(4);
    let d = h.app.dialog.as_ref().unwrap();
    (d.inputs[0].items.clone(), d.inputs[1].items.clone(), d.active)
}

/// Adds lines to a sketch as centrelines, each from its first point to its second.
fn add_centrelines(h: &mut Harness, sketch: &str, lines: &[(&str, [[f64; 2]; 2])]) {
    h.app.run("sketch.edit", json!({"sketch": sketch})).unwrap();
    for (id, points) in lines {
        h.app.run("sketch.line", json!({"points": points, "ids": [id], "infer": false})).unwrap();
        h.app.run("sketch.centerline", json!({"curves": [id], "value": true})).unwrap();
    }
    h.app.run("sketch.finish", json!({})).unwrap();
}

#[test]
fn revolve_from_a_sketch_takes_its_only_centreline_as_the_axis() {
    // One centreline beside one profile: both are picked, and OK builds the ring.
    let mut h = Harness::new();
    let sketch = xy_rectangle(&mut h, "Profile", [10.0, 0.0], [15.0, 5.0]);
    add_centrelines(&mut h, "Profile", &[("mid", [[0.0, 0.0], [0.0, 20.0]])]);
    let (profile, axis, _) = revolve_started_in(&mut h, sketch);
    assert_eq!(profile, vec![Sel::Profile { sketch, index: 0 }]);
    assert_eq!(axis, vec![Sel::SketchCurve { id: "mid".into(), sketch: Some(sketch) }]);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let volume: f64 =
        h.app.session.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
    assert!((volume - std::f64::consts::PI * (15.0 * 15.0 - 10.0 * 10.0) * 5.0).abs() < 0.1, "{volume}");

    // Several profiles: the axis is taken, and the next pick goes to Profile.
    let mut h = Harness::new();
    let sketch = xy_rectangle(&mut h, "Profile", [10.0, 0.0], [15.0, 5.0]);
    h.app.run("sketch.edit", json!({"sketch": "Profile"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0": [20, 0], "p1": [25, 5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    add_centrelines(&mut h, "Profile", &[("mid", [[0.0, 0.0], [0.0, 20.0]])]);
    let (profile, axis, active) = revolve_started_in(&mut h, sketch);
    assert!(profile.is_empty());
    assert_eq!(axis, vec![Sel::SketchCurve { id: "mid".into(), sketch: Some(sketch) }]);
    assert_eq!(active, 0);
}

/// The outline is a profile like any drawn one, so it is picked as one. The solid is the whole
/// outline's, is the same in the saved design, and follows a side moved afterwards.
#[test]
fn revolve_from_a_sketch_takes_the_profile_its_only_centreline_closes() {
    let mut h = Harness::new();
    let sketch = xy_rectangle(&mut h, "Profile", [0.0, 0.0], [10.0, 20.0]);
    let side = vertical_id(&h.app, sketch, 0.0);
    h.app.run("sketch.edit", json!({"sketch": "Profile"})).unwrap();
    h.app.run("sketch.centerline", json!({"curves": [side], "value": true})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let (profile, axis, _) = revolve_started_in(&mut h, sketch);
    assert_eq!(profile, vec![Sel::Profile { sketch, index: 0 }]);
    assert_eq!(axis, vec![Sel::SketchCurve { id: side, sketch: Some(sketch) }]);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let volume = |s: &solidcraft_engine::Session| {
        s.world_state().unwrap().bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum::<f64>()
    };
    let turned = |radius: f64| std::f64::consts::PI * radius * radius * 20.0;
    assert!((volume(&h.app.session) - turned(10.0)).abs() < 0.1, "{}", volume(&h.app.session));

    let path = h.dir.join("turned.sc").to_string_lossy().into_owned();
    h.app.run("file.save_as", json!({"path": path})).unwrap();
    let mut opened = solidcraft_engine::Session::default();
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    assert!((volume(&opened) - turned(10.0)).abs() < 0.1, "{}", volume(&opened));
    let far = opened.world_state().unwrap().sketch(sketch).unwrap().sketch.points.iter().find(|p| (p.pos.x - 10.0).abs() < 1e-6).unwrap().clone();
    opened.execute("sketch.edit", &json!({"sketch": "Profile"})).unwrap();
    opened.execute("sketch.move_point", &json!({"point": far.id, "to": [12.0, far.pos.y]})).unwrap();
    opened.execute("sketch.finish", &json!({})).unwrap();
    assert!((volume(&opened) - turned(12.0)).abs() < 0.1, "{}", volume(&opened));
}

#[test]
fn revolve_from_a_sketch_with_no_or_several_centrelines_leaves_the_axis_empty() {
    for lines in [&[][..], &[("a", [[0.0, 0.0], [0.0, 20.0]]), ("b", [[-5.0, 0.0], [-5.0, 20.0]])][..]] {
        let mut h = Harness::new();
        let sketch = xy_rectangle(&mut h, "Profile", [10.0, 0.0], [15.0, 5.0]);
        add_centrelines(&mut h, "Profile", lines);
        let (profile, axis, active) = revolve_started_in(&mut h, sketch);
        assert_eq!(profile, vec![Sel::Profile { sketch, index: 0 }]);
        assert!(axis.is_empty(), "{axis:?}");
        assert_eq!(active, 1, "the next pick goes to Axis");
    }
}
