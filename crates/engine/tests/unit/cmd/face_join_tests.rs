//! #226: a face's outward extrusion must not join an assembly neighbour it only touches.
#![allow(clippy::unwrap_used, clippy::panic)]

use crate::Session;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_doc::{Document, FeatureKind};
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

fn assembly(cap_first: bool) -> Session {
    let mut s = crate::session();
    let wall = json!({"length":40,"width":30,"height":20,"body_name":"Wall"});
    let cap = json!({"corner":[0,0,20],"length":40,"width":30,"height":5,"body_name":"Cap"});
    for params in if cap_first { [cap, wall] } else { [wall, cap] } {
        run(&mut s, "solid.box", params);
    }
    s
}

fn check_wall(s: &Session, count: usize) {
    assert!(s.model.results.iter().all(|result| result.error.is_none() && result.warning.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert_eq!(state.bodies.len(), count);
    let wall = state.body("Wall").unwrap();
    let measure = solidcraft_kernel::measure(&wall.body).unwrap();
    assert!((measure.volume - 30_000.0).abs() < 1e-6, "{measure:?}");
    assert!(measure.bbox.max.dist(Vec3::new(50.0, 30.0, 20.0)) < 1e-9);
    assert_eq!(wall.body.classify_point(Vec3::new(49.0, 15.0, 10.0)).unwrap(), solidcraft_kernel::PointClass::Inside);
    let cap = solidcraft_kernel::measure(&state.body("Cap").unwrap().body).unwrap();
    assert!((cap.volume - 6000.0).abs() < 1e-6);
    assert!(cap.bbox.max.dist(Vec3::new(40.0, 30.0, 25.0)) < 1e-9);
}

#[test]
fn face_join_and_press_pull_leave_the_edge_touching_cap_in_either_body_order() {
    let bases = [assembly(true), assembly(false)];
    let combos = [(0, "join"), (0, "auto"), (0, "press_pull"), (1, "join"), (1, "auto"), (1, "press_pull")];
    crate::run_parallel(combos.len(), |i| {
        let (bi, operation) = combos[i];
        let mut s = bases[bi].scratch();
        let before = s.model.state();
        let params = json!({"face":[40,15,10],"distance":10,"operation":operation});
        let command = if operation == "press_pull" { "solid.press_pull" } else { "solid.extrude" };
        let result = run(&mut s, command, params);
        assert_eq!(result["changed_bodies"], json!(["Wall"]));
        assert_eq!(result["removed_bodies"], json!([]));
        assert!(s.model.state().body("Cap").unwrap().body.same(&before.body("Cap").unwrap().body));
        check_wall(&s, 2);
        let saved = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.state().body("Wall").unwrap().body.same(&before.body("Wall").unwrap().body));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), saved);
        check_wall(&crate::session_new(Document::from_json(&saved).unwrap()), 2);
    });
}

#[test]
fn press_pull_selects_either_body_at_a_shared_flat_face() {
    let mut base = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    run(&mut base, "solid.box", json!({"length":20,"width":20,"height":20,"corner":[0,0,0]}));
    run(&mut base, "solid.split_body", json!({"body":"Body1","plane":{"origin":[0,0,10],"normal":[0,0,1]}}));
    let mut combos = Vec::new();
    for (key, both) in [("body", false), ("face_body", false), ("body", true)] {
        for selected in ["Body1", "Body1 (1)"] {
            for distance in [-5, 5] {
                combos.push((key, both, selected, distance));
            }
        }
    }
    crate::run_parallel(combos.len(), |i| {
        let (key, both, selected, distance) = combos[i];
        let mut s = base.scratch();
        s.param_check = crate::schema::ParamCheck::Strict;
        let before = s.model.state();
        let mut params = json!({"face":[10,10,10],"distance":distance});
        params[key] = json!(selected);
        if both {
            params["face_body"] = json!(if selected == "Body1" { "Body1 (1)" } else { "Body1" });
        }
        let result = run(&mut s, "solid.press_pull", params);
        assert_eq!(result["changed_bodies"], json!([selected]));
        let check = |s: &Session| {
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 2);
            for body in &state.bodies {
                let expected = if body.name == selected { 4000.0 + 400.0 * f64::from(distance) } else { 4000.0 };
                let measure = solidcraft_kernel::measure(&body.body).unwrap();
                assert!((measure.volume - expected).abs() < 1e-6, "{key} {selected} {distance}: {measure:?}");
            }
        };
        check(&s);
        let other = before.bodies.iter().find(|body| body.name != selected).unwrap();
        assert!(s.model.state().body(&other.name).unwrap().body.same(&other.body));
        let saved = s.doc.to_json();
        run(&mut s, "edit.undo", json!({}));
        assert!(s.model.state().body(selected).unwrap().body.same(&before.body(selected).unwrap().body));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.to_json(), saved);
        check(&s);
        check(&crate::session_new(Document::from_json(&saved).unwrap()));
    });
}

#[test]
fn press_pull_reports_ambiguous_or_unknown_flat_face_bodies_without_changes() {
    let mut s = assembly(false);
    let before = s.doc.to_json();
    for selector in [None, Some("body"), Some("face_body")] {
        let mut params = json!({"face":[20,15,20],"distance":5});
        if let Some(key) = selector {
            params[key] = json!("Missing");
        }
        let error = s.execute("solid.press_pull", &params).unwrap_err();
        let crate::EngineError::BadParams { cmd, msg } = error else { panic!("{error}") };
        assert_eq!(cmd, "solid.press_pull");
        assert!(msg.contains(if selector.is_some() { "Missing" } else { "face_body" }), "{msg}");
        assert_eq!(s.doc.to_json(), before);
    }
}

