#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind, RevolveConvention};
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI, SQRT_2};

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn profile(s: &mut Session, opposed: bool) {
    run(s, "sketch.create", json!({"name":"Profile","plane":"XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[4,10]}));
    if opposed {
        run(s, "sketch.rectangle.two_point", json!({"p0":[-4,0],"p1":[-2,10]}));
    }
    run(s, "sketch.finish", json!({}));
}

fn turn(s: &mut Session, sign: f64, settings: Value) {
    let mut p = json!({"sketch":"Profile","axis":{"origin":[0,0,0],"dir":[0,sign,0]},"angle":"90 deg","direction":"symmetric","operation":"new","name":"Turn","body_name":"Turned"});
    p.as_object_mut().unwrap().extend(settings.as_object().unwrap().clone());
    run(s, "solid.revolve", p);
}

fn check_centered(s: &Session, opposed: bool) {
    let state = s.model.state();
    let expected = 30.0 * PI * if opposed { 2.0 } else { 1.0 };
    let volume: f64 = state.bodies.iter().map(|mb| solidcraft_kernel::measure(&mb.body).unwrap().volume).sum();
    assert!((volume - expected).abs() < 0.03, "{volume} vs {expected}");
    for sign in if opposed { vec![1.0, -1.0] } else { vec![1.0] } {
        let body = &state
            .bodies
            .iter()
            .find(|mb| mb.body.classify_point(Vec3::new(sign * 3.0, 5.0, 0.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
            .unwrap()
            .body;
        assert_eq!(body.classify_point(Vec3::new(0.0, 5.0, 3.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert_eq!(body.classify_point(Vec3::new(sign * 3.0 * (PI / 6.0).det_cos(), 5.0, 1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(sign * 3.0 * (PI / 6.0).det_cos(), 5.0, -1.5)).unwrap(), solidcraft_kernel::PointClass::Inside);
        let bounds = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds();
        assert!((bounds.min.z + 2.0 * SQRT_2).abs() < 1e-6, "{bounds:?}");
        assert!((bounds.max.z - 2.0 * SQRT_2).abs() < 1e-6, "{bounds:?}");
        let inner_x = if sign > 0.0 { bounds.min.x } else { -bounds.max.x };
        assert!((inner_x - SQRT_2).abs() < 1e-6, "{bounds:?}");
        let centroid = solidcraft_kernel::measure(body).unwrap().centroid;
        let radial = (2.0 / 3.0) * (64.0 - 8.0) / (16.0 - 4.0);
        let want_x = radial * (PI / 4.0).det_sin() / (PI / 4.0);
        assert!((centroid.x - sign * want_x).abs() < 0.005, "{centroid:?}");
        assert!((centroid.y - 5.0).abs() < 1e-6);
        assert!(centroid.z.abs() < 1e-6);
    }
}

#[test]
fn new_symmetric_revolves_center_material_for_both_axis_signs_and_negative_angles() {
    for sign in [-1.0, 1.0] {
        for angle in ["90 deg", "-90 deg"] {
            let mut s = crate::session();
            profile(&mut s, false);
            turn(&mut s, sign, json!({"angle":angle}));
            assert!(matches!(s.doc.find_feature("Turn").unwrap().kind, FeatureKind::Revolve { convention: RevolveConvention::SketchNormal, .. }));
            check_centered(&s, false);
        }
    }
}

#[test]
fn opposed_profiles_use_independent_sweep_axes() {
    for sign in [-1.0, 1.0] {
        let mut s = crate::session();
        profile(&mut s, true);
        turn(&mut s, sign, json!({}));
        check_centered(&s, true);
    }
}

#[test]
fn two_sided_revolves_use_the_canonical_negative_and_positive_limits() {
    for sign in [-1.0, 1.0] {
        let mut s = crate::session();
        profile(&mut s, false);
        turn(&mut s, sign, json!({"direction":"positive","angle":"60 deg","angle2":"30 deg"}));
        let state = s.model.state();
        let body = &state.bodies[0].body;
        let bounds = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds();
        assert!((bounds.min.x - 1.0).abs() < 1e-6, "{bounds:?}");
        assert!((bounds.max.x - 4.0).abs() < 1e-4);
        assert!((bounds.min.z + 2.0).abs() < 1e-6);
        assert!((bounds.max.z - 2.0 * 3.0f64.sqrt()).abs() < 1e-6);
        assert_eq!(body.classify_point(Vec3::new(3.0, 5.0, 0.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(0.0, 5.0, 3.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        assert!((solidcraft_kernel::measure(body).unwrap().volume - 30.0 * PI).abs() < 0.03);
    }
}

#[test]
fn legacy_missing_convention_keeps_geometry_through_edit_redefine_undo_and_reopen() {
    let mut s = crate::session();
    profile(&mut s, false);
    turn(&mut s, -1.0, json!({"convention":"legacy_axis_start"}));
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    saved["format"] = json!("solidcraft/10");
    for f in saved["features"].as_array_mut().unwrap() {
        f.as_object_mut().unwrap().remove("convention");
    }
    let mut s = crate::session_new(Document::from_json(&saved.to_string()).unwrap());
    let original = s.doc.find_feature("Turn").unwrap().kind.clone();
    let check = |s: &Session| {
        assert_eq!(s.doc.find_feature("Turn").unwrap().kind, original);
        let state = s.model.state();
        let body = &state.bodies[0].body;
        assert_eq!(body.classify_point(Vec3::new(0.0, 5.0, 3.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
        assert_eq!(body.classify_point(Vec3::new(3.0, 5.0, 0.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
        let bounds = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds();
        assert!((bounds.min.x + 2.0 * SQRT_2).abs() < 1e-6);
        assert!((bounds.max.x - 2.0 * SQRT_2).abs() < 1e-6);
        assert!((bounds.min.z - SQRT_2).abs() < 1e-6);
    };
    check(&s);
    let angle_input = s.doc.find_feature("Turn").unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":angle_input,"expression":"60 deg"}));
    let changed = s.model.state();
    assert_eq!(changed.bodies[0].body.classify_point(Vec3::new(1.5, 5.0, 3.0 * 3.0f64.sqrt() / 2.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(changed.bodies[0].body.classify_point(Vec3::new(3.0, 5.0, 0.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
    run(&mut s, "edit.undo", json!({}));
    check(&s);
    run(&mut s, "timeline.edit", json!({"feature":"Turn","set":{"angle":"90 deg"}}));
    check(&s);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":"Turn","command":"solid.revolve","params":{"sketch":"Profile","axis":{"origin":[0,0,0],"dir":[0,-1,0]},"angle":"90 deg","direction":"symmetric","body_name":"Turned"}}),
    );
    check(&s);
    run(&mut s, "timeline.edit", json!({"feature":"Turn","set":{"convention":"sketch_normal"}}));
    check_centered(&s, false);
    run(&mut s, "edit.undo", json!({}));
    check(&s);
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    check(&reopened);
    // A newly authored feature in this migrated document uses current semantics.
    turn(&mut s, -1.0, json!({"name":"NewTurn","body_name":"NewTurned"}));
    assert!(matches!(s.doc.find_feature("NewTurn").unwrap().kind, FeatureKind::Revolve { convention: RevolveConvention::SketchNormal, .. }));
}

#[test]
fn extent_handle_angles_match_new_and_legacy_material() {
    let mut s = crate::session();
    profile(&mut s, false);
    let state = s.model.state();
    let ss = &state.sketches[0];
    let regions = vec![ss.profiles[0].region.clone()];
    for convention in [RevolveConvention::SketchNormal, RevolveConvention::LegacyAxisStart] {
        let extent = solidcraft_doc::revolve_extent_with_convention(
            &state,
            &ss.plane,
            &regions,
            (Vec3::ZERO, -Vec3::Y),
            (FRAC_PI_2, None),
            true,
            None,
            convention,
        )
        .unwrap();
        assert_eq!(extent.rotation_axis, -Vec3::Y);
        assert!((extent.display_start - if convention == RevolveConvention::SketchNormal { -PI / 4.0 } else { PI / 4.0 }).abs() < 1e-12);
        assert!((extent.sweep - FRAC_PI_2).abs() < 1e-12);
    }
}

#[test]
fn symmetric_revolve_preserves_a_translated_rotated_sketch_frame() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"name":"Profile","plane":{"origin":[10,20,30],"x_dir":[0,0,1],"y_dir":[1,0,0]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[4,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":{"origin":[10,20,30],"dir":[-1,0,0]},"angle":"90 deg","direction":"symmetric"}));
    let state = s.model.state();
    let body = &state.bodies[0].body;
    let bounds = body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds();
    assert!(bounds.min.dist(Vec3::new(10.0, 20.0 - 2.0 * SQRT_2, 30.0 + SQRT_2)) < 1e-6, "{bounds:?}");
    assert!(bounds.max.dist(Vec3::new(20.0, 20.0 + 2.0 * SQRT_2, 34.0)) < 1e-4, "{bounds:?}");
    assert_eq!(body.classify_point(Vec3::new(15.0, 20.0, 33.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
    assert_eq!(body.classify_point(Vec3::new(15.0, 23.0, 30.0)).unwrap(), solidcraft_kernel::PointClass::Outside);
    assert!((solidcraft_kernel::measure(body).unwrap().volume - 30.0 * PI).abs() < 0.03);
}

#[test]
fn copied_revolves_keep_their_convention_and_angular_material() {
    for convention in ["sketch_normal", "legacy_axis_start"] {
        let mut s = crate::session();
        profile(&mut s, false);
        turn(&mut s, -1.0, json!({"convention":convention}));
        run(&mut s, "timeline.copy", json!({"features":["Profile","Turn"]}));
        run(&mut s, "timeline.paste", json!({"translate":[0,20,0]}));
        let state = s.model.state();
        let probe = if convention == "sketch_normal" { Vec3::new(3.0, 25.0, 0.0) } else { Vec3::new(0.0, 25.0, 3.0) };
        assert!(state.bodies.iter().any(|mb| mb.body.classify_point(probe).unwrap() == solidcraft_kernel::PointClass::Inside));
        let modes: Vec<_> = s
            .doc
            .features
            .iter()
            .filter_map(|f| if let FeatureKind::Revolve { convention, .. } = f.kind { Some(convention) } else { None })
            .collect();
        assert_eq!(modes.len(), 2);
        assert_eq!(modes[0], modes[1]);
        let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.model.state().bodies.iter().any(|mb| mb.body.classify_point(probe).unwrap() == solidcraft_kernel::PointClass::Inside));
    }
}

#[test]
fn centered_coplanar_cut_uses_the_actual_angular_interval() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"corner":[2,0,-4],"length":2,"width":10,"height":8,"body_name":"Stock"}));
    profile(&mut s, false);
    turn(&mut s, -1.0, json!({"operation":"cut","targets":["Stock"]}));
    let state = s.model.state();
    // Removed sector clipped by x>=2: 10∫[-π/4,π/4](16−4sec²θ)/2 dθ.
    // The sector crosses the whole stock at z=0, leaving two disconnected solids.
    let expected = 200.0 - 40.0 * PI;
    let volumes: Vec<_> = state.bodies.iter().map(|mb| solidcraft_kernel::measure(&mb.body).unwrap().volume).collect();
    let total: f64 = volumes.iter().sum();
    assert!((total - expected).abs() < 0.05, "{volumes:?}: total{total}, expected{expected}");
    assert_eq!(state.bodies.len(), 2);
    assert!(volumes.iter().all(|v| (*v - expected / 2.0).abs() < 0.025));
    let contains = |p| state.bodies.iter().any(|mb| mb.body.classify_point(p).unwrap() == solidcraft_kernel::PointClass::Inside);
    assert!(!contains(Vec3::new(3.0, 5.0, 0.0)));
    assert!(contains(Vec3::new(3.0, 5.0, 3.5)));
    assert!(contains(Vec3::new(3.0, 5.0, -3.5)));
}

#[test]
fn one_sided_and_full_revolves_keep_the_existing_material() {
    for angle in ["90 deg", "360 deg"] {
        for sign in [-1.0, 1.0] {
            for convention in ["legacy_axis_start", "sketch_normal"] {
                let mut s = crate::session();
                profile(&mut s, false);
                turn(&mut s, sign, json!({"angle":angle,"direction":"positive","convention":convention}));
                let state = s.model.state();
                let body = &state.bodies[0].body;
                assert_eq!(body.classify_point(Vec3::new(3.0 / SQRT_2, 5.0, 3.0 / SQRT_2)).unwrap(), solidcraft_kernel::PointClass::Inside);
                assert_eq!(
                    body.classify_point(Vec3::new(-3.0 / SQRT_2, 5.0, -3.0 / SQRT_2)).unwrap() == solidcraft_kernel::PointClass::Inside,
                    angle == "360 deg"
                );
                let expected = if angle == "360 deg" { 120.0 * PI } else { 30.0 * PI };
                assert!((solidcraft_kernel::measure(body).unwrap().volume - expected).abs() < 0.08);
            }
        }
    }
}

#[test]
fn point_targets_use_each_profiles_canonical_axis_for_both_axis_signs() {
    for sign in [-1.0, 1.0] {
        for opposed in [false, true] {
            let mut s = crate::session();
            profile(&mut s, opposed);
            turn(&mut s, sign, json!({"to":[0,5,3]}));
            let state = s.model.state();
            let expected = 30.0 * PI * if opposed { 2.0 } else { 1.0 };
            let volume: f64 = state.bodies.iter().map(|mb| solidcraft_kernel::measure(&mb.body).unwrap().volume).sum();
            assert!((volume - expected).abs() < 0.05, "{volume}");
            assert!(
                state
                    .bodies
                    .iter()
                    .any(|mb| mb.body.classify_point(Vec3::new(3.0 / SQRT_2, 5.0, 3.0 / SQRT_2)).unwrap() == solidcraft_kernel::PointClass::Inside)
            );
            assert!(
                !state
                    .bodies
                    .iter()
                    .any(|mb| mb.body.classify_point(Vec3::new(3.0 / SQRT_2, 5.0, -3.0 / SQRT_2)).unwrap() == solidcraft_kernel::PointClass::Inside)
            );
            assert_eq!(
                state
                    .bodies
                    .iter()
                    .any(|mb| mb.body.classify_point(Vec3::new(-3.0 / SQRT_2, 5.0, 3.0 / SQRT_2)).unwrap() == solidcraft_kernel::PointClass::Inside),
                opposed
            );
            assert!(
                !state
                    .bodies
                    .iter()
                    .any(|mb| mb.body.classify_point(Vec3::new(-3.0 / SQRT_2, 5.0, -3.0 / SQRT_2)).unwrap() == solidcraft_kernel::PointClass::Inside)
            );
        }
    }
}

#[test]
fn an_axis_target_is_an_actionable_atomic_error_for_new_convention() {
    let mut s = crate::session();
    profile(&mut s, false);
    let before = s.doc.to_json();
    let e = s.execute("solid.revolve", &json!({"sketch":"Profile","axis":"Y","to":[0,5,0]})).unwrap_err().to_string();
    assert!(e.contains("target lies on the axis"), "{e}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn a_turn_of_no_size_or_past_a_full_turn_is_refused_saying_a_negative_angle_turns_the_other_way() {
    for angle in ["0 deg", "361 deg", "-361 deg"] {
        let mut s = crate::session();
        profile(&mut s, false);
        let before = s.doc.to_json();
        let e = s.execute("solid.revolve", &json!({"sketch":"Profile","axis":"Y","angle":angle})).unwrap_err().to_string();
        assert!(
            e.contains("the size of the revolve angle must be more than 0 and at most 360°; a negative angle turns the other way"),
            "{angle}: {e}"
        );
        assert_eq!(s.doc.to_json(), before, "{angle}");
    }
}

#[test]
fn curved_targets_keep_only_the_material_before_the_post_for_both_axis_signs() {
    for sign in [-1.0, 1.0] {
        for opposed in [false, true] {
            let mut s = crate::session();
            run(&mut s, "solid.cylinder", json!({"base":[0,14,-5],"radius":4,"height":15,"body_name":"Post"}));
            run(&mut s, "sketch.create", json!({"name":"Profile","plane":"XZ"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[15,5]}));
            if opposed {
                run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-15,0],"p1":[-10,5]}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":{"origin":[0,0,0],"dir":[0,0,sign]},"to":[4,14,2],"body_name":"Arc"}));
            let state = s.model.state();
            let post = &state.body("Post").unwrap().body;
            let arcs: Vec<_> = state.bodies.iter().filter(|mb| mb.name != "Post").collect();
            assert_eq!(arcs.len(), if opposed { 2 } else { 1 });
            for side in if opposed { vec![1.0, -1.0] } else { vec![1.0] } {
                let probe = Vec3::new(side * 12.0 * (PI / 6.0).det_cos(), 6.0, -2.5);
                let arc = &arcs.iter().find(|mb| mb.body.classify_point(probe).unwrap() == solidcraft_kernel::PointClass::Inside).unwrap().body;
                assert_eq!(
                    arc.classify_point(Vec3::new(-side * 12.0 * (PI / 6.0).det_cos(), 6.0, -2.5)).unwrap(),
                    solidcraft_kernel::PointClass::Outside
                );
                assert_eq!(
                    arc.classify_point(Vec3::new(side * 12.0 * (PI / 6.0).det_cos(), -6.0, -2.5)).unwrap(),
                    solidcraft_kernel::PointClass::Outside
                );
                let full = PI * (225.0 - 100.0) * 5.0;
                let angle = solidcraft_kernel::measure(arc).unwrap().volume / full * 360.0;
                assert!(angle > 60.0 && angle < 90.0, "{angle}");
                let overlap = solidcraft_kernel::boolean(arc, post, solidcraft_kernel::BoolOp::Intersect).unwrap();
                assert!(overlap.is_none_or(|b| solidcraft_kernel::measure(&b).unwrap().volume < 1e-3));
            }
        }
    }
}

/// The construction-axis points of a feature's JSON moved along x by `dx`.
fn shift_points(v: &mut Value, dx: f64) {
    match v {
        Value::Array(a) if a.len() == 3 && a.iter().all(Value::is_number) => a[0] = json!(a[0].as_f64().unwrap() + dx),
        Value::Array(a) => a.iter_mut().for_each(|x| shift_points(x, dx)),
        Value::Object(o) => o.values_mut().for_each(|x| shift_points(x, dx)),
        _ => {}
    }
}

/// A construction axis picked as the revolve axis (#2885, #4506) is saved by name, survives
/// saving and opening, and the revolve follows the axis when it is edited.
#[test]
fn construction_axis_revolve_follows_the_axis() {
    let mut s = crate::session();
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,30,0]},"name":"Axis1"}));
    profile(&mut s, false);
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":"Axis1","angle":"180 deg","operation":"new","profiles":[0],"name":"Turn"}));
    let turn = s.doc.find_feature("Turn").unwrap();
    assert!(
        matches!(&turn.kind, FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::Construction { feature }, .. } if *feature == s.doc.find_feature("Axis1").unwrap().id)
    );
    let reopened = Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.find_feature("Turn").unwrap().kind, turn.kind);
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    assert!((volume(&s) - 60.0 * PI).abs() < 0.05);
    assert!((volume(&crate::session_new(reopened)) - 60.0 * PI).abs() < 0.05);
    // Moving the axis 1 mm away from the profile widens the ring: radii 3 to 5 instead of 2 to 4.
    let mut axis = serde_json::to_value(s.doc.find_feature("Axis1").unwrap()).unwrap();
    let def = if axis.get("def").is_some() { axis.get_mut("def") } else { axis.pointer_mut("/kind/def") }.unwrap();
    shift_points(def, -1.0);
    let set = if axis.get("def").is_some() { json!({"def": axis["def"]}) } else { json!({"kind": {"def": axis["kind"]["def"]}}) };
    run(&mut s, "timeline.edit", json!({"feature":"Axis1","set":set}));
    assert!((volume(&s) - 80.0 * PI).abs() < 0.05, "{}", volume(&s));
}

/// A revolve finds its construction axis among the features before it, so moving the axis
/// behind the revolve breaks it, and moving it back mends it, at once (#9544).
#[test]
fn construction_axis_moved_behind_its_revolve_and_back() {
    let mut s = crate::session();
    run(&mut s, "construct.axis.two_points", json!({"a":{"point":[0,0,0]},"b":{"point":[0,30,0]},"name":"Axis1"}));
    profile(&mut s, false);
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":"Axis1","angle":"180 deg","operation":"new","profiles":[0],"name":"Turn"}));
    let error = s.execute("timeline.reorder", &json!({"feature":"Axis1","position":2})).unwrap_err().to_string();
    assert!(error.contains("moving Axis1 there breaks Turn"), "{error}");
    assert_eq!(s.doc.features[0].name, "Axis1");
    let moved = run(&mut s, "timeline.reorder", json!({"feature":"Axis1","position":2,"allow_errors":true}));
    assert_eq!(moved["broken"][0]["feature"], "Turn", "{moved}");
    let turn = s.doc.find_feature("Turn").unwrap().id;
    let error = |s: &Session| s.model.result(turn).and_then(|r| r.error.clone());
    assert!(error(&s).is_some_and(|e| e.contains("Axis1")), "{:?}", error(&s));
    assert!(s.model.state().bodies.is_empty());
    // Moved back, the revolve finds its axis again.
    run(&mut s, "timeline.reorder", json!({"feature":"Axis1","position":0}));
    assert_eq!(error(&s), None);
    assert!((solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume - 60.0 * PI).abs() < 0.05);
}

/// A revolve turns its own way, by its direction option, so Reverse direction on its construction
/// axis (#30164) leaves it as it was: in both conventions, the legacy one starting a symmetric
/// turn about the signed axis too.
#[test]
fn reversing_the_construction_axis_leaves_a_revolve_as_it_was() {
    for convention in ["sketch_normal", "legacy_axis_start"] {
        let mut s = crate::session();
        let axis = json!({"a":{"point":[0,0,0]},"b":{"point":[0,-30,0]}});
        run(&mut s, "construct.axis.two_points", json!({"a":axis["a"],"b":axis["b"],"name":"Axis1"}));
        profile(&mut s, false);
        run(
            &mut s,
            "solid.revolve",
            json!({"sketch":"Profile","axis":"Axis1","angle":"90 deg","direction":"symmetric","operation":"new","name":"Turn","body_name":"Turned","convention":convention}),
        );
        let bounds = |s: &Session| {
            let state = s.model.state();
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{convention}: {:?}", s.model.results);
            state.bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap().bounds()
        };
        let before = bounds(&s);
        let mut reversed = axis.clone();
        reversed["reverse"] = json!(true);
        run(&mut s, "timeline.redefine", json!({"feature":"Axis1","command":"construct.axis.two_points","params":reversed}));
        assert!(matches!(s.doc.find_feature("Axis1").unwrap().kind, FeatureKind::ConstructionAxis { reverse: true, .. }));
        let after = bounds(&s);
        assert!((after.min - before.min).len() < 1e-6 && (after.max - before.max).len() < 1e-6, "{convention}: {before:?} vs {after:?}");
    }
}

/// In the active component: a point `P` at `x`, an axis `Axis1` through it along y, and a half
/// turn about the axis of the rectangle 2 to 4 mm beside it (60π mm³ when it turns about its own
/// axis). The revolve's id.
fn turn_about_own_axis(s: &mut Session, x: f64) -> u64 {
    run(s, "construct.point.vertex", json!({"point":{"point":[x,0,0]},"name":"P"}));
    run(s, "construct.axis.two_points", json!({"a":{"construct_point":"P"},"b":{"point":[x,30,0]},"name":"Axis1"}));
    let sketch = run(s, "sketch.create", json!({"name":"Profile","plane":"XY"}))["sketch"].as_u64().unwrap();
    run(s, "sketch.rectangle.two_point", json!({"p0":[x + 2.0,0],"p1":[x + 4.0,10]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.revolve", json!({"sketch":sketch,"axis":"Axis1","angle":"180 deg","operation":"new","profiles":[0]}))["feature"].as_u64().unwrap()
}

/// The volume of each component's bodies, by component.
fn volumes(s: &Session) -> std::collections::BTreeMap<u64, f64> {
    let mut out = std::collections::BTreeMap::new();
    for b in &s.model.state().bodies {
        *out.entry(b.component).or_insert(0.0) += solidcraft_kernel::measure(&b.body).unwrap().volume;
    }
    out
}

/// Each component holds a point and an axis of the same name, at different places (#11258).
/// Each revolve turns about the axis of its own component, built on the point of its own
/// component: after a rebuild, and after saving and opening.
#[test]
fn each_component_turns_about_its_own_axis_of_a_shared_name() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name":"A"}))["component"].as_u64().unwrap();
    turn_about_own_axis(&mut s, 0.0);
    // B is a child of A: a component and its parent may hold the same names too.
    let b = run(&mut s, "component.create", json!({"name":"B","parent":a}))["component"].as_u64().unwrap();
    turn_about_own_axis(&mut s, 50.0);
    let check = |s: &Session| {
        let v = volumes(s);
        assert_eq!(v.len(), 2, "{v:?}");
        for c in [a, b] {
            assert!((v[&c] - 60.0 * PI).abs() < 0.05, "component {c}: {v:?}");
        }
    };
    check(&s);
    run(&mut s, "timeline.compute_all", json!({}));
    check(&s);
    check(&Session::new(Document::from_json(&s.doc.to_json()).unwrap()));
}

/// Renaming one component's axis leaves each revolve on its own component's axis: the revolve
/// keeps the axis by its id (#11258, #28953).
#[test]
fn renaming_one_components_axis_leaves_the_other_components_revolve_on_its_own() {
    let mut s = Session::default();
    let a = run(&mut s, "component.create", json!({"name":"A"}))["component"].as_u64().unwrap();
    let turn_a = turn_about_own_axis(&mut s, 0.0);
    let axis_a = s.doc.features.iter().find(|f| f.component == a && f.name == "Axis1").unwrap().id;
    let b = run(&mut s, "component.create", json!({"name":"B","parent":0}))["component"].as_u64().unwrap();
    let turn_b = turn_about_own_axis(&mut s, 50.0);
    run(&mut s, "timeline.rename", json!({"feature":axis_a,"name":"AxisA"}));
    let axis_of = |s: &Session, id: u64| match &s.doc.feature(id).unwrap().kind {
        FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::Construction { feature }, .. } => s.doc.feature_label(feature.0),
        other => panic!("{other:?}"),
    };
    assert_eq!(axis_of(&s, turn_a), "AxisA");
    assert_eq!(axis_of(&s, turn_b), "Axis1");
    let check = |s: &Session| {
        let v = volumes(s);
        for c in [a, b] {
            assert!((v[&c] - 60.0 * PI).abs() < 0.05, "component {c}: {v:?}");
        }
    };
    check(&s);
    run(&mut s, "timeline.compute_all", json!({}));
    check(&s);
    let reopened = Session::new(Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(axis_of(&reopened, turn_a), "AxisA");
    check(&reopened);
}

/// The two vertical sides of one rectangle are different axes. A two-point rectangle numbers
/// the max-x side and the min-x side separately; a 120° revolve about each must contain a point
/// swept about that side and not the point swept about the other (#7452).
#[test]
fn rectangle_revolve_about_its_right_edge_differs_from_its_left() {
    for (axis_x, sample_x) in [(30.0, 10.5), (10.0, 29.5)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"name": "Profile", "plane": "XY"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [30, 10]}));
        let id = vertical_line(&s, axis_x);
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": id, "angle": "120 deg", "operation": "new"}));
        let body = &s.model.state().bodies[0].body;
        let on_edge = lift_xy(axis_x, sample_x);
        let on_other = lift_xy(if axis_x > 20.0 { 10.0 } else { 30.0 }, if sample_x < 20.0 { 29.5 } else { 10.5 });
        assert!(body.classify_point(on_edge).unwrap() == solidcraft_kernel::PointClass::Inside, "axis x={axis_x} ({id}) should contain {on_edge:?}");
        assert!(
            body.classify_point(on_other).unwrap() != solidcraft_kernel::PointClass::Inside,
            "axis x={axis_x} ({id}) should not contain the other edge's probe {on_other:?}"
        );
    }
}

fn vertical_line(s: &Session, x: f64) -> String {
    let sk = s.doc.sketch(s.active_sketch.expect("sketch")).expect("sketch");
    sk.curves
        .iter()
        .find_map(|c| {
            let solidcraft_sketch::CurveKind::Line { a, b } = c.kind else { return None };
            let (pa, pb) = (sk.point(a)?, sk.point(b)?);
            ((pa.x - x).abs() < 1e-9 && (pb.x - x).abs() < 1e-9).then(|| c.id.clone())
        })
        .unwrap_or_else(|| panic!("no vertical line at x={x}"))
}

/// `(point_x, 5, 0)` rotated 80° about `x = axis_x` toward +Z, the sketch-normal sense on XY.
fn lift_xy(axis_x: f64, point_x: f64) -> Vec3 {
    let dx = point_x - axis_x;
    let t = 80.0_f64.to_radians();
    Vec3::new(axis_x + dx * t.det_cos(), 5.0, dx.abs() * t.det_sin())
}

#[test]
fn construction_axis_revolve_rejects_invalid_axes_atomically() {
    for (a, b, message) in [
        ([0, 0, 0], [0, 0, 30], "does not lie in the sketch plane"),
        ([0, 0, 1], [0, 30, 1], "does not lie in the sketch plane"),
        ([3, 0, 0], [3, 30, 0], "profile crosses the revolve axis"),
    ] {
        let mut s = crate::session();
        run(&mut s, "construct.axis.two_points", json!({"a":{"point":a},"b":{"point":b},"name":"Axis1"}));
        profile(&mut s, false);
        let before = s.doc.to_json();
        let error =
            s.execute("solid.revolve", &json!({"sketch":"Profile","axis":"Axis1","angle":"180 deg","operation":"new"})).unwrap_err().to_string();
        assert!(error.contains(message), "{error}");
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().bodies.is_empty());
    }
}

#[test]
fn world_axis_from_timeline_inspect_round_trips() {
    for (axis, radial, axial) in [("X", Vec3::Y, Vec3::X), ("Y", Vec3::X, Vec3::Y), ("Z", Vec3::X, Vec3::Z)] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"name":"Profile","plane":{"origin":[0,0,0],"x_dir":radial,"y_dir":axial}}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[4,10]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":axis,"angle":"90 deg","operation":"new","name":"Turn"}));
        let inspected = run(&mut s, "timeline.inspect", json!({"feature":"Turn"}));
        let stored_axis = inspected["definition"]["axis"].clone();
        assert_eq!(stored_axis, json!({"type":"world","axis":axis}));
        let original = s.doc.find_feature("Turn").unwrap().kind.clone();
        let original_measure = solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.state().bodies.is_empty());

        run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":stored_axis,"angle":"90 deg","operation":"new","name":"Turn"}));
        assert_eq!(s.doc.find_feature("Turn").unwrap().kind, original);
        let state = s.model.state();
        assert_eq!(state.bodies.len(), 1);
        let measure = solidcraft_kernel::measure(&state.bodies[0].body).unwrap();
        // A quarter of an annular cylinder: pi * (4^2 - 2^2) * 10 / 4.
        assert!((measure.volume - 30.0 * PI).abs() < 0.03, "{axis}: {}", measure.volume);
        assert!((measure.volume - original_measure.volume).abs() < 1e-6);
        assert!(measure.centroid.dist(original_measure.centroid) < 1e-6);
    }
}

#[test]
fn invalid_world_axis_objects_are_rejected_atomically() {
    let mut s = crate::session();
    profile(&mut s, false);
    let before = s.doc.to_json();
    for axis in [
        json!({"type":"world"}),
        json!({"type":"world","axis":null}),
        json!({"type":"world","axis":1}),
        json!({"type":"world","axis":[0,1,0]}),
        json!({"type":"world","axis":{}}),
        json!({"type":"world","axis":""}),
        json!({"type":"world","axis":"x"}),
        json!({"type":"world","axis":"y"}),
        json!({"type":"world","axis":"z"}),
        json!({"type":"world","axis":"W","dir":[0,1,0]}),
    ] {
        let error = s.execute("solid.revolve", &json!({"sketch":"Profile","axis":axis,"angle":"90 deg","operation":"new"})).unwrap_err();
        let message = error.to_string();
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{axis}: {message}");
        assert!(message.contains("world axis") && message.contains("X, Y or Z"), "{axis}: {message}");
        assert_eq!(s.doc.to_json(), before);
        assert!(s.model.state().bodies.is_empty());
    }
}

#[test]
fn explicit_axis_origin_takes_expressions_and_follows_parameters() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    profile(&mut s, false);
    let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().bodies[0].body).unwrap().volume;
    let axis = json!({"origin": ["W / 2 - 20", 0, 0], "dir": [0, 1, 0]});
    run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": axis, "name": "Turn", "operation": "new"}));
    // W / 2 - 20 is 0 mm: radii 2 to 4 about x = 0.
    assert!((volume(&s) - 120.0 * PI).abs() < 0.2, "{}", volume(&s));
    let FeatureKind::Revolve { axis: solidcraft_doc::AxisRef::Line { origin, .. }, .. } = &s.doc.find_feature("Turn").unwrap().kind else {
        panic!("not a line axis");
    };
    assert_eq!(origin[0].as_str(), "W / 2 - 20");
    let reopened = Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.find_feature("Turn").unwrap().kind, s.doc.find_feature("Turn").unwrap().kind);
    // Moving the axis follows W: the origin is at x = 1, so the radii are 1 to 3.
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "42 mm"}));
    assert!((volume(&s) - 80.0 * PI).abs() < 0.2, "{}", volume(&s));
}

#[test]
fn explicit_axis_refuses_an_origin_or_dir_it_cannot_read() {
    let mut s = crate::session();
    profile(&mut s, false);
    let before = s.doc.to_json();
    for axis in [
        json!({"origin": ["no_such_parameter", 0, 0], "dir": [0, 1, 0]}),
        json!({"origin": ["1 +", 0, 0], "dir": [0, 1, 0]}),
        json!({"origin": [0, 0], "dir": [0, 1, 0]}),
        json!({"origin": [null, 0, 0], "dir": [0, 1, 0]}),
        json!({"origin": [0, 0, 0], "dir": ["W", 1, 0]}),
    ] {
        let error = s.execute("solid.revolve", &json!({"sketch": "Profile", "axis": axis, "operation": "new"})).unwrap_err();
        assert!(matches!(error, crate::EngineError::BadParams { .. }), "{axis}: {error}");
        assert!(!error.to_string().contains("sketch plane"), "{axis}: {error}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn surface_revolve_axis_origin_follows_a_parameter() {
    let mut s = crate::session();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
    profile(&mut s, false);
    let axis = json!({"origin": ["W / 2 - 20", 0, 0], "dir": [0, 1, 0]});
    run(&mut s, "surface.revolve", json!({"sketch": "Profile", "axis": axis, "name": "Wall"}));
    let min_x = |s: &Session| s.model.state().bodies[0].body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap().bounds().min.x;
    // W / 2 - 20 is 0 mm: the profile (x from 2 to 4) sweeps out to x = -4.
    assert!((min_x(&s) + 4.0).abs() < 0.05, "{}", min_x(&s));
    run(&mut s, "parameters.change", json!({"name": "W", "expression": "42 mm"}));
    // The axis is at x = 1: the farthest point is 3 from it.
    assert!((min_x(&s) + 2.0).abs() < 0.05, "{}", min_x(&s));
    let reopened = Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.find_feature("Wall").unwrap().kind, s.doc.find_feature("Wall").unwrap().kind);
}

#[test]
fn a_parameter_driven_axis_origin_names_revolve_faces_as_the_numeric_origin_does() {
    let names = |origin: Value| {
        let mut s = crate::session();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "40 mm"}));
        profile(&mut s, false);
        run(&mut s, "solid.revolve", json!({"sketch": "Profile", "axis": {"origin": origin, "dir": [0, 1, 0]}, "operation": "new"}));
        solidcraft_doc::naming::face_names(&s.model.state().bodies[0]).to_vec()
    };
    let numeric = names(json!([20, 0, 0]));
    assert!(numeric.iter().all(|n| !n.contains(":face:")), "index names: {numeric:?}");
    assert_eq!(names(json!(["W / 2", 0, 0])), numeric);
}

#[test]
fn symmetric_revolve_of_arc_about_tilted_offset_axis_is_valid() {
    let mut s = crate::session();
    run(&mut s, "diagnostics.validation", json!({"mode":"each_feature"}));
    run(&mut s, "sketch.create", json!({"name":"Profile","plane":"XY"}));
    run(&mut s, "sketch.arc.center_point", json!({"center":[-2,-5],"start":[-1.5,-5],"sweep":180}));
    run(&mut s, "sketch.line", json!({"points":[[-2.5,-5],[-1.5,-5]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch":"Profile","axis":{"origin":[60,0,0],"dir":[-1e-9,1,0]},"angle":"60 deg","direction":"symmetric","operation":"new"}),
    );
    assert_eq!(s.model.state().bodies.len(), 1);
}

/// #2667: the semicircular profile consists of two arcs with a common centre,
/// and its diameter lies on a translated revolution axis.
#[test]
fn a_translated_split_half_disc_revolves_to_a_sphere() {
    let mut s = crate::session();
    let h = 7.0 / SQRT_2;
    run(&mut s, "sketch.create", json!({"name":"Profile","plane":{"origin":[5,8,11],"x_dir":[1,0,0],"y_dir":[0,0,1]}}));
    run(&mut s, "sketch.line", json!({"points":[[0,-7],[0,7]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[0,-7],"through":[h,-h],"end":[7,0]}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[7,0],"through":[h,h],"end":[0,7]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch":"Profile","axis":{"origin":[5,8,11],"dir":[0,0,1]},"angle":"360 deg","operation":"new","body_name":"Ball"}),
    );
    let result = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(result["body_count"], 1, "{result}");
    let b = &result["bodies"][0];
    assert_eq!(b["closed"], true, "{b}");
    assert!((b["volume_mm3"].as_f64().unwrap() - 4.0 * PI * 7.0_f64.det_powi(3) / 3.0).abs() < 1e-6, "{b}");
    assert!((b["area_mm2"].as_f64().unwrap() - 4.0 * PI * 49.0).abs() < 1e-6, "{b}");
    for (i, (lo, hi, c)) in [(-2.0, 12.0, 5.0), (1.0, 15.0, 8.0), (4.0, 18.0, 11.0)].into_iter().enumerate() {
        assert!((b["bbox"]["min"][i].as_f64().unwrap() - lo).abs() < 1e-6, "{b}");
        assert!((b["bbox"]["max"][i].as_f64().unwrap() - hi).abs() < 1e-6, "{b}");
        assert!((b["center_of_mass"][i].as_f64().unwrap() - c).abs() < 1e-6, "{b}");
    }
}

/// The volume of a body from its exact faces.
fn exact_volume(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(body).unwrap_or_else(|| panic!("no body {body}")).body).unwrap().volume
}

/// #10627: a rectangle revolved a full turn about one of its own edges came out with the flat
/// faces square to the axis in three 120° pieces each (one could not be extruded). A 3 x 2
/// rectangle turned about its 2 mm edge is a cylinder of radius 3 and height 2: one cylindrical
/// face and two whole flat discs, 3 faces in all, volume π 3² 2 = 18π.
#[test]
fn a_rectangle_revolved_about_its_own_edge_has_whole_flat_ends() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"name": "Profile", "plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [3, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.revolve",
        json!({"sketch": "Profile", "axis": {"origin": [0, 0, 0], "dir": [0, 1, 0]}, "angle": "360 deg", "body_name": "Disc"}),
    );
    let body = s.model.state().body("Disc").unwrap().body.clone();
    assert_eq!(body.face_count(), 3, "a cylinder and two whole discs");
    let flat = (0..body.face_count()).filter(|&f| body.planar_face(f).is_some()).count();
    assert_eq!(flat, 2);
    let v = exact_volume(&s, "Disc");
    assert!((v - 18.0 * PI).abs() < 1e-6 * 18.0 * PI, "{v}");
}

/// #11395: a profile of a 10-point control spline closed by three lines on XY, revolved 30°
/// about the line x = 22 along Y, was refused by the kernel's check on one side (+30°) and built
/// on the other (-30°). Both build now, and they are mirror images across the sketch plane: the
/// same volume, one from z = 0 to 16.5 and the other from -16.5 to 0. 16.5 = 33 sin 30°, where
/// 33 is the profile's farthest reach from the axis (its edge at x = 55).
#[test]
fn a_spline_profile_revolves_30_degrees_either_way() {
    let points = json!([
        [35.46267, 3.209898],
        [35.885974082, 3.697465559],
        [36.737959123, 4.668090923],
        [38.034343336, 6.107401074],
        [39.35003709, 7.529420389],
        [40.687112843, 8.930859476],
        [42.04410801, 10.313833994],
        [43.419693491, 11.676921993],
        [44.793190613, 13.044276759],
        [46.113582154, 14.461190922]
    ]);
    let mut volumes = Vec::new();
    for angle in ["30", "-30"] {
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.spline.control_point", json!({"points": points}));
        run(&mut s, "sketch.line", json!({"points": [[46.113582154, 14.461190922], [55, 14.461190922], [55, 3.209898], [35.46267, 3.209898]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": {"origin": [22, 0, 0], "dir": [0, 1, 0]}, "angle": angle, "body_name": "R"}));
        let st = s.model.state();
        let body = &st.body("R").unwrap().body;
        assert!(body.validity().is_empty(), "{angle}: {:?}", body.validity());
        let bounds = s.world_state().unwrap().body("R").unwrap().mesh().bounds();
        let (low, high) = if angle == "30" { (0.0, 16.5) } else { (-16.5, 0.0) };
        assert!((bounds.min.z - low).abs() < 1e-6 && (bounds.max.z - high).abs() < 1e-6, "{angle}: z {}..{}", bounds.min.z, bounds.max.z);
        volumes.push(exact_volume(&s, "R"));
    }
    assert!((volumes[0] - volumes[1]).abs() < 1e-6 * volumes[1], "mirror images: {volumes:?}");
}

/// #11830: a 90° revolve about X of a closed profile made of a 12-point fit spline on an ellipse
/// quadrant (a = 100 along X, b = 80) and two lines was refused by the kernel's check ("Bad
/// NonMonotonic CPts") when the second fit point stood out of line (y 33.8 instead of 11.4). It
/// builds now. The exact ellipse quadrant turned 90° about X is a quarter of a half spheroid:
/// (π/2) / (2π) · (2/3) π a b² = (π/6) · 100 · 80² = 335103.2 mm³. The control (all points on the
/// ellipse) is that within 0.1 %; the out-of-line point only adds a bump near x = 99, so that
/// body is a little larger than the control and still within 1 % of the spheroid's quarter.
#[test]
fn a_fit_spline_profile_with_an_out_of_line_point_revolves() {
    let spheroid = PI / 6.0 * 100.0 * 80.0 * 80.0;
    let tail = json!([
        [95.9493, 22.5386],
        [90.9632, 33.2332],
        [84.1254, 43.2513],
        [75.575, 52.3889],
        [65.4861, 60.46],
        [54.0641, 67.3003],
        [41.5415, 72.7706],
        [28.1733, 76.7594],
        [14.2315, 79.1857],
        [0.0, 80.0]
    ]);
    let mut volumes = Vec::new();
    for second in [11.3852, 33.8079] {
        let mut points = vec![json!([100.0, 0.0]), json!([98.9821, second])];
        points.extend(tail.as_array().unwrap().iter().cloned());
        let mut s = crate::session();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": points}));
        run(&mut s, "sketch.line", json!({"points": [[0.0, 80.0], [0, 0], [100.0, 0.0]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"sketch": "S", "axis": "X", "operation": "new", "name": "F", "body_name": "A", "angle": "90 deg"}));
        let body = s.model.state().body("A").unwrap().body.clone();
        assert!(body.validity().is_empty(), "second point y {second}: {:?}", body.validity());
        volumes.push(exact_volume(&s, "A"));
    }
    let (control, bumped) = (volumes[0], volumes[1]);
    assert!((control - spheroid).abs() < 1e-3 * spheroid, "control {control} vs {spheroid}");
    assert!(bumped > control && (bumped - spheroid).abs() < 1e-2 * spheroid, "{bumped} vs control {control}");
}

// Refs #11763: two separately drawn rectangles share the axis and the step.
#[test]
fn stacked_rectangles_revolve_with_one_annular_step_face() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Stack"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[10,0],[10,5],[0,5]],"closed":true}));
    run(&mut s, "sketch.line", json!({"points":[[0,5],[5,5],[5,15],[0,15]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Stack","axis":"Z","angle":"360 deg","operation":"new"}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    // Two cylindrical walls, two end discs and one annulus at the step.
    assert_eq!(body.face_count(), 5);
    assert_eq!((0..body.face_count()).filter(|&f| body.planar_face(f).is_some()).count(), 3);
    // R10 x 5 plus R5 x 10: pi * (100*5 + 25*10) = 750*pi mm³.
    let volume = solidcraft_kernel::measure(body).unwrap().volume;
    assert!((volume - 750.0 * PI).abs() < 0.01, "{volume}");
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["bodies"][0]["closed"], true);
}

// Refs #2673: the two quarter-circle caps meet the straight side continuously.
#[test]
fn yz_three_point_arc_pill_revolves_to_a_capsule() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane":"YZ","name":"Pill"}));
    run(&mut s, "sketch.line", json!({"points":[[0,-200],[0,200]],"ids":["axis_side"]}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[0,200],"through":[70.71067811865476,170.71067811865476],"end":[100,100]}));
    run(&mut s, "sketch.line", json!({"points":[[100,100],[100,-100]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start":[100,-100],"through":[70.71067811865476,-170.71067811865476],"end":[0,-200]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Pill","axis":{"origin":[0,0,0],"dir":[0,0,1]},"angle":360}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.bodies[0].body;
    // Cylinder r=100, h=200 plus a sphere r=100, in cubic millimetres.
    let expected = PI * cad_geom::det::powi(100.0_f64, 2) * 200.0 + 4.0 * PI * cad_geom::det::powi(100.0_f64, 3) / 3.0;
    let measured = solidcraft_kernel::measure(body).unwrap();
    assert!((measured.volume - expected).abs() < 0.01, "{} vs {expected}", measured.volume);
}

/// A wire with a curved far end and a ring round its near end: whether they touch is found at the
/// near end, in few of the kernel's checks for a stop, whatever the far end is made of (#46066).
#[test]
fn a_ring_finds_the_wires_it_touches_without_searching_their_far_ends() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.line", json!({"points": [[20, 0], [60, 0], [75, 12]]}));
    run(&mut s, "sketch.spline.fit_point", json!({"points": [[75, 12], [82, 22], [84, 34], [78, 46]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.pipe", json!({"path_sketch": 1, "path": ["l1", "l2", "s1"], "diameter": 2, "body_name": "Wire"}));
    run(&mut s, "sketch.create", json!({"plane": "XZ"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [18, -3], "p1": [26, 3]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis": "Z", "angle": "360 deg", "body_name": "Ring"}));
    let state = s.model.state();
    let (wire, ring) = (&state.body("Wire").unwrap().body, &state.body("Ring").unwrap().body);
    let (touch, spent) = solidcraft_kernel::within_polls(256, || wire.meets(ring));
    assert!(!spent, "the search went on past the ring");
    assert!(touch.unwrap());
}