#[test]
fn face_join_respects_explicit_targets_and_participants() {
    for key in ["targets", "participants"] {
        for all in [false, true] {
            let mut s = assembly(!all);
            let mut params = json!({"face":[40,15,10],"distance":10,"operation":"join"});
            // Joining the wall first permits the cap's full base face to join afterwards.
            params[key] = if all { json!(["*"]) } else { json!(["Wall", "Cap"]) };
            run(&mut s, "solid.extrude", params);
            let state = s.model.state();
            assert_eq!(state.bodies.len(), 1, "{key}");
            assert!((solidcraft_kernel::measure(&state.body("Wall").unwrap().body).unwrap().volume - 36_000.0).abs() < 1e-6);
        }
    }
}

#[test]
fn face_join_maps_the_picked_instance_body_and_point_together() {
    for (command, key) in [("solid.extrude", "face_body"), ("solid.press_pull", "body"), ("solid.press_pull", "face_body")] {
        let mut s = crate::session();
        let component = run(&mut s, "component.create", json!({"name":"Repeated"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Wall"}));
        run(&mut s, "component.activate", json!({"component":0}));
        let occurrence = run(&mut s, "occurrence.copy", json!({"component":component,"translate":[100,0,0]}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":component,"occurrence":occurrence}));
        let world = s.world_state().unwrap();
        let body = world
            .bodies
            .iter()
            .find(|body| body.body.classify_point(Vec3::new(139.0, 15.0, 10.0)).unwrap() == solidcraft_kernel::PointClass::Inside)
            .unwrap()
            .name
            .clone();
        assert_ne!(body, "Wall", "exercise an instance body name");
        let mut params = json!({"face":[140,15,10],"distance":10});
        params[key] = json!(body);
        if command == "solid.extrude" {
            params["operation"] = json!("join");
        }
        let result = run(&mut s, command, params);
        let FeatureKind::Extrude { targets, .. } = &s.doc.feature(result["feature"].as_u64().unwrap()).unwrap().kind else { panic!("extrude") };
        assert_eq!(targets, &["Wall"]);
        let world = s.world_state().unwrap();
        assert_eq!(world.bodies.len(), 2);
        for point in [Vec3::new(49.0, 15.0, 10.0), Vec3::new(149.0, 15.0, 10.0)] {
            assert!(world.bodies.iter().any(|body| body.body.classify_point(point).unwrap() == solidcraft_kernel::PointClass::Inside), "{point:?}");
        }
    }
}

#[test]
fn face_join_of_a_step_import_keeps_all_32_neighbours_unchanged() {
    let mut source = assembly(true);
    for i in 0..31 {
        run(&mut source, "solid.box", json!({"corner":[100+20*i,100,0],"length":5,"width":5,"height":5,"body_name":format!("Distant{i}")}));
    }
    let step = solidcraft_io::export(&source.model.state(), &[], solidcraft_io::Format::STEP, "Original assembly").unwrap();
    let imported = solidcraft_io::step_import_feature(&step, "original-assembly.step").unwrap();
    let mut doc = Document::new("Imported assembly");
    let feature = doc.add_feature(imported.kind, None).unwrap();
    doc.feature_mut(feature).unwrap().body_names = imported.body_names;
    let mut s = crate::session_new(doc);
    assert_eq!(s.doc.features.len(), 1);
    let before = s.model.state();
    let result = run(&mut s, "solid.extrude", json!({"face":[40,15,10],"distance":"10 mm","direction":"positive","operation":"join"}));
    assert_eq!(result["changed_bodies"], json!(["Wall"]));
    check_wall(&s, 33);
    let reopened = crate::session_new(Document::from_json(&s.doc.to_json()).unwrap());
    check_wall(&reopened, 33);
    for body in before.bodies.iter().filter(|body| body.name != "Wall") {
        let after = s.model.state();
        assert!(body.body.same(&after.body(&body.name).unwrap().body), "{}", body.name);
        let cold = reopened.model.state();
        let original = solidcraft_kernel::measure(&body.body).unwrap();
        let restored = solidcraft_kernel::measure(&cold.body(&body.name).unwrap().body).unwrap();
        assert!((original.volume - restored.volume).abs() < 1e-9, "{}", body.name);
        assert!(original.bbox.min.dist(restored.bbox.min) < 1e-9 && original.bbox.max.dist(restored.bbox.max) < 1e-9);
    }
    let FeatureKind::Extrude { targets, .. } = &s.doc.feature(result["feature"].as_u64().unwrap()).unwrap().kind else { panic!("extrude") };
    assert_eq!(targets, &["Wall"]);
}

/// #419: a face pick is resolved against the placed state: a leaf of an assembly that its
/// joint swung away does not make the pick ambiguous, even though both leaves are built at
/// the same local place. The pick lands on the leaf that is shown there.
#[test]
fn a_face_pick_on_an_assembly_leaf_is_resolved_where_the_leaf_is_shown() {
    let mut s = crate::session();
    for leaf in ["Leaf A", "Leaf B"] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": leaf}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 3, "corner": [0, 0, 0]}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 33, 4], "axis": [1, 0, 0], "radius": 4, "height": 40, "operation": "new"}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Leaf A:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Hinge",
            "a": {"occurrence": "Leaf A:1", "circle": [1, 37, 4]},
            "b": {"occurrence": "Leaf B:1", "circle": [1, 37, 4]},
            "limits": [["0 deg", "180 deg"]]
        }),
    );
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 60}));
    // Leaf B is swung 60° away, so the pick is on Leaf A's top face, where it is shown.
    let result = run(
        &mut s,
        "solid.extrude",
        json!({"face": [13.002403831300967, 9.849781594495369, 3.0], "distance": "10 mm", "direction": "positive", "operation": "join"}),
    );
    assert_eq!(result["changed_bodies"], json!(["Body1"]));
    let state = s.model.state();
    let volume = solidcraft_kernel::measure(&state.body("Body1").unwrap().body).unwrap().volume;
    assert!((volume - 15_600.0).abs() < 1e-6, "{volume}");
}

/// #1349: a profile sketched on a body's face joins that body, and leaves alone a neighbour
/// whose face it lies on too: a rib on the side of a bracket, drawn down over the motor the
/// bracket sits on, welded the motor in (a join that ran for minutes on the imported motor and
/// failed). Explicit targets still join both.
#[test]
fn join_of_a_profile_sketched_on_a_face_leaves_a_neighbour_it_lies_on() {
    for targets in [None, Some(json!(["Bracket", "Motor"]))] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":20,"body_name":"Motor"}));
        run(&mut s, "solid.box", json!({"corner":[0,0,20],"length":40,"width":30,"height":5,"body_name":"Bracket"}));
        let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [40, 15, 22.5]}}))["sketch"].as_u64().unwrap();
        let plane = s.model.state().sketch(sketch).unwrap().plane;
        let at = |y: f64, z: f64| {
            let p = plane.to_local(Vec3::new(40.0, y, z));
            json!([p.x, p.y])
        };
        // On the bracket's side and down over the motor's.
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": at(5.0, 10.0), "p1": at(25.0, 25.0)}));
        run(&mut s, "sketch.finish", json!({}));
        let mut params =
            json!({"sketch": sketch, "profiles": [{"point": at(15.0, 22.5)}, {"point": at(15.0, 15.0)}], "distance": 1, "operation": "join"});
        if let Some(t) = &targets {
            params["targets"] = t.clone();
        }
        let result = run(&mut s, "solid.extrude", params);
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let state = s.model.state();
        let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
        if targets.is_some() {
            assert_eq!(state.bodies.len(), 1);
            assert!((volume("Bracket") - (24_000.0 + 6000.0 + 300.0)).abs() < 1e-6, "{}", volume("Bracket"));
            continue;
        }
        assert_eq!(state.bodies.len(), 2);
        assert!((volume("Motor") - 24_000.0).abs() < 1e-6, "the motor is untouched");
        assert!((volume("Bracket") - (6000.0 + 300.0)).abs() < 1e-6, "{}", volume("Bracket"));
        let FeatureKind::Extrude { targets, .. } = &s.doc.feature(result["feature"].as_u64().unwrap()).unwrap().kind else { panic!("extrude") };
        assert_eq!(targets, &["Bracket"]);
    }
}

/// A base, a target 30 mm above it, and a profile sketched on the base's top face, to extrude up
/// to the target's bottom face at [20, 20, 40]: the sketch's id.
fn base_and_target(s: &mut Session) -> u64 {
    run(s, "solid.box", json!({"length":40,"width":40,"height":10,"body_name":"Base"}));
    run(s, "solid.box", json!({"corner":[0,0,40],"length":40,"width":40,"height":20,"body_name":"Target"}));
    let sketch = run(s, "sketch.create", json!({"plane":{"face":[20,20,10]}}))["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(sketch).unwrap().plane;
    let at = |x: f64, y: f64| {
        let p = plane.to_local(Vec3::new(x, y, 10.0));
        json!([p.x, p.y])
    };
    run(s, "sketch.rectangle.two_point", json!({"p0": at(10.0,10.0), "p1": at(30.0,30.0)}));
    run(s, "sketch.finish", json!({}));
    sketch
}

/// Whether the tool joined the target too: one body of 60 000 mm³ (the base's 16 000, the tool's
/// 20 × 20 × 30 = 12 000 and the target's 32 000), else the base with the tool (28 000) and the
/// target untouched (32 000).
fn check_target_joined(s: &Session, joined: bool) {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
    if joined {
        assert_eq!(state.bodies.len(), 1, "the tool, the base and the target are one body");
        assert!((volume("Base") - 60_000.0).abs() < 1e-6, "the target took the tool: {}", volume("Base"));
        assert_eq!(state.body("Base").unwrap().body.lumps().map_or(1, |l| l.len()), 1, "one piece");
    } else {
        assert_eq!(state.bodies.len(), 2, "the body the extrude runs to stays its own body");
        assert!((volume("Base") - 28_000.0).abs() < 1e-6, "the base took the tool: {}", volume("Base"));
        assert!((volume("Target") - 32_000.0).abs() < 1e-6, "the target is untouched: {}", volume("Target"));
    }
}

/// The extrude `id`'s targets and whether it keeps the body it runs to apart.
fn join_scope(s: &Session, id: &Value) -> (Vec<String>, bool) {
    let FeatureKind::Extrude { targets, extent, .. } = &s.doc.feature(id.as_u64().unwrap()).unwrap().kind else { panic!("an extrude") };
    (targets.iter().map(|t| t.0.clone()).collect(), extent.to_body_apart)
}

/// #6424: an extrude that runs to another body and joins it, naming no targets, makes one body of
/// the tool, the body it was sketched on and the body it runs to. The body it runs to is one of
/// its stored targets, next to the face's body, so the Extrude window shows it.
#[test]
fn join_extrude_to_another_body_joins_that_body() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    let extrude = run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join"}))["feature"].clone();
    check_target_joined(&s, true);
    assert_eq!(join_scope(&s, &extrude), (vec!["Base".to_string(), "Target".to_string()], true));
}

/// #18428: a Join To Object with explicit targets joins those bodies only. The body it runs to
/// sets where it ends, and stays its own body unless it is one of them.
#[test]
fn join_extrude_to_another_body_with_targets_joins_only_them() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    let extrude = run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"]}))["feature"].clone();
    check_target_joined(&s, false);
    assert_eq!(join_scope(&s, &extrude), (vec!["Base".to_string()], true));
    check_target_joined(&crate::session_new(Document::from_json(&s.doc.to_json()).unwrap()), false);
    // Naming the body it runs to joins it.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":extrude,"command":"solid.extrude","params":{"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base","Target"]}}),
    );
    check_target_joined(&s, true);
}

/// `all_bodies_touched` (the Extrude window's All) stores no targets and no participants: the
/// Join takes every body the tool touches at each rebuild, a hidden one too, rather than the face's
/// body as a default or the shown bodies (#2464). Without it, a hidden body is left alone.
#[test]
fn join_extrude_with_all_bodies_touched_takes_hidden_bodies_too() {
    for all in [true, false] {
        let mut s = crate::session();
        let sketch = base_and_target(&mut s);
        run(&mut s, "browser.visibility", json!({"items":["Target"],"visible":false}));
        let extrude =
            run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join","all_bodies_touched":all}))["feature"].clone();
        check_target_joined(&s, all);
        let f = s.doc.feature(extrude.as_u64().unwrap()).unwrap();
        let FeatureKind::Extrude { targets, .. } = &f.kind else { panic!("an extrude") };
        if all {
            assert!(targets.is_empty() && f.participants.is_empty(), "{targets:?} {:?}", f.participants);
        } else {
            assert_eq!(targets.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Base"], "the face's body, not the hidden one");
        }
    }
}

/// `all_bodies_touched` on a Revolve from a profile on a body's face takes no default: every body
/// the ring touches joins, not only the face's body. Without it the face's body is its target, as
/// for an extrude (#17895). Sweep and Loft read it the same way.
#[test]
fn a_revolve_from_a_face_with_all_bodies_touched_joins_every_body_it_touches() {
    for all in [false, true] {
        let mut s = crate::session();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Base"}));
        // Crossed by the ring on the other side of the Z axis, apart from Base.
        run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"corner":[-12,-2,3],"body_name":"Target"}));
        // On Base's side face in the XZ plane, which holds the Z axis: a ring of radii 5 to 10.
        let sketch = run(&mut s, "sketch.create", json!({"plane":{"face":[10,0,5]}}))["sketch"].as_u64().unwrap();
        let plane = s.model.state().sketch(sketch).unwrap().plane;
        let at = |x: f64, z: f64| {
            let p = plane.to_local(Vec3::new(x, 0.0, z));
            json!([p.x, p.y])
        };
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": at(5.0, 2.0), "p1": at(10.0, 8.0)}));
        run(&mut s, "sketch.finish", json!({}));
        let params = json!({"sketch":sketch,"axis":"Z","angle":"360 deg","operation":"join","all_bodies_touched":all});
        let id = run(&mut s, "solid.revolve", params)["feature"].as_u64().unwrap();
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let f = s.doc.feature(id).unwrap();
        let FeatureKind::Revolve { targets, .. } = &f.kind else { panic!("a revolve") };
        let bodies = s.model.state().bodies.len();
        if all {
            assert!(targets.is_empty() && f.participants.is_empty(), "{targets:?} {:?}", f.participants);
            assert_eq!(bodies, 1, "the ring joins Base and Target");
        } else {
            assert_eq!(targets.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Base"]);
            assert_eq!(bodies, 2, "Target stays apart");
        }
    }
}

/// A redefine that asks for All (`all_bodies_touched`, no targets) takes every body the tool
/// touches: participants stored before, the shown bodies when a body was hidden (#2464), are no
/// scope of it. A redefine that doesn't ask for All keeps them.
#[test]
fn redefining_an_extrude_as_all_drops_its_old_participants() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    run(&mut s, "browser.visibility", json!({"items":["Target"],"visible":false}));
    let params = json!({"sketch":sketch,"distance":5,"direction":"negative","operation":"cut"});
    let extrude = run(&mut s, "solid.extrude", params.clone())["feature"].as_u64().unwrap();
    assert_eq!(s.doc.feature(extrude).unwrap().participants, ["Base"], "the shown bodies, while one is hidden");
    run(&mut s, "timeline.redefine", json!({"feature":extrude,"command":"solid.extrude","params":params.clone()}));
    assert_eq!(s.doc.feature(extrude).unwrap().participants, ["Base"], "an edit that doesn't ask for All keeps them");
    let mut all = params;
    all["all_bodies_touched"] = json!(true);
    run(&mut s, "timeline.redefine", json!({"feature":extrude,"command":"solid.extrude","params":all}));
    assert!(s.doc.feature(extrude).unwrap().participants.is_empty(), "{:?}", s.doc.feature(extrude).unwrap().participants);
}

/// To Object on a construction plane has no face, so no body to join (#8527): its point, the
/// plane's origin, sits on a corner of the target here, and the target is still no default target.
#[test]
fn a_join_to_a_construction_plane_adds_no_body_to_its_targets() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    run(&mut s, "construct.plane.offset", json!({"base":"XY","offset":40,"name":"Lid"}));
    let extrude = run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":"Lid","operation":"join"}))["feature"].clone();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    assert_eq!(join_scope(&s, &extrude).0, ["Base"]);
    assert_eq!(s.model.state().bodies.len(), 2, "the target, which the extrusion meets face to face, stays its own body");
}

/// The body an edit finds the extrude runs to is the one the extrude joins: at a point two bodies'
/// faces share, the extrude's stored face name decides. An older Join To Object joins that body
/// whatever its targets say, hidden or not, so its edit names a hidden one too; a Join made since
/// leaves a hidden body to be picked.
#[test]
fn the_body_an_edit_finds_a_join_to_object_runs_to_is_the_one_it_joins() {
    for (apart, hidden) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = crate::session();
        let sketch = base_and_target(&mut s);
        // A block whose top meets the target's bottom corner at the picked point.
        run(&mut s, "solid.box", json!({"corner":[40,0,30],"length":10,"width":10,"height":10,"body_name":"Block"}));
        if hidden {
            run(&mut s, "browser.visibility", json!({"items":["Target"],"visible":false}));
        }
        let extrude = run(
            &mut s,
            "solid.extrude",
            json!({"sketch":sketch,"to":[40,0,40],"operation":"join","targets":["Base"],"to_body_apart":apart}),
        )["feature"]
            .as_u64()
            .unwrap();
        let found = crate::feature_to_object_target(&s, extrude, false);
        let expected = (!apart || !hidden).then(|| "Target".to_string());
        assert_eq!(found, expected, "to_body_apart: {apart}, hidden: {hidden}");
        if !apart {
            let state = s.model.state();
            assert!(state.body("Target").is_none() && state.body("Block").is_some(), "the target is the body it joins");
        }
    }
}

/// A Join To Object made before the body it runs to became one of its targets (format 40 up to
/// this change: no `to_body_apart`) still joins that body whatever its targets say: on opening,
/// and through an edit that doesn't say otherwise. The Extrude window's edit, which says
/// `to_body_apart: true`, makes its targets alone decide.
#[test]
fn join_extrude_to_another_body_made_before_it_was_a_target_still_joins_it() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    let params = json!({"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"],"to_body_apart":false});
    let extrude = run(&mut s, "solid.extrude", params.clone())["feature"].clone();
    check_target_joined(&s, true);
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(saved["features"].as_array().unwrap().iter().all(|f| f["extent"].get("to_body_apart").is_none()), "saved as older designs are");
    saved["format"] = json!("solidcraft/61");
    saved.as_object_mut().unwrap().remove("format_pending");
    let mut old = crate::session_new(solidcraft_doc::format::read(&saved.to_string()).unwrap());
    check_target_joined(&old, true);
    let mut unsaid = params.clone();
    unsaid.as_object_mut().unwrap().remove("to_body_apart");
    run(&mut old, "timeline.redefine", json!({"feature":extrude,"command":"solid.extrude","params":unsaid}));
    check_target_joined(&old, true);
    assert_eq!(join_scope(&old, &extrude), (vec!["Base".to_string()], false));
    let mut apart = params;
    apart["to_body_apart"] = json!(true);
    run(&mut old, "timeline.redefine", json!({"feature":extrude,"command":"solid.extrude","params":apart}));
    check_target_joined(&old, false);
    assert!(old.execute("solid.extrude", &json!({"sketch":sketch,"to":[20,20,40],"operation":"join","to_body_apart":"no"})).is_err());
}

/// #19671: a Join To Object that names its Target Bodies joins only those: the body it runs to
/// stays its own body, and the design keeps two bodies.
#[test]
fn join_extrude_to_another_body_keeps_that_body_apart() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    // The face to run to is on the target body: the join takes the profile into the base and
    // stops there, leaving the target its own body.
    run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"]}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let check = |s: &Session| {
        let state = s.model.state();
        let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
        assert_eq!(state.bodies.len(), 2, "the body the extrude runs to stays its own body");
        assert!((volume("Base") - 28_000.0).abs() < 1e-6, "the base took the tool: {}", volume("Base"));
        assert!((volume("Target") - 32_000.0).abs() < 1e-6, "the target is untouched: {}", volume("Target"));
    };
    check(&s);
    // The design saves the choice and opens with it again.
    check(&crate::session_new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap()));
}

/// #19671: `to_body_apart: false` joins the body the extrusion runs to even when the call names
/// its targets, which is what every Join To Object did before (#6424).
#[test]
fn join_extrude_to_another_body_joins_that_body_on_request() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"],"to_body_apart":false}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
    assert_eq!(state.bodies.len(), 1, "the tool, the base and the target are one body");
    assert!((volume("Base") - 60_000.0).abs() < 1e-6, "the target took the tool: {}", volume("Base"));
}

/// #19671: an edit that makes a Join To Object out of an extrude that had none takes the new
/// rule: what the old extent had to say about the body it runs to was about nothing, so the
/// bodies the edit names are the ones it joins.
#[test]
fn a_redefine_that_adds_the_to_object_keeps_the_body_it_runs_to_apart() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    // The plain extrude: a distance, no object to run to.
    let extrude = run(&mut s, "solid.extrude", json!({"sketch":sketch,"distance":10,"operation":"join","targets":["Base"]}))["feature"].clone();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    // The edit gives it the object to run to: the body it runs to stays its own body.
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature":extrude,"command":"solid.extrude","params":{"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"]}}),
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    let volume = |name: &str| solidcraft_kernel::measure(&state.body(name).unwrap().body).unwrap().volume;
    assert_eq!(state.bodies.len(), 2, "the body the extrude runs to stays its own body");
    assert!((volume("Base") - 28_000.0).abs() < 1e-6, "the base took the tool: {}", volume("Base"));
    assert!((volume("Target") - 32_000.0).abs() < 1e-6, "the target is untouched: {}", volume("Target"));
}

/// #19671: `to_body_apart` is about a Join that runs to another body: a Join without one, or an
/// operation that never joins that body, is refused with the reason.
#[test]
fn to_body_apart_needs_a_join_to_an_object() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    // No To Object: nothing to keep apart.
    let error = s
        .execute("solid.extrude", &json!({"sketch":sketch,"distance":10,"operation":"join","targets":["Base"],"to_body_apart":true}))
        .unwrap_err()
        .to_string();
    assert!(error.contains("to_body_apart"), "{error}");
    // A Cut never joins the body it runs to.
    let error = s.execute("solid.extrude", &json!({"sketch":sketch,"to":[20,20,20],"operation":"cut","to_body_apart":true})).unwrap_err().to_string();
    assert!(error.contains("to_body_apart"), "{error}");
}

/// A Join whose second side (`to2`) runs to another body treats that body as the first side's
/// (#24929): it joins only as one of the targets, and a call that names none gets it among them,
/// with the body the sketch is on. `to_body_apart: false`, what older designs keep, joins it
/// whatever the targets say, through an edit too. The base and the target, with a body under the
/// base for the second side.
#[test]
fn a_join_whose_second_side_runs_to_another_body_keeps_that_body_apart() {
    let mut base = crate::session();
    let sketch = base_and_target(&mut base);
    run(&mut base, "solid.box", json!({"corner":[0,0,-30],"length":40,"width":40,"height":10,"body_name":"Under"}));
    let volume = |s: &Session, name: &str| solidcraft_kernel::measure(&s.model.state().body(name).unwrap().body).unwrap().volume;
    let targets = |s: &Session| {
        let FeatureKind::Extrude { targets, .. } = &s.doc.features.last().unwrap().kind else { panic!("an extrude") };
        targets.iter().map(|t| t.0.clone()).collect::<Vec<_>>()
    };
    crate::run_parallel(6, |case| {
        let mut s = base.scratch();
        match case {
            0 | 1 => {
                // Up 5 mm, and down to the top of the body under the base: 20 x 20 x 25 joined to the base.
                let to_body_apart = if case == 0 { None } else { Some(true) };
                let mut p = json!({"sketch":sketch,"distance":5,"to2":[20,20,-20],"operation":"join","targets":["Base"]});
                if let Some(apart) = to_body_apart {
                    p["to_body_apart"] = json!(apart);
                }
                run(&mut s, "solid.extrude", p);
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{to_body_apart:?}: {:?}", s.model.results);
                assert_eq!(s.model.state().bodies.len(), 3, "{to_body_apart:?}: the body under the base stays its own body");
                assert!((volume(&s, "Base") - 26_000.0).abs() < 1e-6, "{to_body_apart:?}: the base took the tool: {}", volume(&s, "Base"));
                assert!((volume(&s, "Under") - 16_000.0).abs() < 1e-6, "{to_body_apart:?}: the body under it is untouched");
            }
            2 => {
                // No targets named: the body the sketch is on and the body the second side runs to, stored
                // as the targets, and both join: 16 000 + 16 000 + 20 x 20 x 25.
                run(&mut s, "solid.extrude", json!({"sketch":sketch,"distance":5,"to2":[20,20,-20],"operation":"join"}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
                assert_eq!(targets(&s), ["Base", "Under"]);
                assert_eq!(s.model.state().bodies.len(), 2, "the body under the base joins");
                assert!((volume(&s, "Base") - 42_000.0).abs() < 1e-6, "the base took it: {}", volume(&s, "Base"));
            }
            3 => {
                // Both sides to an object, the targets named: up to the target and down to the body under
                // the base, both kept.
                run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"to2":[20,20,-20],"operation":"join","targets":["Base"]}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
                assert_eq!(s.model.state().bodies.len(), 3, "both bodies it runs to stay their own");
                assert!((volume(&s, "Base") - 36_000.0).abs() < 1e-6, "the base took the tool: {}", volume(&s, "Base"));
            }
            4 => {
                // Both sides, no targets named: both bodies it runs to are among the stored targets.
                run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"to2":[20,20,-20],"operation":"join"}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
                assert_eq!(targets(&s), ["Base", "Target", "Under"]);
                assert_eq!(s.model.state().bodies.len(), 1, "all three join");
            }
            _ => {
                // `false` takes the body under the base too, whatever the targets say.
                run(
                    &mut s,
                    "solid.extrude",
                    json!({"sketch":sketch,"distance":5,"to2":[20,20,-20],"operation":"join","targets":["Base"],"to_body_apart":false}),
                );
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
                assert_eq!(s.model.state().bodies.len(), 2, "the body under the base joins");
                assert!((volume(&s, "Base") - 42_000.0).abs() < 1e-6, "the base took it: {}", volume(&s, "Base"));
                // An edit that leaves the choice out keeps the extrude's own, as for the first side: a design
                // whose second side joined that body keeps it joined.
                let extrude = s.doc.features.last().map(|f| f.id).unwrap();
                run(
                    &mut s,
                    "timeline.redefine",
                    json!({"feature":extrude,"command":"solid.extrude","params":{"sketch":sketch,"distance":6,"to2":[20,20,-20],"operation":"join","targets":["Base"]}}),
                );
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
                assert_eq!(s.model.state().bodies.len(), 2, "the edit keeps the body under the base joined");
            }
        }
    });
}

/// #8151: a design saved before a Join To Object also joined the body it runs to (format 39 and
/// older) keeps that body apart when it opens, so its later features still find it, and an edit
/// of the extrude keeps it apart too.
#[test]
fn join_extrude_to_another_body_saved_before_it_joined_keeps_that_body() {
    let mut s = crate::session();
    let sketch = base_and_target(&mut s);
    // A feature after the extrude names the body it runs to, as the lid's sketch and moves did.
    // A join that took that body in would leave no such body to name, so the move is made
    // first and put last below.
    let moved = run(&mut s, "solid.move", json!({"bodies":["Target"],"translate":[0,0,5]}))["feature"].clone();
    // The extrude joins the body it runs to, as every Join To Object did until the call named
    // its targets (#19671); a design saved before that keeps the body apart.
    let extrude = run(&mut s, "solid.extrude", json!({"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"],"to_body_apart":false}))
        ["feature"]
        .clone();
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    let at_move = features.iter().position(|f| f["id"] == moved).unwrap();
    let feature = features.remove(at_move);
    features.push(feature);
    saved["format"] = json!("solidcraft/39");
    saved.as_object_mut().unwrap().remove("format_pending");
    let mut old = crate::session_new(solidcraft_doc::format::read(&saved.to_string()).unwrap());
    let check = |s: &Session| check_target_joined(s, false);
    check(&old);
    run(
        &mut old,
        "timeline.redefine",
        json!({"feature":extrude,"command":"solid.extrude","params":{"sketch":sketch,"to":[20,20,40],"operation":"join","targets":["Base"]}}),
    );
    check(&old);
    // The design saves the choice and opens with it again.
    check(&crate::session_new(solidcraft_doc::format::read(&old.doc.to_json()).unwrap()));
}

/// Press Pull with `body` or `face_body` on a curved face touching a planar face of another body
/// must inspect planarity on the named body and route to `solid.offset_face` with that body.
#[test]
fn press_pull_respects_body_for_curved_face_touching_planar_face() {
    for key in ["body", "face_body"] {
        let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":20,"height":20,"body_name":"Plate"}));
        run(&mut s, "solid.cylinder", json!({"base":[20,-10,0],"radius":10,"height":20,"body_name":"Pin"}));
        let before_plate = s.model.state().body("Plate").unwrap().body.clone();

        // Point [20, 0, 10] lies on both Plate's planar y=0 face and Pin's tangent cylinder wall.
        let mut params = json!({"face":[20,0,10],"distance":2});
        params[key] = json!("Pin");
        run(&mut s, "solid.press_pull", params);

        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let state = s.model.state();
        let pin_vol = solidcraft_kernel::measure(&state.body("Pin").unwrap().body).unwrap().volume;
        let expected_pin = std::f64::consts::PI * 12.0 * 12.0 * 20.0;
        assert!((pin_vol - expected_pin).abs() < 1e-3, "{key}: expected {expected_pin}, got {pin_vol}");
        assert!(state.body("Plate").unwrap().body.same(&before_plate), "{key}: Plate must stay untouched");
    }
}

/// Press Pull with `body` at a point shared by one body's chamfer face and another body's flat
/// face must edit the chamfer only when the chamfered body is named, and pull the flat face when
/// the other body is named.
#[test]
fn press_pull_respects_body_for_blend_face_touching_flat_body() {
    let make = || {
        let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":20,"height":20,"body_name":"Chamfered"}));
        run(&mut s, "solid.chamfer", json!({"edges":[[10,20,20]],"distance":4,"body":"Chamfered"}));
        // A second block whose z=18 bottom face touches the chamfer face at [10, 18, 18].
        run(&mut s, "solid.box", json!({"corner":[0,18,18],"length":20,"width":10,"height":10,"body_name":"Mate"}));
        s
    };

    // Naming Mate pulls Mate's flat bottom face instead of editing Chamfered's chamfer.
    let mut s = make();
    let before_chamfered = s.model.state().body("Chamfered").unwrap().body.clone();
    run(&mut s, "solid.press_pull", json!({"face":[10,18,18],"body":"Mate","distance":2}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert!(state.body("Chamfered").unwrap().body.same(&before_chamfered), "Chamfered must stay untouched");
    let mate_vol = solidcraft_kernel::measure(&state.body("Mate").unwrap().body).unwrap().volume;
    assert!((mate_vol - 2400.0).abs() < 1e-3, "Mate should grow from 2000 to 2400 mm³, got {mate_vol}");

    // Naming Chamfered edits Chamfered's chamfer from 4 mm to 6 mm and leaves Mate untouched.
    let mut s = make();
    let before_mate = s.model.state().body("Mate").unwrap().body.clone();
    let reply = run(&mut s, "solid.press_pull", json!({"face":[10,18,18],"body":"Chamfered","distance":2}));
    assert!(reply.get("edited").is_some(), "expected chamfer feature edit: {reply}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let state = s.model.state();
    assert!(state.body("Mate").unwrap().body.same(&before_mate), "Mate must stay untouched");
    let expected_chamfered = 8000.0 - 0.5 * 6.0 * 6.0 * 20.0;
    let ch_vol = solidcraft_kernel::measure(&state.body("Chamfered").unwrap().body).unwrap().volume;
    assert!((ch_vol - expected_chamfered).abs() < 1e-3, "Chamfered expected {expected_chamfered}, got {ch_vol}");
}

/// Face-picked `solid.fillet` in a multi-body model infers and saves the owning body (matching
/// `solid.shell`, `solid.draft`, `face.delete`, and `solid.offset_face`) and stays scoped to it
/// when another body is edited later.
#[test]
fn face_fillet_infers_body_in_multi_body_model() {
    let mut s = crate::schema::tests::session_at(crate::schema::ParamCheck::Strict);
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":20,"width":20,"height":20,"body_name":"A"}));
    run(&mut s, "solid.box", json!({"corner":[50,0,0],"length":20,"width":20,"height":20,"body_name":"B"}));
    let before_a = s.model.state().body("A").unwrap().body.clone();

    let reply = run(&mut s, "solid.fillet", json!({"faces":[[60,10,20]],"radius":2}));
    let fid = reply["feature"].as_u64().unwrap();
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    match &s.doc.feature(fid).unwrap().kind {
        FeatureKind::Fillet { body, .. } => assert_eq!(body.as_deref(), Some("B"), "expected inferred body B"),
        other => panic!("expected Fillet, got {other:?}"),
    }
    assert!(s.model.state().body("A").unwrap().body.same(&before_a), "A must stay untouched");

    // Re-evaluating after editing A keeps B's face-fillet valid and scoped to B.
    let vol_b = solidcraft_kernel::measure(&s.model.state().body("B").unwrap().body).unwrap().volume;
    run(&mut s, "solid.press_pull", json!({"face":[20,10,10],"body":"A","distance":5}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let vol_b_after = solidcraft_kernel::measure(&s.model.state().body("B").unwrap().body).unwrap().volume;
    assert!((vol_b_after - vol_b).abs() < 1e-6, "B volume changed: {vol_b} -> {vol_b_after}");
}

/// Refs #2418: the three inward slabs already lie inside the 26 × 26 × 10 box.
#[test]
fn inward_face_joins_preserve_the_existing_box() {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [16, 16]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10, "body_name": "Body1"}));
    run(&mut s, "solid.extrude", json!({"distance": -1, "operation": "join", "faces": [[3, 3, 10], [3, -10, 5], [-10, 3, 5]], "face_body": "Body1"}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    // Each slab adds nothing, and its join says so instead of passing in silence.
    let said: Vec<_> = s.model.results.iter().filter_map(|r| r.warning.as_deref()).collect();
    let note = "the join adds no material: what it builds lies inside `Body1` already; check where its profile lies, the direction and the distance";
    assert_eq!(said, [note; 3]);
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1);
    let body = &state.body("Body1").unwrap().body;
    let measure = solidcraft_kernel::measure(body).unwrap();
    assert!((measure.volume - 26.0 * 26.0 * 10.0).abs() < 1e-6, "{measure:?}");
    assert!(measure.bbox.min.dist(Vec3::new(-10.0, -10.0, 0.0)) < 1e-6);
    assert!(measure.bbox.max.dist(Vec3::new(16.0, 16.0, 10.0)) < 1e-6);
}

/// An extrude that runs To Object ends on the face the picked point is exactly nearest, not the
/// face whose display mesh is nearest. The cup's conical wall is 0.4 mm thick: near its narrow rim
/// the outer wall's mesh lies nearer a point on the inner wall than the inner wall's own mesh, so
/// the extrude ended on the outer wall, 0.4 mm too high.
#[test]
fn an_extrude_to_a_point_on_the_inner_wall_of_a_thin_cone_ends_on_the_inner_wall() {
    let mut wrong = Vec::new();
    for step in 0..24 {
        let azimuth = f64::from(step) * 7.31_f64.to_radians() + 0.0137;
        let mut s = crate::session();
        run(&mut s, "solid.cone", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 100, "top_radius": 60, "height": 40, "body_name": "Cup"}));
        run(
            &mut s,
            "solid.cone",
            json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": 99.6, "top_radius": 59.6, "height": 40, "operation": "cut"}),
        );
        // Near the narrow rim: the inner wall at radius 61 is at height 38.6. The rod's circle reaches
        // in to radius 60, where the inner wall is at 39.6 and the outer wall at 40.
        let (x, y) = (61.0 * azimuth.det_cos(), 61.0 * azimuth.det_sin());
        let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [x, y], "radius": 1}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": sketch, "to": [x, y, 38.6], "operation": "new", "body_name": "Rod"}));
        let top = s.model.state().body("Rod").unwrap().mesh().bounds().max.z;
        if (top - 39.6).abs() > 0.15 {
            wrong.push((azimuth.to_degrees().round(), top));
        }
    }
    assert!(wrong.is_empty(), "{} extrudes did not end on the inner wall (top 39.6): {wrong:?}", wrong.len());
}
