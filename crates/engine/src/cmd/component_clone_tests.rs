#![allow(clippy::unwrap_used)]
use crate::Session;
use cad_geom::det::DetMath;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}
fn component(s: &mut Session, name: &str) -> u64 {
    run(s, "component.create", json!({"name":name,"grounded":false}))["component"].as_u64().unwrap()
}
fn volume(s: &mut Session, id: u64) -> f64 {
    run(s, "component.properties", json!({"component":id}))["total"]["volume_mm3"].as_f64().unwrap()
}
fn box2(s: &mut Session) -> u64 {
    run(s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"}))["feature"].as_u64().unwrap()
}
fn copy(s: &mut Session, id: u64) -> Value {
    run(s, "component.paste_new", json!({"component":id,"translate":[20,0,0]}))
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}

#[test]
fn coincident_independent_primitives_keep_their_own_semantic_faces() {
    let mut s = Session::default();
    let first = box2(&mut s);
    let second = run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Other"}))["feature"].as_u64().unwrap();
    let state = s.model.state();
    let a = state.body("Cube").unwrap();
    let b = state.body("Other").unwrap();
    let a_names = solidcraft_doc::naming::face_names(a);
    let b_names = solidcraft_doc::naming::face_names(b);
    assert!(a_names.contains(&format!("F{first}:+z")));
    assert!(b_names.contains(&format!("F{second}:+z")));
    assert!(!b_names.contains(&format!("F{first}:+z")));
}

/// A revolve about a line of another sketch, copied with its component, turns about the copy's line:
/// moving the original's line leaves the copy as it was (#36963).
#[test]
fn a_copied_revolve_turns_about_the_copied_sketchs_line() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Axis"}));
    run(&mut s, "sketch.line", json!({"points":[[-5,-5],[-5,5]],"ids":["middle"],"construction":true}));
    run(&mut s, "sketch.constraint.vertical", json!({"line":"middle"}));
    let beside = run(&mut s, "sketch.dimension", json!({"entities":["origin","middle.start"],"type":"horizontal","value":5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Profile"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[10,0],"p1":[20,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"Profile","axis":{"sketch":"Axis","curve":"middle"}}));
    let copied = copy(&mut s, part)["component"].as_u64().unwrap();
    // A 10 mm square whose centre is 20 mm from the axis, then 25 mm.
    let ring = |radius: f64| 100.0 * std::f64::consts::TAU * radius;
    near(volume(&mut s, copied), ring(20.0));
    run(&mut s, "parameters.change", json!({"name":beside["param"],"expression":"10 mm"}));
    near(volume(&mut s, part), ring(25.0));
    near(volume(&mut s, copied), ring(20.0));
}

#[test]
fn nested_definition_dag_and_histories_are_independent() {
    let mut s = Session::default();
    let parent = component(&mut s, "Assembly");
    let child = component(&mut s, "Child");
    let feature = box2(&mut s);
    run(&mut s, "occurrence.copy", json!({"component":child}));
    let copied = copy(&mut s, parent);
    let new = copied["component"].as_u64().unwrap();
    assert_eq!(copied["components"], 2);
    near(volume(&mut s, new), 16.0);
    let kids: Vec<_> = s.doc.occurrences.iter().filter(|o| o.parent == new).collect();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0].component, kids[1].component);
    assert_ne!(kids[0].component, child);
    let parameter = s.doc.feature(feature).unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":parameter,"expression":"3 mm"}));
    near(volume(&mut s, parent), 24.0);
    near(volume(&mut s, new), 16.0);
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    assert_eq!(reopened.occurrences.iter().filter(|o| o.parent == new).count(), 2);
}

#[test]
fn reassigned_body_is_an_independent_base_feature() {
    let mut s = Session::default();
    let feature = box2(&mut s);
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Cube"]}));
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    assert_eq!(copied["frozen_bodies"], json!(["Cube"]));
    near(volume(&mut s, new), 8.0);
    let parameter = s.doc.feature(feature).unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":parameter,"expression":"3 mm"}));
    near(volume(&mut s, part), 12.0);
    near(volume(&mut s, new), 8.0);
}

#[test]
fn deleting_an_independent_base_keeps_the_copied_component() {
    let mut s = Session::default();
    box2(&mut s);
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Cube"]}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let base = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. })).unwrap();
    assert!(base.made_component.is_none() && !s.doc.feature_owns_component(base));
    let (base, others) = (base.id, s.doc.features.iter().filter(|f| f.component == new).count() - 1);
    let (components, occurrences, joints) = (s.doc.components.clone(), s.doc.occurrences.clone(), s.doc.assembly.joints.clone());
    let reply = run(&mut s, "timeline.delete", json!({"feature": base.to_string()}));
    assert_eq!(reply["deleted"], json!([base]));
    assert_eq!(s.doc.components, components);
    assert_eq!(s.doc.occurrences, occurrences);
    assert_eq!(s.doc.assembly.joints, joints);
    assert_eq!(s.doc.features.iter().filter(|f| f.component == new).count(), others);
}

#[test]
fn clone_preserves_physical_material_and_independent_styles() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    box2(&mut s);
    run(&mut s, "material.assign", json!({"bodies":["Cube"],"material":"Brass"}));
    run(&mut s, "appearance.assign", json!({"components":[part.to_string()],"color":"#123456","opacity":0.4}));
    run(&mut s, "appearance.assign", json!({"bodies":["Cube"],"color":"#abcdef"}));
    run(&mut s, "appearance.assign", json!({"body":"Cube","faces":[[1,1,2]],"color":"#00ff00"}));
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    let props = run(&mut s, "component.properties", json!({"component":new}));
    near(props["total"]["mass_g"].as_f64().unwrap(), 0.068);
    let copied_body = s.model.state().bodies.iter().find(|b| b.component == new).unwrap().name.clone();
    assert_eq!(s.doc.appearances.bodies[&copied_body], s.doc.appearances.bodies["Cube"]);
    let state = s.model.state();
    let body = state.body(&copied_body).unwrap();
    assert!(s.doc.face_colors(body).iter().any(|(_, look)| look.color == [0, 255, 0]));
    run(&mut s, "appearance.assign", json!({"bodies":[copied_body],"color":"#ff0000"}));
    assert_eq!(s.doc.appearances.bodies["Cube"].color, [0xab, 0xcd, 0xef]);
    assert_eq!(s.doc.appearances.components[&new].opacity, 0.4);
}

#[test]
fn reassigned_body_owned_move_replays_once_and_original_stays_unchanged() {
    let mut s = Session::default();
    box2(&mut s);
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Cube"]}));
    run(&mut s, "solid.move", json!({"bodies":["Cube"],"translate":[10,0,0]}));
    let before = run(&mut s, "component.properties", json!({"component":part}));
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    let after = run(&mut s, "component.properties", json!({"component":new}));
    near(after["total"]["center_of_mass"][0].as_f64().unwrap(), 31.0);
    assert_eq!(run(&mut s, "component.properties", json!({"component":part})), before);
}

#[test]
fn reassigned_plate_fillet_copy_keeps_editable_independent_geometry() {
    let mut s = Session::default();
    let plate = run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"body_name":"Plate"}))["feature"].as_u64().unwrap();
    let part = run(&mut s, "component.create", json!({"name":"Lid","activate":false}))["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Plate"]}));
    run(&mut s, "component.activate", json!({"component":part}));
    let fillet = run(&mut s, "solid.fillet", json!({"edges":[[20,0,5]],"radius":2}))["feature"].as_u64().unwrap();

    let check = |session: &mut Session, component: u64, length: f64, radius: f64, y: f64| {
        let properties = run(session, "component.properties", json!({"component":component}));
        assert_eq!(properties["body_count"], 1);
        assert_eq!(properties["bodies"][0]["closed"], true);
        let total = &properties["total"];
        // The rounded edge removes a square minus a quarter disk along the plate's length.
        let removed_section = radius * radius * (1.0 - std::f64::consts::FRAC_PI_4);
        near(total["volume_mm3"].as_f64().unwrap(), length * (30.0 * 5.0 - removed_section));
        let area = 2.0 * (length * 30.0 + length * 5.0 + 30.0 * 5.0) - 2.0 * radius * length + std::f64::consts::FRAC_PI_2 * radius * length
            - 2.0 * removed_section;
        near(total["area_mm2"].as_f64().unwrap(), area);
        assert_eq!(total["faces"], 7);
        for (bound, expected) in [("min", [0.0, y, 0.0]), ("max", [length, y + 30.0, 5.0])] {
            for (axis, coordinate) in expected.into_iter().enumerate() {
                near(total["bbox"][bound][axis].as_f64().unwrap(), coordinate);
            }
        }
    };
    check(&mut s, part, 40.0, 2.0, 0.0);
    let before = s.doc.to_json();
    let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,-60,0]}));
    let new = copied["component"].as_u64().unwrap();
    assert_eq!(copied["frozen_bodies"], json!(["Plate"]));
    check(&mut s, new, 40.0, 2.0, -60.0);
    check(&mut s, part, 40.0, 2.0, 0.0);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    check(&mut s, part, 40.0, 2.0, 0.0);
    run(&mut s, "edit.redo", json!({}));
    check(&mut s, new, 40.0, 2.0, -60.0);

    let source_radius = s.doc.feature(fillet).unwrap().param_names[0].clone();
    let copied_radius =
        s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap().param_names[0]
            .clone();
    assert_ne!(source_radius, copied_radius);
    run(&mut s, "parameters.change", json!({"name":copied_radius,"expression":"1 mm"}));
    check(&mut s, new, 40.0, 1.0, -60.0);
    check(&mut s, part, 40.0, 2.0, 0.0);
    let source_length = s.doc.feature(plate).unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":source_length,"expression":"50 mm"}));
    check(&mut s, part, 50.0, 2.0, 0.0);
    check(&mut s, new, 40.0, 1.0, -60.0);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    check(&mut reopened, part, 50.0, 2.0, 0.0);
    check(&mut reopened, new, 40.0, 1.0, -60.0);
}

#[test]
fn reassigned_join_fillet_copy_preserves_external_and_owned_faces() {
    for inside in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"body_name":"Plate"}));
        let post = |s: &mut Session| run(s, "solid.cylinder", json!({"base":[20,15,5],"radius":5,"height":5,"operation":"join","targets":["Plate"]}));
        if !inside {
            post(&mut s);
        }
        let part = run(&mut s, "component.create", json!({"name":"Lid","activate":false}))["component"].as_u64().unwrap();
        run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Plate"]}));
        run(&mut s, "component.activate", json!({"component":part}));
        if inside {
            post(&mut s);
        }
        run(&mut s, "solid.fillet", json!({"edges":[[25,15,5]],"radius":1}));
        let check = |session: &mut Session, component: u64, radius: f64| {
            // Revolve the square-minus-quarter-disk fillet section around the R5 boss.
            let added = std::f64::consts::TAU * ((5.0 + radius) * radius * radius * (1.0 - std::f64::consts::FRAC_PI_4) - radius.det_powi(3) / 6.0);
            near(volume(session, component), 6000.0 + std::f64::consts::PI * 125.0 + added);
        };
        check(&mut s, part, 1.0);
        let new = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,-60,0]}))["component"].as_u64().unwrap();
        check(&mut s, new, 1.0);
        check(&mut s, part, 1.0);
        let radius =
            s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap().param_names
                [0]
            .clone();
        run(&mut s, "parameters.change", json!({"name":radius,"expression":"0.5 mm"}));
        check(&mut s, new, 0.5);
        check(&mut s, part, 1.0);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        check(&mut reopened, new, 0.5);
        check(&mut reopened, part, 1.0);
    }
}

#[test]
fn paste_new_tells_a_cut_bodys_faces_from_its_kept_tools() {
    // The 10 x 10 pocket is 5 deep, and its walls are named after the kept tool's sides (#35519).
    let quarter = 1.0 - std::f64::consts::FRAC_PI_4;
    for (edges, body, radius) in [
        // A pocket corner gains the fillet's section over the pocket's depth, the key's own loses it over its height.
        (json!([[15, 10, 7]]), json!("Plate"), quarter * 5.0),
        (json!([[15, 10, 12]]), json!("Key"), -quarter * 10.0),
        (json!([[15, 10, 12], [0, 0, 5]]), Value::Null, -quarter * 20.0),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[15,10,5],"body_name":"Key"}));
        run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Key"],"operation":"cut","keep_tools":true}));
        let part = run(&mut s, "component.create", json!({"name":"Lid","activate":false}))["component"].as_u64().unwrap();
        run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Plate","Key"]}));
        run(&mut s, "component.activate", json!({"component":part}));
        let mut fillet = json!({"edges":edges,"radius":1});
        if !body.is_null() {
            fillet["body"] = body;
        }
        run(&mut s, "solid.fillet", fillet);
        let expected = 40.0 * 30.0 * 10.0 - 500.0 + 1000.0 + radius;
        near(volume(&mut s, part), expected);
        let new = copy(&mut s, part)["component"].as_u64().unwrap();
        near(volume(&mut s, new), expected);
        near(volume(&mut s, part), expected);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        near(volume(&mut reopened, new), expected);
    }
}

#[test]
fn paste_new_keeps_a_sketch_on_a_cut_body_and_its_kept_tool_apart() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[15,10,5],"body_name":"Key"}));
    run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Key"],"operation":"cut","keep_tools":true}));
    let part = run(&mut s, "component.create", json!({"name":"Lid","activate":false}))["component"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Plate","Key"]}));
    run(&mut s, "component.activate", json!({"component":part}));
    let id = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    // One edge of the pocket's floor and one of the key's top: the other body also has a face named as each edge's side is (#35519).
    run(&mut s, "sketch.project", json!({"refs":[{"edge":[15,15,5],"body":"Plate"},{"edge":[20,10,15],"body":"Key"}]}));
    run(&mut s, "sketch.finish", json!({}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let copied = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let names = |id: u64| -> Vec<_> { s.doc.sketch(id).unwrap().links.iter().filter_map(|link| link.edge_name.clone()).collect() };
    assert_eq!(names(id).len(), 2);
    let [plate, key] = names(copied).try_into().unwrap();
    // Each edge is on the import of its own body.
    let import = |name: &str| name.split(':').next().unwrap().to_string();
    assert_ne!(import(&plate), import(&key), "{plate} {key}");
}

#[test]
fn copied_external_destructive_target_is_atomic() {
    let mut s = Session::default();
    box2(&mut s);
    let part = component(&mut s, "Part");
    run(&mut s, "solid.move", json!({"bodies":["Cube"],"translate":[10,0,0]}));
    let saved = s.doc.to_json();
    let selection = s.selection.clone();
    let active = s.active_component;
    let pending = s.pending_moves.clone();
    assert!(s.execute("component.paste_new", &json!({"component":part})).is_err());
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(s.selection, selection);
    assert_eq!(s.active_component, active);
    assert_eq!(s.pending_moves, pending);
}

#[test]
fn generated_feature_parameter_dependencies_are_independent() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    let source = box2(&mut s);
    let source_names = s.doc.feature(source).unwrap().param_names.clone();
    run(&mut s, "parameters.change", json!({"name":source_names[1],"expression":format!("{} * 2",source_names[0])}));
    let result = copy(&mut s, part);
    let clone = result["component"].as_u64().unwrap();
    near(volume(&mut s, clone), 16.0);
    let clone_names = s
        .doc
        .features
        .iter()
        .find(|f| f.component == clone && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. }))
        .unwrap()
        .param_names
        .clone();
    assert_ne!(clone_names, source_names);
    run(&mut s, "parameters.change", json!({"name":source_names[0],"expression":"3 mm"}));
    near(volume(&mut s, part), 36.0);
    near(volume(&mut s, clone), 16.0);
    run(&mut s, "parameters.change", json!({"name":clone_names[0],"expression":"4 mm"}));
    near(volume(&mut s, clone), 64.0);
    near(volume(&mut s, part), 36.0);
}

#[test]
fn selected_nested_pending_placement_survives_copy_and_undo() {
    let mut s = Session::default();
    let parent = component(&mut s, "Parent");
    let parent_first = s.doc.occurrence_of(parent).unwrap().id;
    let child = component(&mut s, "Child");
    let leaf = s.doc.occurrence_of(child).unwrap().id;
    box2(&mut s);
    let second = run(&mut s, "occurrence.copy", json!({"component":parent,"translate":[50,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":leaf,"capture":false,"translate":[5,0,0]}));
    run(&mut s, "occurrence.move", json!({"occurrence":second,"capture":false,"translate":[2,0,0]}));
    let pending = s.pending_moves.clone();
    let prior_context = (s.active_component, s.active_occurrence_path.clone(), s.active_sketch);
    let copied = run(&mut s, "component.paste_new", json!({"component":child,"occurrence":leaf,"path":[second,leaf],"translate":[10,0,0]}));
    let new_leaf = copied["occurrence"].as_u64().unwrap();
    assert_eq!((s.active_component, s.active_occurrence_path.clone(), s.active_sketch), prior_context);
    assert_eq!(s.selection, vec![crate::Sel::Occurrence { path: vec![second, new_leaf] }]);
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.occurrence_placement(&[parent_first, leaf]).unwrap().world[3][0], 5.0);
    let props = run(&mut s, "occurrence.properties", json!({"occurrence":new_leaf,"path":[second,new_leaf]}));
    near(props["total"]["center_of_mass"][0].as_f64().unwrap(), 68.0);
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.doc.occurrences.iter().any(|o| o.id == new_leaf));
    assert_eq!(s.pending_moves, pending);
}

#[test]
fn copied_sheet_base_targets_its_own_sketch_history() {
    let mut s = Session::default();
    let part = component(&mut s, "Sheet");
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Base"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch":"Base"}));
    let source_volume = volume(&mut s, part);
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    near(volume(&mut s, new), source_volume);
    let clone_sketch = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    assert_ne!(clone_sketch, sketch);
    let base = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::SheetBase { .. })).unwrap();
    assert_eq!(base.kind.input_sketches(), vec![clone_sketch]);
    // Mutate only source geometry, then verify the copied base remains unchanged.
    if let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &mut s.doc_mut().feature_mut(sketch).unwrap().kind {
        for p in &mut sketch.points {
            p.pos.x *= 2.0;
        }
    }
    s.refresh();
    near(volume(&mut s, new), source_volume);
}

#[test]
fn renamed_pattern_outputs_and_later_body_operands_follow_clone() {
    let mut s = Session::default();
    let part = component(&mut s, "PatternPart");
    box2(&mut s);
    run(&mut s, "solid.pattern.rectangular", json!({"bodies":["Cube"],"dir1":[1,0,0],"count1":3,"spacing1":5}));
    let last = s.model.state().bodies.last().unwrap().name.clone();
    run(&mut s, "body.rename", json!({"body":last,"name":"Custom Output"}));
    run(&mut s, "solid.move", json!({"bodies":["Custom Output"],"translate":[0,5,0]}));
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    near(volume(&mut s, new), 24.0);
    let state = s.model.state();
    let target = state.bodies.iter().find(|b| b.name == "Custom Output (2)").unwrap();
    near(solidcraft_kernel::measure(&target.body).unwrap().centroid.y, 6.0);
    assert_eq!(s.doc.features.iter().filter(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Move { .. })).count(), 1);
}

#[test]
fn configuration_rows_follow_copied_parameters_material_and_strict_face_lineage() {
    let mut s = Session::default();
    let part = component(&mut s, "Configured");
    let source = box2(&mut s);
    let length = s.doc.feature(source).unwrap().param_names[0].clone();
    let target = solidcraft_doc::config::ConfigFaceTarget {
        body: "Cube".into(),
        origin_feature: source,
        name: format!("F{source}:+z"),
        point: cad_values::Vec3::new(1.0, 1.0, 2.0),
        certificate: None,
    };
    run(&mut s, "config.configure", json!({"params":[length],"materials":["Cube"],"component_appearances":[part],"face_appearances":[target]}));
    let face_key = s.doc.config_key(&solidcraft_doc::config::Column::FaceAppearance(target.clone()));
    run(
        &mut s,
        "config.row",
        json!({"name":"Large","values":{length.clone():"4 mm","material:Cube":"Brass",face_key:{"name":"Custom","color":[0,255,0],"opacity":1.0}}}),
    );
    let result = copy(&mut s, part);
    let new = result["component"].as_u64().unwrap();
    assert_eq!(s.doc.configs.columns.len(), 8);
    run(&mut s, "config.activate", json!({"row":"Large"}));
    near(volume(&mut s, part), 16.0);
    near(volume(&mut s, new), 16.0);
    let props = run(&mut s, "component.properties", json!({"component":new}));
    near(props["total"]["mass_g"].as_f64().unwrap(), 0.136);
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.component == new).unwrap();
    assert!(s.doc.face_colors(body).iter().any(|(_, look)| look.color == [0, 255, 0]));
    assert!(s.doc.configuration_style_status(&state).is_ok());
    assert!(s.doc.configuration_matches());
}

#[test]
fn configured_extrude_cap_copy_keeps_independent_semantic_lineage() {
    let mut s = Session::default();
    let part = component(&mut s, "Extruded");
    run(&mut s, "sketch.create", json!({"plane":"XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,2]}));
    run(&mut s, "sketch.finish", json!({}));
    let feature = run(&mut s, "solid.extrude", json!({"distance":2}))["feature"].as_u64().unwrap();
    let body_name = s.model.state().bodies.last().unwrap().name.clone();
    let target = solidcraft_doc::config::ConfigFaceTarget {
        body: body_name,
        origin_feature: feature,
        name: format!("F{feature}:top"),
        point: cad_values::Vec3::new(1.0, 1.0, 2.0),
        certificate: None,
    };
    run(&mut s, "config.configure", json!({"face_appearances":[target]}));
    let key = s.doc.config_key(&solidcraft_doc::config::Column::FaceAppearance(target));
    run(&mut s, "config.row", json!({"name":"Painted","values":{key:{"name":"Custom","color":[0,255,0],"opacity":1.0}}}));
    let copied = copy(&mut s, part)["component"].as_u64().unwrap();
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.component == copied).unwrap();
    assert!(solidcraft_doc::naming::face_names(body).contains(&format!("F{}:top", body.feature)));
    assert!(s.doc.face_colors(body).iter().any(|(_, look)| look.color == [0, 255, 0]));
    assert!(s.doc.configuration_style_status(&state).is_ok());
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    let mut model = solidcraft_doc::Model::default();
    model.evaluate(&reopened);
    assert!(reopened.configuration_style_status(&model.state()).is_ok());
}

#[test]
fn selected_second_occurrence_emboss_copy_remaps_target_and_author_paths_and_reopens() {
    let mut s = Session::default();
    let part = component(&mut s, "SleevePart");
    let cylinder = run(&mut s, "solid.cylinder", json!({"radius":10,"height":20,"body_name":"Sleeve"}))["feature"].as_u64().unwrap();
    let second = run(&mut s, "occurrence.copy", json!({"component":part,"translate":[80,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":part,"occurrence":second,"path":[second]}));
    run(&mut s, "sketch.create", json!({"name":"Badge","plane":{"origin":[80,10,0],"x_dir":[-1,0,0],"y_dir":[0,0,1]}}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[-2,5],"p1":[2,10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.emboss", json!({"sketch":"Badge","face":[80,10,7.5],"depth":1}));
    let original_volume = volume(&mut s, part);
    let copied = run(&mut s, "component.paste_new", json!({"component":part,"occurrence":second,"path":[second],"translate":[20,0,0]}));
    let new = copied["component"].as_u64().unwrap();
    let placement = copied["occurrence"].as_u64().unwrap();
    let emboss = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Emboss { .. })).unwrap();
    let solidcraft_doc::FeatureKind::Emboss { face: Some(face), .. } = &emboss.kind else { panic!("missing selected face") };
    assert_eq!(face.body, "Sleeve (2)");
    assert_eq!(face.path, vec![placement]);
    assert_eq!(face.author_path, vec![placement]);
    near(volume(&mut s, new), original_volume);
    let clone_volume = volume(&mut s, new);
    let height = s.doc.feature(cylinder).unwrap().param_names[1].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"30 mm"}));
    near(volume(&mut s, new), clone_volume);
    assert!(volume(&mut s, part) > original_volume);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new), clone_volume);
}

fn construction_plane_anchor(s: &Session, feature: u64) -> &solidcraft_doc::FaceAnchor {
    let solidcraft_doc::FeatureKind::ConstructionPlane { plane } = &s.doc.feature(feature).unwrap().kind else { panic!("construction plane") };
    super::super::sketch::face::anchor(plane).unwrap()
}

fn construction_plane_z(s: &Session, feature: u64) -> f64 {
    let state = s.model.state();
    let plane = state.construct.iter().find(|c| c.feature == feature).unwrap();
    let solidcraft_doc::construct::ConstructGeom::Plane(plane) = &plane.geom else { panic!("construction plane") };
    plane.origin.z
}

#[test]
fn construction_plane_copy_from_second_occurrence_keeps_an_independent_face_attachment() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    let source_box = box2(&mut s);
    let second = run(&mut s, "occurrence.copy", json!({"component":part,"translate":[80,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":part,"occurrence":second,"path":[second]}));
    let source_plane =
        run(&mut s, "construct.plane.offset", json!({"base":{"face":[81,1,2]},"offset":2,"name":"Above"}))["feature"].as_u64().unwrap();
    let original_anchor = construction_plane_anchor(&s, source_plane).clone();
    assert_eq!(original_anchor.path, vec![second]);
    assert_eq!(original_anchor.author_path, vec![second]);

    let copied = run(&mut s, "component.paste_new", json!({"component":part,"occurrence":second,"path":[second],"translate":[20,0,0]}));
    let new = copied["component"].as_u64().unwrap();
    let placement = copied["occurrence"].as_u64().unwrap();
    let copied_box = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().id;
    let copied_plane =
        s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::ConstructionPlane { .. })).unwrap().id;
    let anchor = construction_plane_anchor(&s, copied_plane);
    assert_eq!(anchor.component, new);
    assert_eq!(anchor.path, vec![placement]);
    assert_eq!(anchor.author_path, vec![placement]);
    assert_eq!(anchor.target.body, "Cube (2)");
    assert_eq!(anchor.target.origin_feature, copied_box);
    assert_eq!(construction_plane_anchor(&s, source_plane), &original_anchor);
    near(construction_plane_z(&s, source_plane), 4.0);
    near(construction_plane_z(&s, copied_plane), 4.0);
    near(volume(&mut s, new), 8.0);

    let source_height = s.doc.feature(source_box).unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":source_height,"expression":"3 mm"}));
    near(construction_plane_z(&s, source_plane), 5.0);
    near(construction_plane_z(&s, copied_plane), 4.0);
    let copied_height = s.doc.feature(copied_box).unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":copied_height,"expression":"4 mm"}));
    near(construction_plane_z(&s, source_plane), 5.0);
    near(construction_plane_z(&s, copied_plane), 6.0);

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(construction_plane_z(&reopened, source_plane), 5.0);
    near(construction_plane_z(&reopened, copied_plane), 6.0);
    assert_eq!(construction_plane_anchor(&reopened, copied_plane), construction_plane_anchor(&s, copied_plane));
}

#[test]
fn construction_plane_move_copy_on_an_imported_face_survives_undo_and_reopen() {
    let path = three_box_step("construction-plane", false);
    let mut s = Session::default();
    let imported = run(&mut s, "file.insert_step", json!({"path":path.to_string_lossy(),"reuse_import":false}));
    let part = imported["component"].as_u64().unwrap();
    let occurrence = imported["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":part,"occurrence":occurrence,"path":[occurrence]}));
    let plane = run(&mut s, "construct.plane.offset", json!({"base":{"face":[5,5,10]},"offset":2,"name":"Above"}))["feature"].as_u64().unwrap();
    assert!(construction_plane_anchor(&s, plane).target.certificate.is_some());
    let before = s.doc.to_json();
    run(&mut s, "solid.move", json!({"copy":true,"bodies":[],"occurrences":[[occurrence]],"translate":[20,0,0]}));
    let copied_plane =
        s.doc.features.iter().find(|f| f.component != part && matches!(f.kind, solidcraft_doc::FeatureKind::ConstructionPlane { .. })).unwrap().id;
    let copied_part = s.doc.feature(copied_plane).unwrap().component;
    let check = |s: &Session| {
        let anchor = construction_plane_anchor(s, copied_plane);
        assert_eq!(anchor.component, copied_part);
        assert_eq!(s.doc.feature(anchor.target.origin_feature).unwrap().component, copied_part);
        assert_eq!(anchor.target.body, "Aa (2)");
        assert_eq!(anchor.path, vec![s.doc.occurrence_of(copied_part).unwrap().id]);
        assert_eq!(anchor.author_path, anchor.path);
        near(construction_plane_z(s, copied_plane), 12.0);
        assert!(s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none())));
    };
    check(&s);
    near(volume(&mut s, copied_part), 3000.0);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    check(&s);
    let _ = std::fs::remove_file(path);
}

#[test]
fn construction_plane_copy_retains_and_reports_an_external_face_attachment() {
    let mut s = Session::default();
    let source_box = box2(&mut s);
    let part = component(&mut s, "Planes");
    let source_plane = run(&mut s, "construct.plane.offset", json!({"base":{"face":[1,1,2]},"offset":2,"name":"Above"}))["feature"].as_u64().unwrap();
    let original = construction_plane_anchor(&s, source_plane).clone();
    let copied = copy(&mut s, part);
    let new = copied["component"].as_u64().unwrap();
    let copied_plane =
        s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::ConstructionPlane { .. })).unwrap().id;
    let anchor = construction_plane_anchor(&s, copied_plane);
    assert_eq!(anchor.target, original.target);
    assert_eq!(anchor.component, original.component);
    assert_eq!(anchor.path, original.path);
    assert_eq!(anchor.author_path, vec![copied["occurrence"].as_u64().unwrap()]);
    assert!(
        copied["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("retains external exact face attachment to Cube")),
        "{copied}"
    );
    let height = s.doc.feature(source_box).unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"3 mm"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    near(construction_plane_z(&reopened, source_plane), 5.0);
    near(construction_plane_z(&reopened, copied_plane), 5.0);
}

#[test]
fn reassigned_sample_plate_paste_new_preserves_complex_frozen_geometry() {
    let mut s = Session::default();
    s.run_script(&crate::sample::script()).unwrap();
    let body = s.model.state().bodies.first().unwrap().name.clone();
    let created = run(&mut s, "component.from_bodies", json!({"bodies":[body]}));
    let part = created["components"][0]["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":part}));
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "occurrence.ground", json!({"occurrence":occurrence,"grounded":true}));
    let original_volume = volume(&mut s, part);
    let source_mesh = s.model.state().body(&body).unwrap().mesh();
    let boss_probe = cad_values::Vec3::new(40.0, 35.0, 12.0);
    let source_boss = source_mesh.contains(boss_probe);
    let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[10,10,0]}));
    assert_eq!(s.doc.components.len(), 2);
    let new = copied["component"].as_u64().unwrap();
    // Imported curved faces may tessellate differently; keep the same geometric
    // accuracy required by copy, and independently probe plate and hole material.
    assert!((volume(&mut s, new) - original_volume).abs() < 1e-5 * original_volume);
    near(volume(&mut s, part), original_volume);
    let state = s.model.state();
    let copied_body = state.bodies.iter().find(|body| body.component == new).unwrap();
    let mesh = copied_body.mesh();
    for (point, expected) in
        [([5.0, 25.0, 4.0], true), ([12.0, 25.0, 4.0], false), ([68.0, 25.0, 4.0], false), ([40.0, 25.0, 12.0], false), ([0.0, 0.0, 4.0], false)]
    {
        assert_eq!(mesh.contains(cad_values::Vec3::new(point[0], point[1], point[2])), expected, "{point:?}");
    }
    assert_eq!(mesh.contains(boss_probe), source_boss);
    assert_eq!(state.body(&body).unwrap().mesh().contains(boss_probe), source_boss);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!((volume(&mut reopened, new) - original_volume).abs() < 1e-5 * original_volume);
}

#[test]
fn generated_copy_parameters_cannot_heal_an_unrelated_missing_reference() {
    let mut s = Session::default();
    let part = component(&mut s, "Valid");
    let valid = box2(&mut s);
    run(&mut s, "component.activate", json!({"component":0}));
    let kind = s.doc.feature(valid).unwrap().kind.clone();
    let broken = s.doc_mut().add_feature(kind, Some("Broken reference")).unwrap();
    let mut probe = (*s.doc).clone();
    let missing = probe.new_model_param("2 mm", "mm").unwrap();
    let feature = s.doc_mut().feature_mut(broken).unwrap();
    feature.component = 0;
    if let solidcraft_doc::FeatureKind::Box { width, .. } = &mut feature.kind {
        *width = missing.into();
    }
    s.refresh();
    let original_error = s.model.result(broken).unwrap().error.clone();
    assert!(original_error.is_some());
    let saved = s.doc.to_json();
    let context = (s.active_component, s.active_occurrence_path.clone(), s.active_sketch);
    let selection = s.selection.clone();
    let pending = s.pending_moves.clone();
    let error = s.execute("component.paste_new", &json!({"component":part})).unwrap_err();
    assert!(error.to_string().contains("original feature's error state"), "{error}");
    assert_eq!(s.doc.to_json(), saved);
    assert_eq!(s.model.result(broken).unwrap().error, original_error);
    assert_eq!((s.active_component, s.active_occurrence_path.clone(), s.active_sketch), context);
    assert_eq!(s.selection, selection);
    assert_eq!(s.pending_moves, pending);
}

#[test]
fn external_transfer_entry_and_internal_rotated_transfer_clone_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":4,"width":3,"height":2,"body_name":"Foreign"}));
    let parent = component(&mut s, "Assembly");
    let a = component(&mut s, "A");
    let ao = s.doc.occurrence_of(a).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":ao,"translate":[10,0,0],"angle":90,"axis":[0,0,1],"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":a,"bodies":["Foreign"]}));
    run(&mut s, "component.activate", json!({"component":parent}));
    let b = component(&mut s, "B");
    let bo = s.doc.occurrence_of(b).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":bo,"translate":[0,20,0],"angle":90,"axis":[1,0,0],"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":b,"bodies":["Foreign"]}));
    run(&mut s, "solid.move", json!({"bodies":["Foreign"],"translate":[0,0,5]}));
    let before = s.model.state().body("Foreign").unwrap().mesh().bounds();
    let copied = copy(&mut s, parent);
    assert_eq!(copied["frozen_bodies"], json!(["Foreign"]));
    let state = s.model.state();
    let body = state.body("Foreign (2)").unwrap();
    let after = body.mesh().bounds();
    assert!(before.min.dist(after.min) < 1e-6);
    assert!(before.max.dist(after.max) < 1e-6);
    assert!(body.transferred);
    let mut reopened = Session { doc: solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap().into(), ..Session::default() };
    reopened.refresh();
    assert!(reopened.model.state().body("Foreign (2)").unwrap().mesh().bounds().min.dist(before.min) < 1e-6);
}

#[test]
fn suppressed_external_entry_does_not_supply_clone_baseline() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":4,"width":3,"height":2,"body_name":"Foreign"}));
    let part = component(&mut s, "Part");
    let occurrence = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[25,0,0],"angle":90,"axis":[0,0,1],"capture":true}));
    let skipped = s
        .doc_mut()
        .add_feature(
            solidcraft_doc::FeatureKind::BodyTransfer { bodies: vec!["Foreign".into()], from: 0, to: part, transform: solidcraft_doc::IDENTITY },
            None,
        )
        .unwrap();
    s.doc_mut().feature_mut(skipped).unwrap().suppressed = true;
    s.refresh();
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Foreign"]}));
    let before = s.model.state().body("Foreign").unwrap().mesh().bounds();
    copy(&mut s, part);
    let after = s.model.state().body("Foreign (2)").unwrap().mesh().bounds();
    assert!(before.min.dist(after.min) < 1e-6);
    assert!(before.max.dist(after.max) < 1e-6);
}

#[test]
fn transferred_frozen_face_paint_ignores_consumed_legacy_offset() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Foreign"}));
    run(&mut s, "appearance.assign", json!({"body":"Foreign","faces":[[1,1,2]],"color":"#00ff00"}));
    s.doc_mut()
        .body_offsets
        .insert("Foreign".into(), solidcraft_doc::rigid(cad_values::Vec3::new(7.0, 0.0, 0.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.0));
    s.refresh();
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Foreign"]}));
    let original = s.doc.appearances.faces.iter().find(|face| face.body == "Foreign").unwrap();
    let expected = solidcraft_doc::naming::point_on_face(&s.model.state(), original.name.as_ref().unwrap(), original.point).unwrap();
    copy(&mut s, part);
    let paint = s.doc.appearances.faces.iter().find(|face| face.body == "Foreign (2)").unwrap();
    assert!(paint.point.dist(expected) < 1e-6, "{:?} versus {expected:?}", paint.point);
}

#[test]
fn copy_boundary_distance_reads_the_round_wall() {
    use cad_values::Vec3;
    let cylinder = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10., 10.).unwrap();
    let m = solidcraft_kernel::measure(&cylinder).unwrap();
    assert_eq!((m.faces, m.edges, m.vertices, m.shells), (3, 3, 2, 1));
    // At mid-height, 6² + 8² = 10² puts the point on the wall. A chord cuts inside it.
    let point = Vec3::new(6., 8., 5.);
    let distance = super::closest_boundary(&cylinder, point).unwrap().unwrap().distance;
    assert!(distance <= 1e-8, "the point is on the wall, measured {distance} mm away");
    let distance = super::closest_boundary(&cylinder, Vec3::new(6.6, 8.8, 5.)).unwrap().unwrap().distance;
    assert!((distance - 1.).abs() <= 1e-8, "radius 11 is 1 mm outside the wall, measured {distance} mm away");
    let wider = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.02, 10.).unwrap();
    // At radius 10.01, the point is void in the first cylinder and stock in the wider one.
    assert!(!super::material_probes_match(&cylinder, &wider, &[Vec3::new(6.006, 8.008, 5.)], 1e-5).unwrap());
}

#[test]
fn copy_boundary_match_allows_different_vertex_tolerances() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;
    let a = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let mut record = a.try_record().unwrap().clone();
    record.vertices.iter_mut().find(|vertex| vertex.point == [0.; 3]).unwrap().tolerance = 1e-4;
    let b = solidcraft_kernel::Body::from_record(record).unwrap();
    let p = Vec3::new(2.5e-5, 5e-5, 5e-5);
    assert_eq!(a.classify_point(p).unwrap(), PointClass::Inside);
    assert_eq!(b.classify_point(p).unwrap(), PointClass::OnBoundary);
    assert!(super::material_probes_match(&a, &b, &[p], a.tolerance() + b.tolerance()).unwrap());
}

#[test]
fn copy_boundary_match_accepts_a_surface_with_different_vertex_tolerances() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass;
    let cube = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let a = solidcraft_kernel::copy_faces(&cube, &[Vec3::new(5., 5., 0.)]).unwrap();
    assert!(a.is_surface());
    assert_eq!((a.face_count(), a.edge_count()), (1, 4));
    let mut record = a.try_record().unwrap().clone();
    record.vertices.iter_mut().find(|vertex| vertex.point == [0.; 3]).unwrap().tolerance = 1e-4;
    let b = solidcraft_kernel::Body::from_record(record).unwrap();
    // 0.000056 mm outside the shared corner, only the raised tolerance reaches the point.
    let p = Vec3::new(-2.5e-5, -5e-5, 0.);
    assert_eq!(a.classify_point(p).unwrap(), PointClass::Outside);
    assert_eq!(b.classify_point(p).unwrap(), PointClass::OnBoundary);
    let reach = a.tolerance() + b.tolerance();
    assert!(super::material_probes_match(&a, &b, &[p], reach).unwrap());
    // A surface moved by 1 mm has no wall at that corner.
    let moved_cube = solidcraft_kernel::box_solid(Vec3::new(1., 0., 0.), Vec3::new(11., 10., 10.)).unwrap();
    let moved = solidcraft_kernel::copy_faces(&moved_cube, &[Vec3::new(6., 5., 0.)]).unwrap();
    assert!(!super::material_probes_match(&moved, &b, &[p], reach).unwrap());
    // Nor does a surface stand in for the solid it was copied from.
    assert!(!super::material_probes_match(&cube, &b, &[p], reach).unwrap());
}

#[test]
fn boundary_material_proof_requires_resolvable_stock_and_void() {
    use cad_values::Vec3;
    use solidcraft_kernel::PointClass::{Inside, OnBoundary, Outside};
    let a = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 10.)).unwrap();
    let b = solidcraft_kernel::box_solid(Vec3::new(1e-5, 0., 0.), Vec3::new(10.00001, 10., 10.)).unwrap();
    let p = Vec3::new(5e-6, 5., 5.);
    // Both walls are 5 µm from p, within the kernel's boundary classification band.
    assert_eq!(a.classify_point(p).unwrap(), OnBoundary);
    assert_eq!(b.classify_point(p).unwrap(), OnBoundary);
    assert!((super::closest_boundary(&a, p).unwrap().unwrap().distance - 5e-6).abs() < 1e-12);
    assert!((super::closest_boundary(&b, p).unwrap().unwrap().distance - 5e-6).abs() < 1e-12);
    assert!(super::material_probes_match(&a, &b, &[p], 1e-3).unwrap());
    // The walls are 0.0001 mm from the midpoint, within the 0.001 mm comparison reach.
    // The midpoint is far enough from each wall to have opposite material classes.
    let farther = solidcraft_kernel::box_solid(Vec3::new(2e-4, 0., 0.), Vec3::new(10.0002, 10., 10.)).unwrap();
    let between = Vec3::new(1e-4, 5., 5.);
    assert_eq!(a.classify_point(between).unwrap(), Inside);
    assert_eq!(farther.classify_point(between).unwrap(), Outside);
    assert!(super::material_probes_match(&a, &farther, &[between], 1e-3).unwrap());
    let shifted = solidcraft_kernel::box_solid(Vec3::new(1., 0., 0.), Vec3::new(11., 10., 10.)).unwrap();
    assert!(!super::material_probes_match(&a, &shifted, &[p], 1e-3).unwrap());
    let thin = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 10., 1e-4)).unwrap();
    let thin_shifted = solidcraft_kernel::box_solid(Vec3::new(0., 0., 1e-4), Vec3::new(10., 10., 2e-4)).unwrap();
    // Every resolvable replacement is void: thin ambiguous material is refused.
    assert!(!super::material_probes_match(&thin, &thin_shifted, &[Vec3::new(5., 5., 5e-5)], 1e-3).unwrap());
    assert!(!super::material_probes_match(&a, &b, &[p], f64::INFINITY).unwrap());
}

#[test]
fn frozen_bore_boundary_copy_preserves_stock_void_and_reopen() {
    use cad_values::Vec3;
    let bore = |center: f64| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":30,"width":20,"height":10,"body_name":"Drilled"}));
        run(&mut s, "solid.cylinder", json!({"base":[center,10,0],"radius":4,"height":10,"operation":"cut"}));
        s
    };
    let mut s = bore(10.);
    let source = s.model.state().body("Drilled").unwrap().body.clone();
    // At x = 10 - 4 the point lies on the exact R4 wall, regardless of the display chord.
    assert!(super::closest_boundary(&source, Vec3::new(6., 10., 5.)).unwrap().unwrap().distance <= 1e-8);
    let shifted = bore(11.).model.state().body("Drilled").unwrap().body.clone();
    let lost = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(30., 20., 10.)).unwrap();
    assert!(!super::material_probes_match(&source, &shifted, &[Vec3::new(6.5, 10., 5.)], 1e-3).unwrap());
    assert!(!super::material_probes_match(&source, &lost, &[Vec3::new(10., 10., 5.)], 1e-3).unwrap());
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Drilled"]}));
    let part = created["components"][0]["component"].as_u64().unwrap();
    let copied = copy(&mut s, part)["component"].as_u64().unwrap();
    let check = |session: &Session| {
        let state = session.model.state();
        let body = state.bodies.iter().find(|body| session.doc.model_body_component(body) == copied).unwrap();
        let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap();
        for (point, stock) in
            [(Vec3::new(5.5, 10., 5.), true), (Vec3::new(6.5, 10., 5.), false), (Vec3::new(10., 10., 5.), false), (Vec3::new(18., 10., 5.), true)]
        {
            assert_eq!(mesh.contains(point), stock, "{point:?}");
        }
    };
    check(&s);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
}

#[cfg(feature = "solidcore")]
#[test]
fn frozen_r6_bore_copy_uses_current_geometry_despite_mesh_measure_bias() {
    use cad_values::Vec3;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Drilled"}));
    run(&mut s, "solid.cylinder", json!({"base":[10,10,0],"radius":6,"height":10,"operation":"cut"}));
    let source = s.model.state().body("Drilled").unwrap().body.clone();
    let original = solidcraft_kernel::step_export(&[&source], "source").unwrap();
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Drilled"]}));
    let part = created["components"][0]["component"].as_u64().unwrap();
    let before = s.doc.to_json();
    let copied = copy(&mut s, part)["component"].as_u64().unwrap();
    let check = |session: &Session| {
        let state = session.model.state();
        let body = state.bodies.iter().find(|b| session.doc.model_body_component(b) == copied).unwrap();
        assert_eq!(solidcraft_kernel::certified_prism_equivalent(&source, &body.body).unwrap(), Some(true));
        let mesh = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-3)).unwrap();
        for (point, material) in
            [(Vec3::new(3., 10., 5.), true), (Vec3::new(5., 10., 5.), false), (Vec3::new(10., 10., 5.), false), (Vec3::new(18., 10., 5.), true)]
        {
            assert_eq!(mesh.contains(point), material, "{point:?}");
        }
        let original_body = state.body("Drilled").unwrap();
        assert_eq!(solidcraft_kernel::step_export(&[&original_body.body], "source").unwrap(), original);
    };
    check(&s);
    check(&Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap()));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    check(&s);
}

/// A STEP file of three 10 mm boxes at x = 0, 30 and 60 (`Aa`, `Bb`, `Cc`). With `shared` the three
/// solids carry one label (`X`), as the parts of many assembly files do.
fn three_box_step(tag: &str, shared: bool) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-paste-new-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = Session::default();
    for (i, label) in ["Aa", "Bb", "Cc"].iter().enumerate() {
        let corner = [30.0 * i as f64, 0.0, 0.0];
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":corner,"operation":"new_body","body_name":label}));
    }
    let path = dir.join("Three.step");
    run(&mut s, "file.export", json!({"path":path.to_string_lossy()}));
    if shared {
        let mut text = std::fs::read_to_string(&path).unwrap();
        for label in ["Aa", "Bb", "Cc"] {
            assert!(text.contains(&format!("MANIFOLD_SOLID_BREP('{label}'")), "the file names its solids: {label}");
            text = text.replace(&format!("MANIFOLD_SOLID_BREP('{label}'"), "MANIFOLD_SOLID_BREP('X'");
        }
        std::fs::write(&path, text).unwrap();
    }
    path
}

fn body_names(s: &Session) -> Vec<String> {
    s.model.state().bodies.iter().map(|b| b.name.clone()).collect()
}

/// Where the bodies of component `part` are: the lowest corner of each, rounded, in model order.
fn corners(s: &Session, part: u64) -> Vec<Vec<f64>> {
    let state = s.model.state();
    state
        .bodies
        .iter()
        .filter(|b| s.doc.model_body_component(b) == part)
        .map(|b| {
            let min = b.mesh().bounds().min;
            vec![min.x.round(), min.y.round(), min.z.round()]
        })
        .collect()
}

/// Lifts the first of the three bodies by 20 and the second by 50, as two features of the active
/// component.
fn lift_two(s: &mut Session, bodies: [&str; 3]) {
    run(s, "solid.move", json!({"bodies":[bodies[0]],"translate":[0,0,20],"name":"Lift first"}));
    run(s, "solid.move", json!({"bodies":[bodies[1]],"translate":[0,0,50],"name":"Lift second"}));
}

const LIFTED: [[f64; 3]; 3] = [[0.0, 0.0, 20.0], [30.0, 0.0, 50.0], [60.0, 0.0, 0.0]];

fn lifted() -> Vec<Vec<f64>> {
    LIFTED.iter().map(|c| c.to_vec()).collect()
}

/// A component whose Import feature holds the three solids of `path`. `file.insert_step` puts its
/// feature into the root even while a component is active, so the feature is moved into it afterwards.
fn component_with_import(s: &mut Session, path: &std::path::Path) -> u64 {
    let part = component(s, "Part");
    let import = run(s, "file.insert_step", json!({"path":path.to_string_lossy()}))["feature"].as_u64().unwrap();
    s.doc_mut().feature_mut(import).unwrap().component = part;
    s.refresh();
    part
}

/// A control: solids with labels of their own are built as they are labelled.
#[test]
fn paste_new_of_a_component_with_an_import_moves_the_copy_of_each_body() {
    let path = three_box_step("distinct", false);
    let mut s = Session::default();
    let part = component_with_import(&mut s, &path);
    assert_eq!(body_names(&s), ["Aa", "Bb", "Cc"]);
    lift_two(&mut s, ["Aa", "Bb", "Cc"]);
    let copied = run(&mut s, "component.paste_new", json!({"component":part}))["component"].as_u64().unwrap();
    assert_eq!(corners(&s, part), lifted());
    assert_eq!(corners(&s, copied), lifted());
}

/// Solids of a STEP file that share one label are stored as `X`, `X`, `X` and built as `X`,
/// `X (2)`, `X (3)`, and the features made on them name them so. The copy of the component has
/// those features act on its own bodies, each on its own.
#[test]
fn paste_new_of_an_import_with_one_label_on_all_solids_moves_the_copy_of_each_body() {
    let path = three_box_step("shared", true);
    let mut s = Session::default();
    let part = component_with_import(&mut s, &path);
    assert_eq!(body_names(&s), ["X", "X (2)", "X (3)"]);
    lift_two(&mut s, ["X", "X (2)", "X (3)"]);
    let copied = run(&mut s, "component.paste_new", json!({"component":part}))["component"].as_u64().unwrap();
    assert_eq!(corners(&s, part), lifted());
    assert_eq!(corners(&s, copied), lifted(), "{:?}", body_names(&s));
    // The copy keeps its bodies and their places when the design is saved and opened again.
    let names = body_names(&s);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(body_names(&reopened), names);
    assert_eq!(corners(&reopened, copied), lifted());
}

/// No shared label is needed: a design linked a second time builds `Aa (2)`, `Bb (2)`, `Cc (2)`
/// from the names `Aa`, `Bb`, `Cc`, and the features made on those bodies name them so.
#[test]
fn paste_new_of_a_design_linked_twice_moves_the_copy_of_each_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-paste-new-linked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let design = dir.join("Three.solidcraft");
    let mut part = Session::default();
    for (i, label) in ["Aa", "Bb", "Cc"].iter().enumerate() {
        let corner = [30.0 * i as f64, 0.0, 0.0];
        run(&mut part, "solid.box", json!({"length":10,"width":10,"height":10,"corner":corner,"operation":"new_body","body_name":label}));
    }
    run(&mut part, "file.save_as", json!({"path":design.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path":design.to_string_lossy()}));
    let second = run(&mut s, "component.insert_design", json!({"path":design.to_string_lossy()}));
    let linked = second["component"].as_u64().unwrap();
    assert_eq!(body_names(&s), ["Aa", "Bb", "Cc", "Aa (2)", "Bb (2)", "Cc (2)"]);
    run(&mut s, "material.assign", json!({"bodies":["Aa"],"material":"Steel"}));
    run(&mut s, "material.assign", json!({"bodies":["Aa (2)"],"material":"Brass"}));
    run(&mut s, "component.activate", json!({"component":linked}));
    lift_two(&mut s, ["Aa (2)", "Bb (2)", "Cc (2)"]);
    let copied = run(&mut s, "component.paste_new", json!({"component":linked}))["component"].as_u64().unwrap();
    assert_eq!(corners(&s, linked), lifted());
    assert_eq!(corners(&s, copied), lifted(), "{:?}", body_names(&s));
    // The material of a body goes to its copy, and no material is kept for a body that does not exist.
    let names = body_names(&s);
    assert!(s.doc.materials.contains_key("Aa (2)(2)"));
    assert_eq!(s.doc.materials.get("Aa (2)(2)"), s.doc.materials.get("Aa (2)"));
    assert!(s.doc.materials.keys().all(|body| names.contains(body)), "{:?} for {names:?}", s.doc.materials.keys().collect::<Vec<_>>());
}

/// An OBJ file of three 10 mm cubes at x = 0, 30 and 60, every object called `X`.
fn three_cube_obj(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-paste-new-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let corners = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
    let faces = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [3, 7, 6], [3, 6, 2], [0, 4, 7], [0, 7, 3], [1, 2, 6], [1, 6, 5]];
    let mut text = String::new();
    for i in 0..3 {
        text += "o X\n";
        for c in corners {
            text += &format!("v {} {} {}\n", 30 * i + 10 * c[0], 10 * c[1], 10 * c[2]);
        }
        for f in faces {
            text += &format!("f {} {} {}\n", 8 * i + f[0] + 1, 8 * i + f[1] + 1, 8 * i + f[2] + 1);
        }
    }
    let path = dir.join("Three.obj");
    std::fs::write(&path, text).unwrap();
    path
}

/// The same for the objects of an OBJ file (3MF and STL files give the same kind of import).
#[test]
fn paste_new_of_a_mesh_import_with_one_label_on_all_objects_moves_the_copy_of_each_body() {
    let path = three_cube_obj("shared-obj");
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    let import = run(&mut s, "file.insert_mesh", json!({"path":path.to_string_lossy()}))["feature"].as_u64().unwrap();
    s.doc_mut().feature_mut(import).unwrap().component = part;
    s.refresh();
    assert_eq!(body_names(&s), ["X", "X (2)", "X (3)"]);
    lift_two(&mut s, ["X", "X (2)", "X (3)"]);
    let copied = run(&mut s, "component.paste_new", json!({"component":part}))["component"].as_u64().unwrap();
    assert_eq!(corners(&s, part), lifted());
    assert_eq!(corners(&s, copied), lifted(), "{:?}", body_names(&s));
}

#[test]
fn split_body_plane_trim_clones_its_nested_datum_planes() {
    use solidcraft_doc::{FeatureKind, PlaneRef};

    let mut s = Session::default();
    let parent = component(&mut s, "Parent");
    run(&mut s, "component.create", json!({"name": "Child", "parent": "Parent"}));
    let parent_occ = s.doc.occurrence_of(parent).unwrap().id;
    let child_occ = s.doc.occurrences.iter().find(|o| o.parent == parent).unwrap().id;
    run(&mut s, "component.activate", json!({"component": parent}));
    run(&mut s, "solid.box", json!({"corner": [-1, -1, -1], "length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    run(
        &mut s,
        "solid.split_body",
        json!({
            "body": "Cube",
            "trim_planes": [format!("o:{parent_occ}/{child_occ}/origin/XY"), format!("o:{parent_occ}/{child_occ}/origin/YZ")],
            "trim_piece": {"sides": [true, true]}
        }),
    );
    let copy = run(&mut s, "component.paste_new", json!({"component": parent, "translate": [20, 0, 20]}));
    let new_comp = copy["component"].as_u64().unwrap();
    let new_parent = copy["occurrence"].as_u64().unwrap();
    let new_child = s.doc.occurrences.iter().find(|o| o.parent == new_comp).unwrap().id;
    let trim = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            FeatureKind::Split { plane_trim: Some(trim), .. } if f.component == new_comp => Some(trim),
            _ => None,
        })
        .unwrap();
    assert_eq!(trim.planes.len(), 2);
    assert!(trim.planes.iter().all(|plane| matches!(plane, PlaneRef::Datum { datum } if datum.path == [new_parent, new_child])));
    near(volume(&mut s, new_comp), 2.0);
}

/// A construction axis through a nested placement's origin datum is copied with its datum path
/// rebuilt through the copy. References to another tree in the same document keep that tree's
/// datum paths.
#[test]
fn cloned_datum_references_follow_the_copy() {
    let mut s = Session::default();
    let parent = component(&mut s, "Parent");
    run(&mut s, "component.create", json!({"name": "Child", "parent": "Parent"}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "operation": "new"}));
    let parent_occ = s.doc.occurrence_of(parent).unwrap().id;
    let child_occ = s.doc.occurrences.iter().find(|o| o.parent == parent).unwrap().id;
    run(&mut s, "component.activate", json!({"component": "Parent"}));
    run(
        &mut s,
        "construct.axis.two_points",
        json!({"a": format!("o:{parent_occ}/{child_occ}/origin/O"), "b": {"point": [12, 0, 0]}, "name": "DatumAxis"}),
    );
    let r = copy(&mut s, parent);
    let new_comp = r["component"].as_u64().unwrap();
    let new_parent_occ = r["occurrence"].as_u64().unwrap();
    let new_child_occ = s.doc.occurrences.iter().find(|o| o.parent == new_comp).unwrap().id;
    let axis =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::ConstructionAxis { .. })).unwrap();
    let solidcraft_doc::FeatureKind::ConstructionAxis { def, .. } = &axis.kind else { panic!("expected a construction axis: {:?}", axis.kind) };
    let solidcraft_doc::construct::AxisDef::TwoPoints { a, .. } = def else { panic!("expected a two-points axis: {def:?}") };
    match a {
        solidcraft_doc::construct::GeoRef::Datum { datum } => {
            assert_eq!(datum.path, vec![new_parent_occ, new_child_occ], "the datum names the copy's own nested placement");
        }
        other => panic!("expected a datum reference, got {other:?}"),
    }
    // Make a second tree at the root so its origin datums lie outside the copied subtree.
    run(&mut s, "component.activate", json!({"component": 0}));
    let outside = component(&mut s, "Outside");
    let outside_occ = s.doc.occurrence_of(outside).unwrap().id;
    run(&mut s, "component.activate", json!({"component": "Parent"}));
    run(&mut s, "construct.axis.two_points", json!({"a": format!("o:{outside_occ}/origin/O"), "b": {"point": [12, 0, 0]}, "name": "OutsideAxis"}));
    run(&mut s, "construct.plane.offset", json!({"base": format!("o:{outside_occ}/origin/XY"), "offset": 2, "name": "OutsidePlane"}));
    let copied = run(&mut s, "component.paste_new", json!({"component": parent, "translate": [40, 0, 0]}))["component"].as_u64().unwrap();
    use solidcraft_doc::construct::{AxisDef, DatumItem, GeoRef};
    use solidcraft_doc::{FeatureKind, PlaneRef};
    let features = || s.doc.features.iter().filter(|f| f.component == copied);
    assert!(
        features().any(|f| matches!(
            &f.kind,
            FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints { a: GeoRef::Datum { datum }, .. }, .. }
                if datum.path == [outside_occ] && datum.item == DatumItem::O
        )),
        "the copied axis keeps the outside origin point"
    );
    assert!(
        features().any(|f| matches!(
            &f.kind,
            FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } }
                if matches!(&**base, PlaneRef::Datum { datum } if datum.path == [outside_occ] && datum.item == DatumItem::XY)
        )),
        "the copied plane keeps the outside origin plane"
    );
}

#[test]
fn pasted_coil_and_datum_keep_the_selected_ancestor_occurrences() {
    use solidcraft_doc::construct::{AxisDef, GeoRef};
    use solidcraft_doc::{AxisRef, FeatureKind};

    for (repeated, different_parent, second_assembly) in [(false, false, false), (true, false, false), (true, true, false), (true, false, true)] {
        let mut s = Session::default();
        let assembly = component(&mut s, "Assembly");
        let assembly_occ = s.doc.occurrence_of(assembly).unwrap().id;
        let parent = component(&mut s, "Parent");
        let parent_occ = s.doc.occurrence_of(parent).unwrap().id;
        let leaf = component(&mut s, "Leaf");
        let leaf_occ = s.doc.occurrence_of(leaf).unwrap().id;
        let box_id = box2(&mut s);
        run(&mut s, "component.activate", json!({"component":assembly}));
        let selected = if repeated {
            run(&mut s, "occurrence.copy", json!({"component":parent,"parent":assembly,"translate":[80,0,0]}))["occurrence"].as_u64().unwrap()
        } else {
            parent_occ
        };
        let path = [assembly_occ, selected, leaf_occ];
        let edge = format!("F{box_id}:-x|F{box_id}:-y");
        run(
            &mut s,
            "solid.coil",
            json!({"axis":{"type":"placed_edge","body":"Cube","path":path,"author_path":[assembly_occ],"at":[0,0,1],"name":edge},
                   "diameter":12,"section_size":1,"pitch":4,"revolutions":1,"body_name":"Winding"}),
        );
        run(&mut s, "construct.axis.two_points", json!({"a":format!("o:{assembly_occ}/{selected}/{leaf_occ}/origin/O"),"b":{"point":[0,0,12]}}));
        run(&mut s, "component.activate", json!({"component":"root"}));
        let (cloned, mut author) = if different_parent {
            let target = component(&mut s, "Target");
            let target_occ = s.doc.occurrence_of(target).unwrap().id;
            let cloned = run(&mut s, "component.paste_new", json!({"component":assembly,"parent":target,"translate":[20,0,0]}));
            (cloned, vec![target_occ])
        } else if second_assembly {
            let source = run(&mut s, "occurrence.copy", json!({"component":assembly,"parent":0,"translate":[0,35,0]}));
            let occurrence = source["occurrence"].as_u64().unwrap();
            let cloned =
                run(&mut s, "component.paste_new", json!({"component":assembly,"occurrence":occurrence,"path":[occurrence],"translate":[20,0,0]}));
            (cloned, Vec::new())
        } else {
            (copy(&mut s, assembly), Vec::new())
        };
        let owner = cloned["component"].as_u64().unwrap();
        let root = cloned["occurrence"].as_u64().unwrap();
        author.push(root);
        let cloned_parent = s.doc.occurrences.iter().filter(|o| o.parent == owner).nth(usize::from(repeated)).unwrap();
        let cloned_leaf = s.doc.occurrences.iter().find(|o| o.parent == cloned_parent.component).unwrap();
        let expected = [author.as_slice(), &[cloned_parent.id, cloned_leaf.id]].concat();
        let mut features = s.doc.features.iter().filter(|f| f.component == owner);
        let FeatureKind::Coil { axis_ref: Some(AxisRef::Model { geo: GeoRef::PlacedEdge { path, author_path, .. } }), .. } =
            &features.next().unwrap().kind
        else {
            panic!("expected the copied Coil");
        };
        assert_eq!(path, &expected);
        assert_eq!(author_path, &author);
        let FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints { a: GeoRef::Datum { datum }, .. }, .. } = &features.next().unwrap().kind else {
            panic!("expected the copied datum axis");
        };
        assert_eq!(datum.path, expected);
    }
}

/// A Child placed in a Parent that is placed twice, copied from the Parent's second placement:
/// the copy sits in that placement, so its Coil edge and datum go through it, as its faces do,
/// not through the Parent's first placement.
#[test]
fn pasted_coil_and_datum_go_through_the_parents_second_placement() {
    use solidcraft_doc::construct::{AxisDef, GeoRef};
    use solidcraft_doc::{AxisRef, FeatureKind};

    let mut s = Session::default();
    let parent = component(&mut s, "Parent");
    let first = s.doc.occurrence_of(parent).unwrap().id;
    let child = component(&mut s, "Child");
    let leaf = s.doc.occurrence_of(child).unwrap().id;
    let box_id = box2(&mut s);
    let second = run(&mut s, "occurrence.copy", json!({"component":parent,"translate":[50,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":child,"occurrence":leaf,"path":[second,leaf]}));
    let edge = format!("F{box_id}:-x|F{box_id}:-y");
    run(
        &mut s,
        "solid.coil",
        json!({"axis":{"type":"placed_edge","body":"Cube","path":[second,leaf],"author_path":[second,leaf],"at":[0,0,1],"name":edge},
               "diameter":12,"section_size":1,"pitch":4,"revolutions":1,"body_name":"Winding"}),
    );
    run(&mut s, "construct.axis.two_points", json!({"a":format!("o:{second}/{leaf}/origin/O"),"b":{"point":[0,0,12]}}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let copied = run(&mut s, "component.paste_new", json!({"component":child,"occurrence":leaf,"path":[second,leaf],"translate":[10,0,0]}));
    let (owner, new_leaf) = (copied["component"].as_u64().unwrap(), copied["occurrence"].as_u64().unwrap());
    let expected = vec![second, new_leaf];
    assert_ne!(first, second);
    let mut features = s.doc.features.iter().filter(|f| f.component == owner);
    let mut kinds = features.by_ref().map(|f| &f.kind).filter(|k| matches!(k, FeatureKind::Coil { .. } | FeatureKind::ConstructionAxis { .. }));
    let Some(FeatureKind::Coil { axis_ref: Some(AxisRef::Model { geo: GeoRef::PlacedEdge { path, author_path, .. } }), .. }) = kinds.next() else {
        panic!("expected the copied Coil");
    };
    assert_eq!((path, author_path), (&expected, &expected));
    let Some(FeatureKind::ConstructionAxis { def: AxisDef::TwoPoints { a: GeoRef::Datum { datum }, .. }, .. }) = kinds.next() else {
        panic!("expected the copied datum axis");
    };
    assert_eq!(datum.path, expected);
}

#[test]
fn pasted_move_keeps_its_placed_edge_in_another_component() {
    use solidcraft_doc::FeatureKind;
    use solidcraft_doc::construct::GeoRef;

    let mut s = Session::default();
    let external = component(&mut s, "External");
    let external_path = vec![s.doc.occurrence_of(external).unwrap().id];
    let anchor = run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Anchor"}))["feature"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":"root"}));
    let part = component(&mut s, "Part");
    let part_occurrence = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "solid.box", json!({"base":[12,0,0],"length":2,"width":2,"height":2,"body_name":"Work"}));
    let moved = run(&mut s, "solid.move", json!({"bodies":["Work"],"axis":[0,0,1],"angle":"20 deg"}))["feature"].as_u64().unwrap();
    let name = format!("F{anchor}:-x|F{anchor}:-y");
    let mut doc = (*s.doc).clone();
    let FeatureKind::Move { rotate_about, .. } = &mut doc.feature_mut(moved).unwrap().kind else { panic!("expected a Move") };
    *rotate_about = Some(GeoRef::PlacedEdge {
        body: "Anchor".into(),
        path: external_path.clone(),
        author_path: vec![part_occurrence],
        at: [0., 0., 1.].into(),
        name: name.clone(),
    });
    // Exercise the persisted placed edge, including evaluation before and after the copy.
    let mut s = Session::new(doc);
    let result = s.model.result(moved).unwrap();
    assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
    let cloned = run(&mut s, "component.paste_new", json!({"component":part}));
    let owner = cloned["component"].as_u64().unwrap();
    let root = cloned["occurrence"].as_u64().unwrap();
    let (feature, edge) = s
        .doc
        .features
        .iter()
        .find_map(|feature| match &feature.kind {
            FeatureKind::Move { rotate_about: Some(edge), .. } if feature.component == owner => Some((feature, edge)),
            _ => None,
        })
        .unwrap();
    let GeoRef::PlacedEdge { body, path, author_path, name: copied_name, .. } = edge else { panic!("expected a placed edge") };
    assert_eq!(body.as_ref(), "Anchor");
    assert_eq!(path, &external_path);
    assert_eq!(author_path, &[root]);
    assert_eq!(copied_name, &name);
    let result = s.model.result(feature.id).unwrap();
    assert!(result.error.is_none() && result.warning.is_none(), "{result:?}");
}

/// Paste New of an imported assembly: the copy's parts are held by a rigid group of its own,
/// so the copy moves as one too, and unlocking one leaves the other held.
#[test]
fn paste_new_of_an_imported_assembly_copies_its_rigid_group() {
    let path = format!("{}/../../tests/step-conformance/cylinder_twice.step", env!("CARGO_MANIFEST_DIR"));
    let mut s = Session::default();
    let import = run(&mut s, "file.insert_step", json!({"path": path}))["component"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.rigid_groups.len(), 1);
    let copied = run(&mut s, "component.paste_new", json!({"component": import}))["component"].as_u64().unwrap();
    let [first, second] = s.doc.assembly.rigid_groups.as_slice() else { panic!("{:?}", s.doc.assembly.rigid_groups) };
    assert_eq!((first.component, second.component), (import, copied));
    assert_ne!(first.id, second.id);
    assert_eq!(s.doc.rigid_group_members(first).len(), s.doc.rigid_group_members(second).len());
    run(&mut s, "component.unlock", json!({"component": import}));
    assert!(s.doc.rigid_group_of(copied).is_some() && s.doc.rigid_group_of(import).is_none());
}

/// Paste New of an imported assembly: the copied Import records the copied component as the one
/// it made (#29633), so deleting it takes the copy and its parts, and the original stays whole.
#[test]
fn deleting_the_import_of_a_pasted_new_assembly_deletes_only_the_copy() {
    let path = format!("{}/../../tests/step-conformance/cylinder_twice.step", env!("CARGO_MANIFEST_DIR"));
    let mut s = Session::default();
    let original = run(&mut s, "file.insert_step", json!({"path": path}))["component"].as_u64().unwrap();
    let kept = (s.doc.components.clone(), s.doc.occurrences.clone(), s.doc.assembly.rigid_groups.clone());
    let bodies = s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    let copied = run(&mut s, "component.paste_new", json!({"component": original}))["component"].as_u64().unwrap();
    let import_in = |s: &Session, c: u64| s.doc.features.iter().find(|f| f.component == c && f.made_component.is_some()).unwrap().id;
    let (first, copy) = (import_in(&s, original), import_in(&s, copied));
    assert_eq!(s.doc.feature(first).unwrap().made_component, Some(original));
    assert_eq!(s.doc.feature(copy).unwrap().made_component, Some(copied));

    run(&mut s, "timeline.delete", json!({"feature": copy}));
    assert_eq!((s.doc.components.clone(), s.doc.occurrences.clone(), s.doc.assembly.rigid_groups.clone()), kept);
    assert_eq!(s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), bodies);
    assert!(s.doc.feature(first).is_some());
}

/// #11088: Component2 inside Component1 holds a disc (a Ø20 circle on XY extruded 3 mm) and a
/// sketch on the disc's top face with a concentric Ø6 circle cut 3 mm back through it. Paste (a
/// second placement) worked; Paste New of Component2 failed, "copied feature failed: selected
/// cylinder placement no longer exists". Pasted as a new component, from the second placement
/// and from the first, the copy builds with no failing feature, its sketch still attached to
/// its own disc's top, and holds the same holed disc: π (10² - 3²) 3 = 273π mm³.
#[test]
fn paste_new_copies_a_component_whose_sketch_sits_on_its_own_extruded_face() {
    let mut s = Session::default();
    let outer = component(&mut s, "Component1");
    let part = component(&mut s, "Component2");
    let base = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Sketch1"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[0,0],"radius":10}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":base,"distance":3,"body_name":"Body1"}));
    let top = run(&mut s, "sketch.create", json!({"plane":{"face":[5,0,3]},"name":"Sketch2"}));
    assert_eq!(top["attachment"], json!("exact_face"), "{top}");
    let hole = top["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(hole).unwrap().plane;
    let centre = solidcraft_kernel::api::Vec3::new(0.0, 0.0, 3.0) - plane.origin;
    run(&mut s, "sketch.circle.center", json!({"center":[centre.dot(plane.x),centre.dot(plane.y)],"radius":3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":hole,"distance":-3,"operation":"cut"}));
    let disc = 273.0 * std::f64::consts::PI;
    near(volume(&mut s, part), disc);
    let first = s.doc.occurrence_of(part).unwrap().id;
    let parent = s.doc.occurrence_of(outer).unwrap().id;
    let second = run(&mut s, "occurrence.copy", json!({"component":part,"translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":outer,"occurrence":parent,"path":[parent]}));
    for (occurrence, path) in [(second, vec![parent, second]), (first, vec![parent, first])] {
        let copied = run(&mut s, "component.paste_new", json!({"component":part,"occurrence":occurrence,"path":path,"translate":[0,40,0]}));
        let new = copied["component"].as_u64().unwrap();
        assert_ne!(new, part);
        let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
        assert!(failing.is_empty(), "{failing:?}");
        // The copy's second sketch, the one on its disc's top.
        let sketches: Vec<u64> = s
            .doc
            .features
            .iter()
            .filter(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. }))
            .map(|f| f.id)
            .collect();
        assert_eq!(sketches.len(), 2, "{sketches:?}");
        let sketch = sketches[1];
        assert!(matches!(s.placed_document().sketch_face_attachment(sketch, &s.model), solidcraft_doc::FaceAttachmentStatus::Healthy { .. }));
        near(volume(&mut s, new), disc);
    }
}

/// Paste New of a component whose face feature names no body (the only body of the design when the
/// feature was made, so a script or agent left it out). The copy starts exactly where its source
/// is, and its feature used to take the source's body, the first one under the pick: "copied
/// feature failed: no face at". Each copy holds what its source holds, its feature names the
/// copy's own body, and changing its size changes the copy alone.
#[test]
fn paste_new_copies_face_features_that_name_no_body() {
    for (cmd, params) in [
        ("solid.shell", json!({"faces":[[30,30,5]],"thickness":1})),
        ("solid.shell", json!({"faces":[],"thickness":1})),
        ("solid.offset_face", json!({"faces":[[30,30,5]],"distance":2})),
        ("solid.draft", json!({"faces":[[0,30,2.5]],"neutral":"XY","angle":5})),
        ("solid.dome", json!({"face":[30,30,5],"height":3})),
        ("solid.split_face", json!({"faces":[[30,30,5]],"plane":{"origin":[20,0,0],"normal":[1,0,0]}})),
        ("face.delete", json!({"faces":[[30,59.5,4.5]]})),
    ] {
        let mut s = Session::default();
        let part = component(&mut s, "Post");
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":60,"width":60,"height":5,"body_name":"Body"}));
        run(&mut s, "solid.chamfer", json!({"edges":[[30,60,5]],"distance":1}));
        let feature = run(&mut s, cmd, params)["feature"].as_u64().unwrap();
        let name = |s: &Session, id: u64| s.doc.feature(id).unwrap().kind.face_body().map(str::to_string);
        assert_eq!(name(&s, feature), None, "{cmd} named its body");
        let built = volume(&mut s, part);
        run(&mut s, "component.activate", json!({"component":0}));
        let copied = s.execute("component.paste_new", &json!({"component":part})).unwrap_or_else(|e| panic!("{cmd}: {e}"));
        let new = copied["component"].as_u64().unwrap();
        near(volume(&mut s, new), built);
        let kind = std::mem::discriminant(&s.doc.feature(feature).unwrap().kind);
        let own = s.doc.features.iter().find(|f| f.component == new && std::mem::discriminant(&f.kind) == kind).unwrap();
        let (id, parameter) = (own.id, own.param_names.first().cloned());
        let body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == new).unwrap().name.clone();
        assert_eq!(name(&s, id), Some(body), "{cmd}");
        // Split Face and Delete Face have no size.
        let Some(parameter) = parameter else { continue };
        run(&mut s, "parameters.change", json!({"name":parameter,"expression":"1.5"}));
        near(volume(&mut s, part), built);
        let changed = volume(&mut s, new);
        assert!((changed - built).abs() > 1.0, "{cmd}: {changed}");
    }
}

/// A Revolve To Object on a face of another body of its component: an XZ ring 5..8 by 4 about
/// Z, stopped by the x = 0 face of a 2 x 12 x 4 fence, a quarter turn, 39π, plus the fence's
/// 96. Paste New builds the copy with no failing feature, its target face anchored to the
/// copy's own fence (component and path), and the same volume.
#[test]
fn paste_new_copies_a_revolve_that_stops_at_a_face_of_its_own_component() {
    use solidcraft_doc::{FeatureKind, ObjectRef, construct::GeoRef};
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"corner":[0,0,-2],"length":2,"width":12,"height":4,"body_name":"Fence"}));
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"R"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[5,0],"p1":[8,4]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"sketch":"R","axis":"Z","operation":"new","to":{"face":[0,11,0]},"body_name":"B"}));
    let want = 96.0 + 39.0 * std::f64::consts::PI;
    near(volume(&mut s, part), want);
    run(&mut s, "component.activate", json!({"component":0}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(failing.is_empty(), "{failing:?}");
    let occurrence = s.doc.occurrence_of(new).unwrap().id;
    let revolve = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, FeatureKind::Revolve { .. })).unwrap();
    let FeatureKind::Revolve { to_ref: Some(ObjectRef(GeoRef::Plane { plane })), .. } = &revolve.kind else { panic!("{:?}", revolve.kind) };
    let anchor = super::super::sketch::face::anchor(plane).unwrap();
    assert_eq!(anchor.component, new, "{anchor:?}");
    assert!(anchor.path.last() == Some(&occurrence) || anchor.path.is_empty(), "{anchor:?}");
    near(volume(&mut s, new), want);
    near(volume(&mut s, part), want);
}

/// A Mirror across the x = 40 side of a 40 x 30 x 10 box of its component, the box picked with and
/// without its placement (#44259). Paste New builds the copy with no failing feature, its mirror
/// plane anchored to the copy's own box: that box made 50 long, the copy mirrors from x = 50, while
/// the original still mirrors from x = 40.
#[test]
fn paste_new_copies_a_mirror_across_a_face_of_its_own_component() {
    use solidcraft_doc::FeatureKind;
    for placed in [false, true] {
        let mut s = Session::default();
        let part = component(&mut s, "Part");
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":30,"height":10,"body_name":"Block"}));
        let mut mirror = json!({"bodies":["Block"],"plane":{"face":[40,15,5]}});
        if placed {
            mirror["placements"] = json!([[s.doc.occurrence_of(part).unwrap().id]]);
        }
        run(&mut s, "solid.mirror", mirror);
        near(volume(&mut s, part), 24000.0);
        run(&mut s, "component.activate", json!({"component":0}));
        let new = copy(&mut s, part)["component"].as_u64().unwrap();
        let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
        assert!(failing.is_empty(), "{failing:?}");
        near(volume(&mut s, new), 24000.0);

        let mirror = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, FeatureKind::Mirror { .. })).unwrap();
        let FeatureKind::Mirror { plane, .. } = &mirror.kind else { panic!("{:?}", mirror.kind) };
        let anchor = super::super::sketch::face::anchor(plane).unwrap();
        assert_eq!(anchor.component, new, "{anchor:?}");

        let mirrored = |s: &Session, component: u64| -> (f64, f64) {
            let mirror = s.doc.features.iter().find(|f| f.component == component && matches!(f.kind, FeatureKind::Mirror { .. })).unwrap().id;
            let state = s.model.state();
            let bounds = state.bodies.iter().find(|b| b.feature == mirror).unwrap().mesh().bounds();
            (bounds.min.x, bounds.max.x)
        };
        let block = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, FeatureKind::Box { .. })).unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 50}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        for (component, from, to) in [(part, 40.0, 80.0), (new, 50.0, 100.0)] {
            let (min, max) = mirrored(&s, component);
            near(min, from);
            near(max, to);
        }
    }
}

/// A Mirror (across the block's own x = 40 side) or a Pattern of three (one copy left out), made in a
/// component, of the 40 x 30 x 10 block of a component inside it (#44259). Each names the block by its
/// placement: Paste New refused the copy, which still named the original's. The copy names its own
/// block's, holds two blocks as the original does, and alone follows its block, made 50 long.
#[test]
fn paste_new_copies_a_mirror_or_pattern_of_a_body_of_a_component_inside() {
    use solidcraft_doc::{FeatureKind, PatternKind, PatternMemberIdentity, PatternMemberKey};
    for pattern in [false, true] {
        let mut s = Session::default();
        let sub = component(&mut s, "Sub");
        let part = run(&mut s, "component.create", json!({"name":"Part","parent":"Sub"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":30,"height":10,"body_name":"Block"}));
        run(&mut s, "component.activate", json!({"component":sub}));
        if pattern {
            let mut p = json!({"bodies":["Block"],"dir1":[1,0,0],"count1":3,"spacing1":60});
            let markers = s.pattern_markers("solid.pattern.rectangular", &p).unwrap();
            let left_out =
                markers.iter().find(|m| matches!(m.member.2, PatternMemberKey::Stable(PatternMemberIdentity::Body { .. }))).unwrap().member.clone();
            p["skip_members"] = json!([left_out]);
            run(&mut s, "solid.pattern.rectangular", p);
        } else {
            run(&mut s, "solid.mirror", json!({"bodies":["Block"],"plane":{"face":[40,15,5]}}));
        }
        // The placements a component's Mirror or Pattern names, a left-out copy's among them.
        let named = |s: &Session, component: u64| -> Vec<Vec<u64>> {
            let kinds = s.doc.features.iter().filter(|f| f.component == component).map(|f| &f.kind);
            kinds
                .flat_map(|kind| match kind {
                    FeatureKind::Mirror { placements, .. } => placements.clone(),
                    FeatureKind::Pattern { placements, pattern: PatternKind::Rectangular { skip_members, .. }, .. } => {
                        let left_out = skip_members.iter().map(|m| match &m.2 {
                            PatternMemberKey::Stable(PatternMemberIdentity::Body { path, .. }) => path.clone(),
                            other => panic!("{other:?}"),
                        });
                        placements.iter().cloned().chain(left_out).collect()
                    }
                    _ => Vec::new(),
                })
                .collect()
        };
        let count = if pattern { 2 } else { 1 };
        let own = vec![s.doc.occurrence_of(sub).unwrap().id, s.doc.occurrence_of(part).unwrap().id];
        assert_eq!(named(&s, sub), vec![own.clone(); count]);
        near(volume(&mut s, sub), 24000.0);

        run(&mut s, "component.activate", json!({"component":0}));
        let new = copy(&mut s, sub)["component"].as_u64().unwrap();
        let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
        assert!(failing.is_empty(), "{failing:?}");
        let inside = s.doc.occurrences.iter().find(|o| o.parent == new).unwrap();
        let (inside, new_part) = (inside.id, inside.component);
        assert_ne!(new_part, part);
        let copied = vec![s.doc.occurrence_of(new).unwrap().id, inside];
        assert_eq!(named(&s, new), vec![copied; count]);
        assert_eq!(named(&s, sub), vec![own; count]);
        near(volume(&mut s, new), 24000.0);

        let block = s.doc.features.iter().find(|f| f.component == new_part && matches!(f.kind, FeatureKind::Box { .. })).unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 50}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        near(volume(&mut s, new), 30000.0);
        near(volume(&mut s, sub), 24000.0);
        // Mirrored across the copy's own side, now at x = 50.
        if let Some(mirror) = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, FeatureKind::Mirror { .. })) {
            let state = s.model.state();
            let bounds = state.bodies.iter().find(|b| b.feature == mirror.id).unwrap().mesh().bounds();
            near(bounds.min.x, 50.0);
            near(bounds.max.x, 100.0);
        }
    }
}

/// A pattern that leaves out a copy of the block of a component inside it, and doesn't pick that block
/// itself (#44259): it copies the row of blocks and pins another pattern makes, or it no longer picks the
/// block. Paste New names the left-out copy by the copy's own block. The first was refused: the copy
/// had one block too many. In the second the left-out copy is still left out once the copy's pattern picks
/// its block again. Three blocks of 12,000 and four pins of 1,000, or one block and two pins.
#[test]
fn paste_new_takes_left_out_copies_along_where_the_pattern_does_not_pick_their_body() {
    use solidcraft_doc::{FeatureKind, PatternKind, PatternMemberIdentity, PatternMemberKey};
    for (of_a_pattern, total) in [(true, 40000.0), (false, 14000.0)] {
        let mut s = Session::default();
        let sub = component(&mut s, "Sub");
        let part = run(&mut s, "component.create", json!({"name":"Part","parent":"Sub"}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":40,"width":30,"height":10,"body_name":"Block"}));
        run(&mut s, "solid.box", json!({"corner":[0,0,20],"length":10,"width":10,"height":10,"body_name":"Pin","operation":"new"}));
        run(&mut s, "component.activate", json!({"component":sub}));
        let own = vec![s.doc.occurrence_of(sub).unwrap().id, s.doc.occurrence_of(part).unwrap().id];
        let mut row = json!({"bodies":["Block","Pin"],"dir1":[1,0,0],"count1":2,"spacing1":60,"name":"Row"});
        if of_a_pattern {
            run(&mut s, "solid.pattern.rectangular", row);
            let rows = json!({"features":["Row"],"dir1":[0,1,0],"count1":2,"spacing1":50,"skip_members":[[2,"Row",0]]});
            run(&mut s, "solid.pattern.rectangular", rows);
        } else {
            let markers = s.pattern_markers("solid.pattern.rectangular", &row).unwrap();
            let of_block =
                |key: &PatternMemberKey| matches!(key, PatternMemberKey::Stable(PatternMemberIdentity::Body { body, .. }) if body.0 == "Block");
            row["skip_members"] = json!([markers.iter().find(|m| of_block(&m.member.2)).unwrap().member]);
            let id = run(&mut s, "solid.pattern.rectangular", row)["feature"].as_u64().unwrap();
            run(&mut s, "timeline.edit", json!({"feature":id,"set":{"bodies":["Pin"],"placements":[own]}}));
        }
        let left_out = |s: &Session, component: u64| -> Vec<Vec<u64>> {
            let kinds = s.doc.features.iter().filter(|f| f.component == component).map(|f| &f.kind);
            kinds
                .flat_map(|kind| match kind {
                    FeatureKind::Pattern { pattern: PatternKind::Rectangular { skip_members, .. }, .. } => skip_members.as_slice(),
                    _ => &[],
                })
                .map(|member| match &member.2 {
                    PatternMemberKey::Stable(PatternMemberIdentity::Body { path, .. }) => path.clone(),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        assert_eq!(left_out(&s, sub), std::slice::from_ref(&own));
        near(volume(&mut s, sub), total);

        run(&mut s, "component.activate", json!({"component":0}));
        let new = copy(&mut s, sub)["component"].as_u64().unwrap();
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let inside = s.doc.occurrences.iter().find(|o| o.parent == new).unwrap();
        let (new_part, copied) = (inside.component, vec![s.doc.occurrence_of(new).unwrap().id, inside.id]);
        assert_eq!(left_out(&s, new), std::slice::from_ref(&copied));
        assert_eq!(left_out(&s, sub), [own]);
        near(volume(&mut s, new), total);
        if of_a_pattern {
            continue;
        }
        let state = s.model.state();
        let boxes = s.doc.features.iter().filter(|f| f.component == new_part && matches!(f.kind, FeatureKind::Box { .. }));
        let bodies: Vec<String> = boxes.map(|f| state.bodies.iter().find(|b| b.feature == f.id).unwrap().name.clone()).collect();
        let pattern = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, FeatureKind::Pattern { .. })).unwrap().id;
        assert_eq!(bodies.len(), 2);
        run(&mut s, "timeline.edit", json!({"feature":pattern,"set":{"bodies":bodies,"placements":[copied, copied]}}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        // The second pin alone: the second block is still left out.
        assert_eq!(s.model.state().bodies.iter().filter(|b| b.feature == pattern).count(), 1);
        near(volume(&mut s, new), total);
    }
}

/// A Mirror across a face of `Jig`, a box outside the component (#44259). Paste New builds the copy and
/// says it still uses that face, as for a sketch on one. Into another design it is refused by the jig's
/// name, also where a box of that name was made the same way: the copy would follow that one.
#[test]
fn a_copied_mirror_across_a_face_outside_its_component_reports_it() {
    let jig = |s: &mut Session| run(s, "solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"body_name":"Jig"}));
    let mut s = Session::default();
    jig(&mut s);
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"corner":[0,0,0],"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(&mut s, "solid.mirror", json!({"bodies":["Block"],"plane":{"face":[20,5,5]}}));
    run(&mut s, "component.activate", json!({"component":0}));
    let occ = s.doc.occurrence_of(part).unwrap().id;

    let mut target =
        Session { foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())), ..Session::default() };
    jig(&mut target);
    let before = target.doc.to_json();
    let error = target.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("exact face attachment to Jig"), "{error}");
    assert_eq!(target.doc.to_json(), before);

    let copied = copy(&mut s, part);
    assert!(
        copied["notices"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("retains external exact face attachment to Jig")),
        "{copied}"
    );
    assert!(s.model.results.iter().all(|r| r.error.is_none()));
    near(volume(&mut s, copied["component"].as_u64().unwrap()), 2000.0);
}

/// A Form Revolve of a cube's upright edge about another of its upright edges, in the cube's
/// component: Paste New builds the copy with no failing feature, and its profile edge and its
/// axis name the copy's cube's edges.
#[test]
fn paste_new_copies_a_form_revolve_about_an_edge_of_its_own_component() {
    use solidcraft_doc::{AxisRef, FeatureKind, construct::GeoRef, forms::PipeSource};
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Support"}));
    let mesh = s.model.state().body("Support").unwrap().mesh();
    let on = |p: &solidcraft_kernel::api::Vec3| (p.x - 20.0).abs() < 1e-8 && p.y.abs() < 1e-8;
    let profile = mesh.edges.iter().position(|edge| edge.first().is_some_and(on) && edge.last().is_some_and(on)).unwrap();
    run(&mut s, "form.revolve", json!({"body":"Support","edges":[profile],"axis":{"edge":[0,0,10]},"segments":2}));
    run(&mut s, "form.prototype.commit", json!({"name":"Sleeve","tolerance":0.01}));
    run(&mut s, "component.activate", json!({"component":0}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let failing: Vec<String> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect();
    assert!(failing.is_empty(), "{failing:?}");
    let copied = |of: fn(&FeatureKind) -> bool| s.doc.features.iter().find(|f| f.component == new && of(&f.kind)).unwrap();
    let cube = copied(|kind| matches!(kind, FeatureKind::Box { .. })).id;
    let FeatureKind::Form { definition, .. } = &copied(|kind| matches!(kind, FeatureKind::Form { .. })).kind else { panic!("the copy has no Form") };
    let pipe = definition.pipe.as_ref().unwrap();
    let Some(AxisRef::Model { geo: GeoRef::Edge { name: Some(axis), .. } }) = pipe.axis() else { panic!("{:?}", pipe.axis()) };
    assert_eq!(axis, &format!("F{cube}:-x|F{cube}:-y"));
    let PipeSource::Edges { edges, .. } = &pipe.source else { panic!("{:?}", pipe.source) };
    assert_eq!(edges[0].name, format!("F{cube}:+x|F{cube}:-y"));
}

fn occ_world_origin(s: &Session, path: &[u64]) -> [f64; 3] {
    let w = s.occurrence_placement(path).unwrap().world;
    [w[3][0], w[3][1], w[3][2]]
}

/// #27640: Paste New of a nested component hierarchy whose history includes `CapturePosition`
/// features must set `base_transform` on cloned occurrences so replay places children at 1x,
/// drop moves targeting uncloned external occurrences, and keep subsequent moves 1x.
#[test]
fn paste_new_nested_capture_position_and_external_moves_apply_once() {
    let mut s = Session::default();
    let ext_comp = component(&mut s, "External");
    let ext_occ = s.doc.occurrence_of(ext_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"ExtCube"}));

    run(&mut s, "component.activate", json!({"component":0}));
    let parent_comp = component(&mut s, "Parent");
    let parent_occ = s.doc.occurrence_of(parent_comp).unwrap().id;
    let child_comp = component(&mut s, "Child");
    let child_occ = s.doc.occurrence_of(child_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"body_name":"ChildCube"}));
    let grand_comp = component(&mut s, "Grandchild");
    let grand_occ = s.doc.occurrence_of(grand_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"GrandCube"}));

    // Move + CapturePosition inside Child (moving Grandchild), then inside Parent (moving Child + External).
    run(&mut s, "component.activate", json!({"component":child_comp,"occurrence":child_occ,"path":[parent_occ,child_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence":grand_occ,"path":[parent_occ,child_occ,grand_occ],"translate":[0,15,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));

    run(&mut s, "component.activate", json!({"component":parent_comp,"occurrence":parent_occ,"path":[parent_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"translate":[10,0,0],"capture":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":ext_occ,"path":[ext_occ],"translate":[0,0,5],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));

    let ext_before = occ_world_origin(&s, &[ext_occ]);
    let child_before = occ_world_origin(&s, &[parent_occ, child_occ]);
    let grand_before = occ_world_origin(&s, &[parent_occ, child_occ, grand_occ]);
    near(ext_before[2], 5.0);
    near(child_before[0], 10.0);
    near(grand_before[0], 10.0);
    near(grand_before[1], 15.0);

    // Paste New of Parent translated by +100 X.
    let copied = run(&mut s, "component.paste_new", json!({"component":parent_comp,"translate":[100,0,0]}));
    let new_parent = copied["component"].as_u64().unwrap();
    let new_parent_occ = copied["occurrence"].as_u64().unwrap();
    let new_child_occ = s.doc.occurrences.iter().find(|o| o.parent == new_parent).unwrap().id;
    let new_child_comp = s.doc.occurrences.iter().find(|o| o.id == new_child_occ).unwrap().component;
    let new_grand_occ = s.doc.occurrences.iter().find(|o| o.parent == new_child_comp).unwrap().id;

    // Cloned CapturePosition features must drop External and target cloned occurrences once.
    near(occ_world_origin(&s, &[ext_occ])[2], 5.0);
    let new_child_pos = occ_world_origin(&s, &[new_parent_occ, new_child_occ]);
    let new_grand_pos = occ_world_origin(&s, &[new_parent_occ, new_child_occ, new_grand_occ]);
    near(new_child_pos[0], 110.0);
    near(new_child_pos[1], 0.0);
    near(new_grand_pos[0], 110.0);
    near(new_grand_pos[1], 15.0);

    // Moving the pasted parent + Capture Position must also apply 1x to children/grandchildren.
    run(&mut s, "occurrence.move", json!({"occurrence":new_parent_occ,"path":[new_parent_occ],"translate":[0,50,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    let moved_grand_pos = occ_world_origin(&s, &[new_parent_occ, new_child_occ, new_grand_occ]);
    near(moved_grand_pos[0], 110.0);
    near(moved_grand_pos[1], 65.0);

    // Round-trip save/load preserves the exact 1x transforms.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let reopened_session = Session::new(reopened);
    let reopened_grand = occ_world_origin(&reopened_session, &[new_parent_occ, new_child_occ, new_grand_occ]);
    near(reopened_grand[0], 110.0);
    near(reopened_grand[1], 65.0);
}

/// A copied Capture Position drops the move of a placement outside the copy, and the names of
/// that move's inputs go with it: the copy keeps one name per input, the names of the move it
/// keeps (which its other features use), and opens as the design it saved.
#[test]
fn paste_new_capture_position_keeps_the_input_names_of_the_moves_it_keeps() {
    let mut s = Session::default();
    let ext_comp = component(&mut s, "External");
    let ext_occ = s.doc.occurrence_of(ext_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"ExtCube"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let parent_comp = component(&mut s, "Parent");
    let parent_occ = s.doc.occurrence_of(parent_comp).unwrap().id;
    let child_comp = component(&mut s, "Child");
    let child_occ = s.doc.occurrence_of(child_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"body_name":"ChildCube"}));
    run(&mut s, "component.activate", json!({"component":parent_comp,"occurrence":parent_occ,"path":[parent_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence":ext_occ,"path":[ext_occ],"translate":[0,0,5],"capture":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"translate":[10,0,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    let is_capture = |f: &&solidcraft_doc::Feature| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. });
    let source = s.doc.features.iter().find(is_capture).unwrap().clone();
    let moved: Vec<u64> = match &source.kind {
        solidcraft_doc::FeatureKind::CapturePosition { moves, .. } => moves.iter().map(|m| m.occurrence).collect(),
        _ => Vec::new(),
    };
    assert_eq!(moved, [ext_occ, child_occ]);
    assert_eq!(source.param_names.len(), 6, "{:?}", source.param_names);
    // A feature of the copied component that uses the kept move's X distance.
    let child_x = source.param_names[3].clone();
    run(&mut s, "solid.box", json!({"length":format!("{child_x} / 5"),"width":2,"height":2,"body_name":"Plate"}));
    run(&mut s, "component.activate", json!({"component":0}));

    let copied = run(&mut s, "component.paste_new", json!({"component":parent_comp,"translate":[100,0,0]}));
    let new_parent = copied["component"].as_u64().unwrap();
    let copy = s.doc.features.iter().filter(is_capture).find(|f| f.component == new_parent).unwrap().clone();
    assert_eq!(copy.param_names.len(), copy.kind.inputs().len(), "{:?}", copy.param_names);
    let plate = s.doc.features.iter().find(|f| f.component == new_parent && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap();
    let length = plate.kind.inputs()[0].1.clone();
    assert!(length.contains(copy.param_names[0].as_str()), "the plate's length {length} uses the copy's X distance {:?}", copy.param_names);
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    assert_eq!(reopened.feature(copy.id).unwrap().param_names, copy.param_names);
    assert_eq!(reopened.to_json(), saved, "the pasted design opens as it was saved");
}

/// #27640: Paste New when the copied hierarchy also has an uncaptured pending move and a
/// world-space captured move places every level at 1x, and suppressing/unsuppressing the cloned
/// `CapturePosition` restores 1x without double-applying the offset.
#[test]
fn paste_new_with_uncaptured_pending_move_and_world_capture_preserves_once() {
    let mut s = Session::default();
    let parent_comp = component(&mut s, "Parent");
    let parent_occ = s.doc.occurrence_of(parent_comp).unwrap().id;
    let child_comp = component(&mut s, "Child");
    let child_occ = s.doc.occurrence_of(child_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"ChildCube"}));
    let grand_comp = component(&mut s, "Grandchild");
    let grand_occ = s.doc.occurrence_of(grand_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"GrandCube"}));

    // Captured world move on Grandchild owned by Child, then captured local move + uncaptured
    // pending move on Child inside Parent.
    run(&mut s, "component.activate", json!({"component":child_comp,"occurrence":child_occ,"path":[parent_occ,child_occ]}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence":grand_occ,"path":[parent_occ,child_occ,grand_occ],"space":"world","translate":[0,12,0],"capture":false}),
    );
    run(&mut s, "component.capture_position", json!({}));

    run(&mut s, "component.activate", json!({"component":parent_comp,"occurrence":parent_occ,"path":[parent_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"translate":[8,0,0],"capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"translate":[4,0,0],"capture":false}));
    run(&mut s, "component.activate", json!({"component":0}));

    let copied = run(&mut s, "component.paste_new", json!({"component":parent_comp,"translate":[50,0,0]}));
    let new_parent = copied["component"].as_u64().unwrap();
    let new_parent_occ = copied["occurrence"].as_u64().unwrap();
    let new_child_occ = s.doc.occurrences.iter().find(|o| o.parent == new_parent).unwrap().id;
    let new_child_comp = s.doc.occurrences.iter().find(|o| o.id == new_child_occ).unwrap().component;
    let new_grand_occ = s.doc.occurrences.iter().find(|o| o.parent == new_child_comp).unwrap().id;

    let new_child_pos = occ_world_origin(&s, &[new_parent_occ, new_child_occ]);
    let new_grand_pos = occ_world_origin(&s, &[new_parent_occ, new_child_occ, new_grand_occ]);
    near(new_child_pos[0], 62.0);
    near(new_grand_pos[0], 62.0);
    near(new_grand_pos[1], 12.0);

    // Suppressing and unsuppressing the cloned CapturePosition inside new_parent keeps Child
    // cleanly reversible around its baseline (54 + 8 = 62, never 54 + 8 + 8).
    let cap_in_parent = s
        .doc
        .features
        .iter()
        .find(|f| f.component == new_parent && matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. }))
        .unwrap()
        .id;
    run(&mut s, "timeline.suppress", json!({"feature": cap_in_parent.to_string(), "suppressed": true}));
    near(occ_world_origin(&s, &[new_parent_occ, new_child_occ])[0], 54.0);
    run(&mut s, "timeline.suppress", json!({"feature": cap_in_parent.to_string(), "suppressed": false}));
    near(occ_world_origin(&s, &[new_parent_occ, new_child_occ])[0], 62.0);
}

fn mat_near(a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat) {
    for (col_a, col_b) in a.iter().zip(b.iter()) {
        for (x, y) in col_a.iter().zip(col_b.iter()) {
            near(*x, *y);
        }
    }
}

/// #27640: noncommuting captured 180-degree Z rotation plus an uncaptured local X translation
/// preserves the complete placement matrix across refresh and save/load.
#[test]
fn paste_new_captured_rotation_and_uncaptured_local_translation_preserves_full_matrix() {
    let mut s = Session::default();
    let parent_comp = component(&mut s, "Parent");
    let parent_occ = s.doc.occurrence_of(parent_comp).unwrap().id;
    let child_comp = component(&mut s, "Child");
    let child_occ = s.doc.occurrence_of(child_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":4,"height":2,"body_name":"ChildBox"}));

    run(&mut s, "component.activate", json!({"component":parent_comp,"occurrence":parent_occ,"path":[parent_occ]}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"axis":[0,0,1],"angle":"180 deg","capture":false}));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"path":[parent_occ,child_occ],"translate":[10,0,0],"capture":false}));
    run(&mut s, "component.activate", json!({"component":0}));

    let source_world = s.occurrence_placement(&[parent_occ, child_occ]).unwrap().world;
    let mut expected_world = source_world;
    expected_world[3][0] += 50.0;

    let copied = run(&mut s, "component.paste_new", json!({"component":parent_comp,"translate":[50,0,0]}));
    let new_parent = copied["component"].as_u64().unwrap();
    let new_parent_occ = copied["occurrence"].as_u64().unwrap();
    let new_child_occ = s.doc.occurrences.iter().find(|o| o.parent == new_parent).unwrap().id;

    let copied_world = s.occurrence_placement(&[new_parent_occ, new_child_occ]).unwrap().world;
    mat_near(&copied_world, &expected_world);

    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    let reopened_world = reopened.occurrence_placement(&[new_parent_occ, new_child_occ]).unwrap().world;
    mat_near(&reopened_world, &expected_world);
}

/// #27640: a world-space Capture Position move owned by the copied assembly whose path goes
/// through an external placement of a shared descendant must be rejected rather than silently
/// falling back to `path: None`.
#[test]
fn paste_new_refuses_world_capture_through_external_placement_of_shared_descendant() {
    let mut s = Session::default();
    let ext_comp = component(&mut s, "ExternalParent");
    let ext_occ = s.doc.occurrence_of(ext_comp).unwrap().id;
    let shared_comp = component(&mut s, "SharedChild");
    let shared_in_ext = s.doc.occurrence_of(shared_comp).unwrap().id;
    let grand_comp = component(&mut s, "Grandchild");
    let grand_occ = s.doc.occurrence_of(grand_comp).unwrap().id;
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"GrandBox"}));

    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":ext_occ,"path":[ext_occ],"axis":[0,0,1],"angle":"90 deg"}));

    let copied_comp = component(&mut s, "CopiedParent");
    let copied_occ = s.doc.occurrence_of(copied_comp).unwrap().id;
    run(&mut s, "occurrence.copy", json!({"component":shared_comp,"parent":copied_comp}));

    // Capture a world-space move on Grandchild through ExternalParent's rotated path while
    // CopiedParent is active so the CapturePosition feature lives inside CopiedParent.
    run(&mut s, "component.activate", json!({"component":copied_comp,"occurrence":copied_occ,"path":[copied_occ]}));
    run(
        &mut s,
        "occurrence.move",
        json!({"occurrence":grand_occ,"path":[ext_occ,shared_in_ext,grand_occ],"space":"world","translate":[10,0,0],"capture":false}),
    );
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "component.activate", json!({"component":0}));

    let err = s.execute("component.paste_new", &json!({"component":copied_comp,"translate":[40,0,0]})).unwrap_err().to_string();
    assert!(err.contains("outside the copied component tree"), "{err}");
}

/// A copied cut that keeps the material it removes keeps it under the copy's name: Paste New
/// names the copy's kept body `Slug (2)`, as the copied features after it call it, so the copied
/// Move of the slug moves the copy's slug, and the slug is not left as a new `BodyN` in place.
#[test]
fn paste_new_names_a_copied_cuts_kept_material_as_the_features_after_it_call_it() {
    let mut s = Session::default();
    let part = component(&mut s, "Plate");
    run(&mut s, "solid.box", json!({"length":40,"width":10,"height":10,"body_name":"Plate"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"Hole"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[6,4],"p1":[8,6]}));
    run(&mut s, "sketch.finish", json!({}));
    let cut =
        json!({"sketch":"Hole","distance":10,"operation":"cut","targets":["Plate"],"name":"Core","keep_removed":true,"body_names":["Slug","Spare"]});
    run(&mut s, "solid.extrude", cut);
    run(&mut s, "solid.move", json!({"bodies":["Slug"],"translate":[0,0,30]}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let state = s.model.state();
    let names: Vec<(&str, u64)> = state.bodies.iter().map(|b| (b.name.as_str(), b.component)).collect();
    let slug = state.body("Slug (2)").unwrap_or_else(|| panic!("the copy's kept material is `Slug (2)`: {names:?}"));
    assert_eq!(slug.component, new, "{names:?}");
    let m = solidcraft_kernel::measure(&slug.body).unwrap();
    near(m.volume, 40.0);
    near(m.centroid.z, 35.0);
    assert_eq!(names.len(), 4, "{names:?}");
    let core = s.doc.features.iter().find(|f| f.component == new && f.keep_removed).unwrap();
    // A name kept for more material than the cut keeps now is the copy's own too.
    assert_eq!(core.kept_names, ["Slug (2)", "Spare (2)"]);
    assert!(core.body_names.is_empty(), "{:?}", core.body_names);
}

/// A copy made by Paste New asks for its own bodies' names, not its source's: with a
/// configuration that suppresses the source and not the copy, the copy keeps `Plate (2)`, which
/// the copied features after it use, instead of taking `Plate` from the suppressed source.
#[test]
fn paste_new_copies_keep_their_names_where_a_configuration_suppresses_the_source() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"name":"First","length":10,"width":10,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,5]}));
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    let copied = |s: &Session| {
        s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().clone()
    };
    let first = copied(&s);
    let key = format!("suppress:{}", first.name);
    run(&mut s, "config.configure", json!({"params":[],"features":["First", first.name.clone()]}));
    run(&mut s, "config.row", json!({"name":"Both","values":{"suppress:First":false, key.clone():false}}));
    run(&mut s, "config.row", json!({"name":"Without","values":{"suppress:First":true, key.clone():false}}));
    run(&mut s, "config.activate", json!({"row":"Without"}));
    assert_eq!(copied(&s).body_names, ["Plate (2)"]);
    let moved = s.doc.features.iter().find(|f| f.component == new && matches!(f.kind, solidcraft_doc::FeatureKind::Move { .. })).unwrap().id;
    assert_eq!(s.model.result(moved).and_then(|r| r.error.clone()), None);
    let state = s.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    let plate = state.body("Plate (2)").unwrap_or_else(|| panic!("{names:?}"));
    near(solidcraft_kernel::measure(&plate.body).unwrap().centroid.z, 10.0);
    assert_eq!(names, ["Plate (2)"]);
    assert_eq!(copied(&s).requested_body_names, ["Plate (2)"]);
}

#[test]
fn paste_new_and_move_copy_keep_external_hole_on_reassigned_component() {
    for via_move_copy in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Body1"}));
        let created = run(&mut s, "component.from_bodies", json!({"bodies":["Body1"],"name":"Plate"}));
        let part = created["components"][0]["component"].as_u64().unwrap();
        let occ = s.doc.occurrence_of(part).unwrap().id;
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "solid.hole", json!({"position":[20,20,20],"diameter":6}));

        let expected_volume = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 9.0 * 20.0;
        near(volume(&mut s, part), expected_volume);
        let before = s.doc.to_json();

        let (new_comp, new_body_name) = if via_move_copy {
            run(&mut s, "solid.move", json!({"bodies":[],"occurrences":[[occ]],"translate":[0,80,0],"copy":true}));
            let new_occ = s.doc.occurrences.iter().filter(|o| o.parent == 0 && o.id != occ).max_by_key(|o| o.id).unwrap();
            let comp = new_occ.component;
            let state = s.model.state();
            let body = state.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap().name.clone();
            (comp, body)
        } else {
            let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,80,0]}));
            let comp = copied["component"].as_u64().unwrap();
            let state = s.model.state();
            let body = state.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap().name.clone();
            (comp, body)
        };

        near(volume(&mut s, new_comp), expected_volume);
        near(volume(&mut s, part), expected_volume);
        let props = run(&mut s, "component.properties", json!({"component":new_comp}));
        near(props["total"]["bbox"]["min"][1].as_f64().unwrap(), 80.0);
        near(props["total"]["bbox"]["max"][1].as_f64().unwrap(), 120.0);
        let state = s.model.state();
        let copied_mesh = state.body(&new_body_name).unwrap().mesh();
        assert!(!copied_mesh.contains(cad_values::Vec3::new(20.0, 20.0, 10.0)));
        assert!(copied_mesh.contains(cad_values::Vec3::new(5.0, 5.0, 10.0)));

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        near(volume(&mut s, new_comp), expected_volume);

        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        near(volume(&mut reopened, new_comp), expected_volume);

        let hole_diam = s
            .doc
            .features
            .iter()
            .find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. }))
            .unwrap()
            .param_names[0]
            .clone();
        run(&mut s, "parameters.change", json!({"name":hole_diam,"expression":"10 mm"}));
        let wider_hole = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 25.0 * 20.0;
        near(volume(&mut s, new_comp), wider_hole);
        near(volume(&mut s, part), expected_volume);
    }
}

#[test]
fn paste_new_and_move_copy_keep_external_move_on_reassigned_component() {
    for via_move_copy in [false, true] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":100,"width":50,"height":20,"body_name":"Body1"}));
        let created = run(&mut s, "component.from_bodies", json!({"bodies":["Body1"],"name":"Plate"}));
        let part = created["components"][0]["component"].as_u64().unwrap();
        let occ = s.doc.occurrence_of(part).unwrap().id;
        run(&mut s, "solid.move", json!({"bodies":["Body1"],"translate":[0,0,30]}));

        let before = s.doc.to_json();
        let new_comp = if via_move_copy {
            run(&mut s, "solid.move", json!({"bodies":[],"occurrences":[[occ]],"translate":[0,100,0],"copy":true}));
            s.doc.occurrences.iter().filter(|o| o.parent == 0 && o.id != occ).max_by_key(|o| o.id).unwrap().component
        } else {
            run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,100,0]}))["component"].as_u64().unwrap()
        };

        near(volume(&mut s, new_comp), 100_000.0);
        near(volume(&mut s, part), 100_000.0);
        let props = run(&mut s, "component.properties", json!({"component":new_comp}));
        near(props["total"]["bbox"]["min"][1].as_f64().unwrap(), 100.0);
        near(props["total"]["bbox"]["max"][1].as_f64().unwrap(), 150.0);
        near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 30.0);
        near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 50.0);

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        near(volume(&mut s, new_comp), 100_000.0);

        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        near(volume(&mut reopened, new_comp), 100_000.0);

        let copied_move =
            s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Move { .. })).unwrap().id;
        let move_z = s.doc.feature(copied_move).unwrap().param_names[2].clone();
        run(&mut s, "parameters.change", json!({"name":move_z,"expression":"50 mm"}));
        let props = run(&mut s, "component.properties", json!({"component":new_comp}));
        near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 50.0);
        near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 70.0);
        let orig_props = run(&mut s, "component.properties", json!({"component":part}));
        near(orig_props["total"]["bbox"]["min"][2].as_f64().unwrap(), 30.0);
    }
}

#[test]
fn paste_new_keeps_external_hole_and_move_on_owned_component_body() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Plate"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.hole", json!({"position":[20,20,20],"diameter":6}));
    run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,15]}));

    let expected_volume = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 9.0 * 20.0;
    let before = s.doc.to_json();
    let reply = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,80,0]}));
    assert_eq!(reply["frozen_bodies"], json!([]));
    assert_eq!(reply["notices"], json!([]));
    let new_comp = reply["component"].as_u64().unwrap();
    near(volume(&mut s, new_comp), expected_volume);
    near(volume(&mut s, part), expected_volume);
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    near(props["total"]["bbox"]["min"][1].as_f64().unwrap(), 80.0);
    near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 15.0);
    near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 35.0);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    near(volume(&mut s, new_comp), expected_volume);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), expected_volume);

    // Every feature in the copy's timeline edits the result, before and after the outside edits.
    let box_len =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().param_names[0]
            .clone();
    let hole_diam =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })).unwrap().param_names[0]
            .clone();
    let move_z =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Move { .. })).unwrap().param_names[2]
            .clone();
    run(&mut s, "parameters.change", json!({"name":box_len,"expression":"50 mm"}));
    near(volume(&mut s, new_comp), 50.0 * 40.0 * 20.0 - std::f64::consts::PI * 9.0 * 20.0);
    run(&mut s, "parameters.change", json!({"name":hole_diam,"expression":"10 mm"}));
    near(volume(&mut s, new_comp), 50.0 * 40.0 * 20.0 - std::f64::consts::PI * 25.0 * 20.0);
    run(&mut s, "parameters.change", json!({"name":move_z,"expression":"30 mm"}));
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 30.0);
    near(volume(&mut s, part), expected_volume);
}

#[test]
fn paste_new_keeps_later_owned_fillet_editable_after_external_cut() {
    for reassigned in [true, false] {
        let mut s = Session::default();
        let part = if reassigned {
            run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"body_name":"Plate"}));
            let created = run(&mut s, "component.from_bodies", json!({"bodies":["Plate"],"name":"Lid"}));
            created["components"][0]["component"].as_u64().unwrap()
        } else {
            let p = component(&mut s, "Lid");
            run(&mut s, "solid.box", json!({"length":40,"width":30,"height":5,"body_name":"Plate"}));
            p
        };
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "solid.hole", json!({"position":[20,15,5],"diameter":4}));
        run(&mut s, "component.activate", json!({"component":part}));
        run(&mut s, "solid.fillet", json!({"edges":[[20,0,5]],"radius":2}));
        run(&mut s, "component.activate", json!({"component":0}));

        let expected = |len: f64, radius: f64| {
            let removed_fillet = radius * radius * (1.0 - std::f64::consts::FRAC_PI_4) * len;
            let removed_hole = std::f64::consts::PI * 4.0 * 5.0;
            len * 30.0 * 5.0 - removed_hole - removed_fillet
        };
        near(volume(&mut s, part), expected(40.0, 2.0));

        let reply = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,-60,0]}));
        if !reassigned {
            assert_eq!(reply["frozen_bodies"], json!([]));
        }
        let new_comp = reply["component"].as_u64().unwrap();
        near(volume(&mut s, new_comp), expected(40.0, 2.0));
        near(volume(&mut s, part), expected(40.0, 2.0));

        let copied_radius = s
            .doc
            .features
            .iter()
            .find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. }))
            .unwrap()
            .param_names[0]
            .clone();
        run(&mut s, "parameters.change", json!({"name":copied_radius,"expression":"1 mm"}));
        near(volume(&mut s, new_comp), expected(40.0, 1.0));
        near(volume(&mut s, part), expected(40.0, 2.0));

        if !reassigned {
            let copied_box_len = s
                .doc
                .features
                .iter()
                .find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. }))
                .unwrap()
                .param_names[0]
                .clone();
            run(&mut s, "parameters.change", json!({"name":copied_box_len,"expression":"50 mm"}));
            near(volume(&mut s, new_comp), expected(50.0, 1.0));
            near(volume(&mut s, part), expected(40.0, 2.0));
        }
    }
}

#[test]
fn paste_new_preserves_internal_rotated_transfer_before_external_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":4,"width":3,"height":2,"body_name":"Foreign"}));
    let parent = component(&mut s, "Assembly");
    let a = component(&mut s, "A");
    let ao = s.doc.occurrence_of(a).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":ao,"translate":[10,0,0],"angle":90,"axis":[0,0,1],"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":a,"bodies":["Foreign"]}));
    run(&mut s, "component.activate", json!({"component":parent}));
    let b = component(&mut s, "B");
    let bo = s.doc.occurrence_of(b).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":bo,"translate":[0,20,0],"angle":90,"axis":[1,0,0],"capture":true}));
    run(&mut s, "component.move_bodies", json!({"component":b,"bodies":["Foreign"]}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.move", json!({"bodies":["Foreign"],"translate":[0,0,5]}));

    let before = s.model.state().body("Foreign").unwrap().mesh().bounds();
    copy(&mut s, parent);
    let after = s.model.state().body("Foreign (2)").unwrap().mesh().bounds();
    assert!(before.min.dist(after.min) < 1e-6);
    assert!(before.max.dist(after.max) < 1e-6);
}

#[test]
fn paste_new_ignores_external_sibling_body_in_shared_external_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":20,"width":10,"height":10,"body_name":"Plate"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.move", json!({"bodies":["Base","Plate"],"translate":[0,0,25]}));

    let new_comp = run(&mut s, "component.paste_new", json!({"component":part,"translate":[50,0,0]}))["component"].as_u64().unwrap();
    near(volume(&mut s, new_comp), 2000.0);
    let state = s.model.state();
    assert!(state.body("Base").is_some());
    assert_eq!(state.bodies.iter().filter(|b| b.name.starts_with("Base")).count(), 1);
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    near(props["total"]["bbox"]["min"][0].as_f64().unwrap(), 50.0);
    near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 25.0);
    near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 35.0);
}

#[test]
fn paste_new_drops_body_removed_by_external_feature() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Keep"}));
    run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"body_name":"Drop"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.remove", json!({"bodies":["Drop"]}));

    let new_comp = run(&mut s, "component.paste_new", json!({"component":part,"translate":[30,0,0]}))["component"].as_u64().unwrap();
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    assert_eq!(props["body_count"], 1);
    near(volume(&mut s, new_comp), 1000.0);
}

#[test]
fn paste_new_cross_design_keeps_external_hole_on_component() {
    let mut source = Session::default();
    let part = component(&mut source, "Plate");
    let occ = source.doc.occurrence_of(part).unwrap().id;
    run(&mut source, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Body1"}));
    run(&mut source, "component.activate", json!({"component":0}));
    run(&mut source, "solid.hole", json!({"position":[20,20,20],"diameter":6}));

    let expected_volume = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 9.0 * 20.0;
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
        ..Session::default()
    };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    let paths = pasted["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 1, "{pasted}");
    let occ_id = paths[0][0].as_u64().unwrap();
    let new_comp = target.doc.occurrences.iter().find(|o| o.id == occ_id).unwrap().component;
    assert_ne!(new_comp, 0);
    near(volume(&mut target, new_comp), expected_volume);
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&target.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), expected_volume);
}

#[test]
fn paste_new_refuses_mesh_body_modified_outside_component_clearly() {
    let path = three_cube_obj("external-move-mesh");
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    run(&mut s, "file.insert_mesh", json!({"path":path.to_string_lossy()}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Solid"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["X"]}));
    run(&mut s, "solid.move", json!({"bodies":["X"],"translate":[0,0,5]}));
    run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["X"]}));

    let err = s.execute("component.paste_new", &json!({"component":part})).unwrap_err().to_string();
    assert!(err.contains("mesh body modified outside the component"), "{err}");
}

#[test]
fn paste_new_handles_transferred_body_removed_externally() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Body1"}));
    run(&mut s, "appearance.assign", json!({"body":"Body1","faces":[[10,10,10]],"color":"#00ff00"}));
    let created = run(&mut s, "component.from_bodies", json!({"bodies":["Body1"],"name":"Plate"}));
    let part = created["components"][0]["component"].as_u64().unwrap();
    let occ = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "component.activate", json!({"component":part}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body2"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.remove", json!({"bodies":["Body1"]}));

    let before = s.doc.to_json();
    let new_comp = run(&mut s, "component.paste_new", json!({"component":part,"translate":[40,0,0]}))["component"].as_u64().unwrap();
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    assert_eq!(props["body_count"], 1);
    near(volume(&mut s, new_comp), 1000.0);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    near(volume(&mut s, new_comp), 1000.0);

    let mut target =
        Session { foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())), ..Session::default() };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[40,0,0]}));
    let paths = pasted["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 1, "{pasted}");
    let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
    assert_ne!(foreign_comp, 0);
    near(volume(&mut target, foreign_comp), 1000.0);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), 1000.0);
}

#[test]
fn paste_new_keeps_reentry_after_external_departure_and_move() {
    for reassigned in [false, true] {
        let mut s = Session::default();
        let part = if reassigned {
            run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Body1"}));
            let created = run(&mut s, "component.from_bodies", json!({"bodies":["Body1"],"name":"Part"}));
            created["components"][0]["component"].as_u64().unwrap()
        } else {
            let p = component(&mut s, "Part");
            run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Body1"}));
            p
        };
        let occ = s.doc.occurrence_of(part).unwrap().id;
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Body1"]}));
        run(&mut s, "solid.move", json!({"bodies":["Body1"],"translate":[0,0,30]}));
        run(&mut s, "component.move_bodies", json!({"component":part,"bodies":["Body1"]}));
        run(&mut s, "solid.hole", json!({"position":[20,20,50],"diameter":6}));

        let expected_volume = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 9.0 * 20.0;
        let before = s.doc.to_json();
        let new_comp = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,80,0]}))["component"].as_u64().unwrap();
        near(volume(&mut s, new_comp), expected_volume);
        near(volume(&mut s, part), expected_volume);
        let props = run(&mut s, "component.properties", json!({"component":new_comp}));
        near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 30.0);
        near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 50.0);

        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())),
            ..Session::default()
        };
        let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
        let paths = pasted["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 1, "{pasted}");
        let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
        near(volume(&mut target, foreign_comp), expected_volume);

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        near(volume(&mut s, new_comp), expected_volume);

        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        near(volume(&mut reopened, new_comp), expected_volume);

        let hole_diam = s
            .doc
            .features
            .iter()
            .find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. }))
            .unwrap()
            .param_names[0]
            .clone();
        run(&mut s, "parameters.change", json!({"name":hole_diam,"expression":"10 mm"}));
        let wider_hole = 40.0 * 40.0 * 20.0 - std::f64::consts::PI * 25.0 * 20.0;
        near(volume(&mut s, new_comp), wider_hole);
        near(volume(&mut s, part), expected_volume);
    }
}

#[test]
fn paste_new_rebinds_sketch_face_anchor_after_external_move() {
    for reassigned in [false, true] {
        let mut s = Session::default();
        let part = if reassigned {
            run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Plate"}));
            let created = run(&mut s, "component.from_bodies", json!({"bodies":["Plate"],"name":"Part"}));
            created["components"][0]["component"].as_u64().unwrap()
        } else {
            let p = component(&mut s, "Part");
            run(&mut s, "solid.box", json!({"length":40,"width":40,"height":20,"body_name":"Plate"}));
            p
        };
        let occ = s.doc.occurrence_of(part).unwrap().id;
        run(&mut s, "component.activate", json!({"component":0}));
        run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,15]}));

        run(&mut s, "component.activate", json!({"component":part}));
        run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,5]}));
        let top1 = run(&mut s, "sketch.create", json!({"plane":{"face":[20,20,40]}}));
        assert_eq!(top1["attachment"], json!("exact_face"), "{top1}");
        let sk1 = top1["sketch"].as_u64().unwrap();
        let plane1 = s.model.state().sketch(sk1).unwrap().plane;
        let c1 = cad_values::Vec3::new(20.0, 20.0, 40.0) - plane1.origin;
        run(&mut s, "sketch.circle.center", json!({"center":[c1.dot(plane1.x),c1.dot(plane1.y)],"radius":5}));
        run(&mut s, "sketch.finish", json!({}));
        let ext = run(&mut s, "solid.extrude", json!({"sketch":sk1,"distance":10,"operation":"join"}))["feature"].as_u64().unwrap();
        let top2 = run(&mut s, "sketch.create", json!({"plane":{"face":[20,20,50]}}));
        assert_eq!(top2["attachment"], json!("exact_face"), "{top2}");
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "component.activate", json!({"component":0}));

        let expected = |h: f64| 40.0 * 40.0 * 20.0 + std::f64::consts::PI * 25.0 * h;
        near(volume(&mut s, part), expected(10.0));
        let before = s.doc.to_json();

        let reply = run(&mut s, "component.paste_new", json!({"component":part,"translate":[80,0,0]}));
        let new_comp = reply["component"].as_u64().unwrap();
        if !reassigned {
            assert_eq!(reply["frozen_bodies"], json!([]));
        }
        near(volume(&mut s, new_comp), expected(10.0));
        let props = run(&mut s, "component.properties", json!({"component":new_comp}));
        near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 20.0);
        near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 50.0);

        let copied_sketches: Vec<_> =
            s.doc.features.iter().filter(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).collect();
        assert_eq!(copied_sketches.len(), 2);
        let first_anchor = crate::cmd::sketch::face::anchor(match &copied_sketches[0].kind {
            solidcraft_doc::FeatureKind::Sketch { plane, .. } => plane,
            _ => panic!("expected sketch"),
        })
        .unwrap();
        if reassigned {
            assert!(matches!(first_anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Imported { .. })), "{first_anchor:?}");
        } else {
            assert!(matches!(first_anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Box { .. })), "{first_anchor:?}");
        }
        let second_anchor = crate::cmd::sketch::face::anchor(match &copied_sketches[1].kind {
            solidcraft_doc::FeatureKind::Sketch { plane, .. } => plane,
            _ => panic!("expected sketch"),
        })
        .unwrap();
        assert!(!matches!(second_anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Imported { .. })), "{second_anchor:?}");
        match s.placed_document().sketch_face_attachment(copied_sketches[0].id, &s.model) {
            solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } => near(plane.origin.z, 40.0),
            other => panic!("expected healthy first attachment, got {other:?}"),
        }
        match s.placed_document().sketch_face_attachment(copied_sketches[1].id, &s.model) {
            solidcraft_doc::FaceAttachmentStatus::Healthy { plane, .. } => near(plane.origin.z, 50.0),
            other => panic!("expected healthy second attachment, got {other:?}"),
        }
        let model_state = s.model.state();
        for copied_sketch in &copied_sketches {
            let solved = model_state.sketch(copied_sketch.id).unwrap();
            assert!(solved.sketch.links.iter().all(|l| !l.lost), "lost link in {:?}", solved.sketch.links);
        }

        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())),
            ..Session::default()
        };
        let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[80,0,0]}));
        let paths = pasted["paths"].as_array().unwrap();
        assert_eq!(paths.len(), 1, "{pasted}");
        let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
        near(volume(&mut target, foreign_comp), expected(10.0));

        let orig_dist = s.doc.feature(ext).unwrap().param_names[0].clone();
        let copied_ext =
            s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).unwrap();
        let copied_dist = copied_ext.param_names[0].clone();
        assert_ne!(orig_dist, copied_dist);
        run(&mut s, "parameters.change", json!({"name":copied_dist,"expression":"20 mm"}));
        near(volume(&mut s, new_comp), expected(20.0));
        near(volume(&mut s, part), expected(10.0));

        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.to_json(), before);
        run(&mut s, "edit.redo", json!({}));
        near(volume(&mut s, new_comp), expected(10.0));

        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
        near(volume(&mut reopened, new_comp), expected(10.0));
    }
}

#[test]
fn paste_new_rebinds_config_face_column_after_external_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Other"}));
    let part = component(&mut s, "Configured");
    let box_id = run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Plate"}))["feature"].as_u64().unwrap();
    let target = solidcraft_doc::config::ConfigFaceTarget {
        body: "Plate".into(),
        origin_feature: box_id,
        name: format!("F{box_id}:+z"),
        point: cad_values::Vec3::new(10.0, 10.0, 10.0),
        certificate: None,
    };
    // Configure an unrelated root body column before `Plate` so `clone_targets` skips earlier columns.
    run(&mut s, "config.configure", json!({"materials":["Other"],"face_appearances":[target]}));
    let face_key = s.doc.config_key(&solidcraft_doc::config::Column::FaceAppearance(target));
    run(&mut s, "config.row", json!({"name":"Painted","values":{face_key:{"name":"Custom","color":[0,255,0],"opacity":1.0}}}));

    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,15]}));

    let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[50,0,0]}))["component"].as_u64().unwrap();
    run(&mut s, "config.activate", json!({"row":"Painted"}));
    let state = s.model.state();
    let body = state.bodies.iter().find(|b| b.component == copied).unwrap();
    assert!(s.doc.face_colors(body).iter().any(|(_, look)| look.color == [0, 255, 0]));
    assert!(s.doc.configuration_style_status(&state).is_ok());

    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    let mut model = solidcraft_doc::Model::default();
    model.evaluate(&reopened);
    assert!(reopened.configuration_style_status(&model.state()).is_ok());
}

#[test]
fn paste_new_handles_owned_body_departed_and_removed_externally() {
    let mut s = Session::default();
    let part = component(&mut s, "Plate");
    let occ = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"body_name":"Body1"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body2"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.move_bodies", json!({"component":0,"bodies":["Body1"]}));
    run(&mut s, "solid.remove", json!({"bodies":["Body1"]}));

    let before = s.doc.to_json();
    let new_comp = run(&mut s, "component.paste_new", json!({"component":part,"translate":[40,0,0]}))["component"].as_u64().unwrap();
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    assert_eq!(props["body_count"], 1);
    near(volume(&mut s, new_comp), 1000.0);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    near(volume(&mut s, new_comp), 1000.0);

    let mut target =
        Session { foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())), ..Session::default() };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[40,0,0]}));
    let paths = pasted["paths"].as_array().unwrap();
    assert_eq!(paths.len(), 1, "{pasted}");
    let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
    near(volume(&mut target, foreign_comp), 1000.0);

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), 1000.0);
}

#[test]
fn paste_new_brings_external_edits_in_on_rotated_component_and_sketch_cut() {
    let mut s = Session::default();
    let part = component(&mut s, "RotatedPart");
    let occ = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "occurrence.move", json!({"occurrence":occ,"translate":[50,0,0],"angle":"90 deg","axis":[0,0,1],"capture":true}));
    run(&mut s, "solid.box", json!({"length":40,"width":20,"height":10,"body_name":"Plate"}));

    // Outside edits from root: picked-position hole, component-frame cylinder cut, move, and root sketch extrude cut.
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.hole", json!({"position":[40,10,10],"diameter":4}));
    run(&mut s, "solid.cylinder", json!({"base":[40,20,0],"radius":3,"height":10,"operation":"cut","targets":["Plate"]}));
    run(&mut s, "solid.move", json!({"bodies":["Plate"],"translate":[0,0,5]}));
    let sk = run(&mut s, "sketch.create", json!({"plane":{"origin":[0,0,15],"x_dir":[1,0,0],"y_dir":[0,1,0]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center":[40,30],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":sk,"distance":-10,"operation":"cut","targets":["Plate"]}));

    let expected = |len: f64, hole_diam: f64| {
        let box_vol = len * 20.0 * 10.0;
        let r = hole_diam * 0.5;
        let hole_vol = std::f64::consts::PI * r * r * 10.0;
        let cyl_vol = std::f64::consts::PI * 9.0 * 10.0;
        let ext_vol = std::f64::consts::PI * 4.0 * 10.0;
        box_vol - hole_vol - cyl_vol - ext_vol
    };
    near(volume(&mut s, part), expected(40.0, 4.0));
    let before = s.doc.to_json();

    let reply = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,80,0]}));
    assert_eq!(reply["frozen_bodies"], json!([]));
    assert_eq!(reply["notices"], json!([]), "{reply}");
    let new_comp = reply["component"].as_u64().unwrap();
    near(volume(&mut s, new_comp), expected(40.0, 4.0));

    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 5.0);
    near(props["total"]["bbox"]["max"][2].as_f64().unwrap(), 15.0);

    // Cross-design Paste from Design works with the pulled-in external features and sketch.
    let mut target =
        Session { foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())), ..Session::default() };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    let paths = pasted["paths"].as_array().unwrap();
    let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
    near(volume(&mut target, foreign_comp), expected(40.0, 4.0));

    // Editing Part's own earlier Box AND brought-in Hole/Move all update `new_comp` independently.
    let box_len =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap().param_names[0]
            .clone();
    let hole_diam =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Hole { .. })).unwrap().param_names[0]
            .clone();
    let move_z =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Move { .. })).unwrap().param_names[2]
            .clone();
    run(&mut s, "parameters.change", json!({"name":box_len,"expression":"50 mm"}));
    near(volume(&mut s, new_comp), expected(50.0, 4.0));
    run(&mut s, "parameters.change", json!({"name":hole_diam,"expression":"6 mm"}));
    near(volume(&mut s, new_comp), expected(50.0, 6.0));
    run(&mut s, "parameters.change", json!({"name":move_z,"expression":"20 mm"}));
    let props = run(&mut s, "component.properties", json!({"component":new_comp}));
    near(props["total"]["bbox"]["min"][2].as_f64().unwrap(), 20.0);
    near(volume(&mut s, part), expected(40.0, 4.0));

    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    near(volume(&mut s, new_comp), expected(40.0, 4.0));

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), expected(40.0, 4.0));
}

#[test]
fn paste_new_folds_earlier_features_with_notice_when_external_combine_uses_outside_tool() {
    let mut s = Session::default();
    let part = component(&mut s, "PlatePart");
    let occ = s.doc.occurrence_of(part).unwrap().id;
    run(&mut s, "solid.box", json!({"length":40,"width":40,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.fillet", json!({"edges":[[20,0,10]],"radius":2}));

    // Outside Combine using an outside tool body cannot be brought in as PlatePart's own feature.
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "solid.cylinder", json!({"base":[20,20,0],"radius":5,"height":10,"body_name":"Cutter"}));
    run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Cutter"],"operation":"cut","name":"ExternalCut"}));

    // Later own features on Plate after the outside Combine stay live and editable.
    run(&mut s, "component.activate", json!({"component":part}));
    run(&mut s, "solid.chamfer", json!({"edges":[[40,20,0]],"distance":1}));
    let top = run(&mut s, "sketch.create", json!({"plane":{"face":[20,30,10]}}));
    assert_eq!(top["attachment"], json!("exact_face"), "{top}");
    let sk = top["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(sk).unwrap().plane;
    let c = cad_values::Vec3::new(30.0, 30.0, 10.0) - plane.origin;
    run(&mut s, "sketch.circle.center", json!({"center":[c.dot(plane.x),c.dot(plane.y)],"radius":3}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":sk,"distance":5,"operation":"join"}));
    run(&mut s, "component.activate", json!({"component":0}));

    let expected = |chamfer_d: f64, boss_h: f64| {
        let base = 40.0 * 40.0 * 10.0;
        let fillet = 2.0 * 2.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 40.0;
        let cut = std::f64::consts::PI * 25.0 * 10.0;
        let chamfer = 0.5 * chamfer_d * chamfer_d * 40.0;
        let boss = std::f64::consts::PI * 9.0 * boss_h;
        base - fillet - cut - chamfer + boss
    };
    near(volume(&mut s, part), expected(1.0, 5.0));
    let before = s.doc.to_json();

    let reply = run(&mut s, "component.paste_new", json!({"component":part,"translate":[80,0,0]}));
    assert_eq!(reply["frozen_bodies"], json!(["Plate"]));
    let notices: Vec<String> = serde_json::from_value(reply["notices"].clone()).unwrap();
    assert!(notices.iter().any(|n| n.contains("Plate copied as it was after ExternalCut") && n.contains("folded into the copy")), "{notices:?}");
    let new_comp = reply["component"].as_u64().unwrap();
    near(volume(&mut s, new_comp), expected(1.0, 5.0));

    // Zero dead earlier Box or pre-cut Fillet in the copy's timeline.
    assert!(
        !s.doc.features.iter().any(
            |f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. } | solidcraft_doc::FeatureKind::Fillet { .. })
        ),
        "folded earlier features must be dropped, not left dead"
    );

    // Post-cut Sketch is rebound onto the Import certificate and has zero lost links.
    let copied_sketch =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap();
    let anchor = crate::cmd::sketch::face::anchor(match &copied_sketch.kind {
        solidcraft_doc::FeatureKind::Sketch { plane, .. } => plane,
        _ => panic!("expected sketch"),
    })
    .unwrap();
    assert!(matches!(anchor.target.certificate, Some(solidcraft_doc::config::FaceCertificate::Imported { .. })), "{anchor:?}");
    assert!(matches!(s.placed_document().sketch_face_attachment(copied_sketch.id, &s.model), solidcraft_doc::FaceAttachmentStatus::Healthy { .. }));
    let state = s.model.state();
    assert!(state.sketch(copied_sketch.id).unwrap().sketch.links.iter().all(|l| !l.lost));

    // Later Chamfer and Extrude both edit the copy independently.
    let chamfer_dist =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Chamfer { .. })).unwrap().param_names
            [0]
        .clone();
    let ext_dist =
        s.doc.features.iter().find(|f| f.component == new_comp && matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).unwrap().param_names
            [0]
        .clone();
    run(&mut s, "parameters.change", json!({"name":chamfer_dist,"expression":"2 mm"}));
    near(volume(&mut s, new_comp), expected(2.0, 5.0));
    run(&mut s, "parameters.change", json!({"name":ext_dist,"expression":"10 mm"}));
    near(volume(&mut s, new_comp), expected(2.0, 10.0));
    near(volume(&mut s, part), expected(1.0, 5.0));

    let mut target =
        Session { foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occ]]).unwrap())), ..Session::default() };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[80,0,0]}));
    let paths = pasted["paths"].as_array().unwrap();
    let foreign_comp = target.doc.occurrences.iter().find(|o| o.id == paths[0][0].as_u64().unwrap()).unwrap().component;
    near(volume(&mut target, foreign_comp), expected(1.0, 5.0));

    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    near(volume(&mut s, new_comp), expected(1.0, 5.0));

    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.doc.features.iter().all(|f| reopened.model.result(f.id).is_some_and(|r| r.error.is_none())));
    near(volume(&mut reopened, new_comp), expected(1.0, 5.0));
}

/// A decal on a part's face comes with a copy of the part, on the copy's own face: Paste New shows it
/// where the original shows its own, the original keeps its decal, and pasting the part into another
/// design brings it too.
#[test]
fn a_pasted_copy_keeps_its_decals_on_its_own_faces() {
    let png = || {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        b.extend(20u32.to_be_bytes());
        b.extend(10u32.to_be_bytes());
        b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        crate::tests::image_file(&b)
    };
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    let (part_id, occurrence) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    run(&mut s, "canvas.decal", json!({"path": png(), "face": [10, 5, 5], "width": 4, "name": "Logo"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    // The original stands moved and turned, so a copy that read the decal in the wrong frame shows it elsewhere.
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": [0, 40, 0]}));
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 40, 0]}));
    let shown = |s: &Session, name: &str| {
        let (vals, _) = s.doc.param_values();
        let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
        let plane = s.doc.canvas_plane(&vals, c, &s.model.state()).unwrap();
        (c.component, plane.to_world(c.center))
    };
    let (_, original) = shown(&s, "Logo");
    let before = s.doc.to_json();

    let copied = run(&mut s, "component.paste_new", json!({"component": part_id, "translate": [0, 0, 50]}));
    let new = copied["component"].as_u64().unwrap();
    assert_eq!(s.doc.canvases.len(), 2, "{copied}");
    let (_, still) = shown(&s, "Logo");
    assert_eq!((still.x, still.y, still.z), (original.x, original.y, original.z), "the original's decal stays where it was");
    let name = s.doc.canvases.iter().find(|c| c.component == new).map(|c| c.name.clone()).expect("the copy has a decal");
    assert_ne!(name, "Logo");
    let (component, copy) = shown(&s, &name);
    assert_eq!(component, new);
    near(copy.x, original.x);
    near(copy.y, original.y);
    near(copy.z, original.z + 50.0);

    // Another design gets the part with its decal.
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap())),
        ..Session::default()
    };
    run(&mut target, "component.paste_from_design", json!({}));
    assert_eq!(target.doc.canvases.len(), 1);

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc.canvases.len(), 2);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.doc.canvases.len(), 2);
    let (_, again) = shown(&reopened, &name);
    near(again.z, original.z + 50.0);
}

/// A tiny PNG, as `canvas.insert` takes it.
fn tiny_image() -> String {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(20u32.to_be_bytes());
    b.extend(10u32.to_be_bytes());
    b.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
    crate::tests::image_file(&b)
}

/// The world centre of the image `name`.
fn image_centre(s: &Session, name: &str) -> cad_values::Vec3 {
    let (vals, _) = s.doc.param_values();
    let c = s.doc.canvases.iter().find(|c| c.name == name).unwrap();
    s.doc.canvas_plane(&vals, c, &s.model.state()).unwrap().to_world(c.center)
}

/// An image on one of the part's own construction planes moves with the copy: the copy's lies on
/// the copied plane, not on the original's.
#[test]
fn a_pasted_copys_image_lies_on_the_copied_construction_plane() {
    let mut s = Session::default();
    let part_id = run(&mut s, "component.create", json!({"name":"Part","grounded":false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    run(&mut s, "construct.plane.offset", json!({"base":{"face":[5,5,10]},"offset":2,"name":"Above"}));
    run(&mut s, "canvas.insert", json!({"path": tiny_image(), "plane": "Above", "center": [5, 5], "name": "Pic"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let original = image_centre(&s, "Pic");
    run(&mut s, "component.paste_new", json!({"component": part_id, "translate": [0, 0, 50]}));
    assert_eq!(s.doc.canvases.len(), 2);
    let copy = s.doc.canvases[1].clone();
    let (solidcraft_doc::PlaneRef::Construction { feature, .. }, solidcraft_doc::PlaneRef::Construction { feature: first, .. }) =
        (&copy.plane, &s.doc.canvases[0].plane)
    else {
        panic!("{:?}", copy.plane)
    };
    assert_ne!(feature, first, "the copy's image is on the copy's plane");
    let moved = image_centre(&s, &copy.name);
    near(moved.x, original.x);
    near(moved.y, original.y);
    near(moved.z, original.z + 50.0);
}

/// An image that lies on something the copy does not get (a face of another part's body, a
/// sketch outside the part) is left out of the copy and named, never shown where the original is.
#[test]
fn a_pasted_copy_leaves_out_an_image_on_something_outside_the_part() {
    let mut s = Session::default();
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let rect = run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,20]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "component.create", json!({"name":"Other","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[100,0,0],"body_name":"Far"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let part_id = run(&mut s, "component.create", json!({"name":"Part","grounded":false}))["component"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    run(&mut s, "canvas.decal", json!({"path": tiny_image(), "face": [105, 5, 10], "width": 4, "name": "Logo"}));
    let id = run(&mut s, "canvas.insert", json!({"path": tiny_image(), "plane": "XY", "width": 10, "name": "Pic"}))["canvas"].as_u64().unwrap();
    let corner = |k: &str| rect["corners"][k].as_str().unwrap().to_string();
    let anchor = json!({"sketch": sketch, "bottom_left": corner("bottom_left"), "bottom_right": corner("bottom_right")});
    run(&mut s, "canvas.edit", json!({"canvas": id, "anchor": anchor}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let reply = run(&mut s, "component.paste_new", json!({"component": part_id, "translate": [0, 0, 50]}));
    assert_eq!(s.doc.canvases.len(), 2, "{reply}");
    let notices = reply["notices"].to_string();
    assert!(notices.contains("image Logo stays") && notices.contains("image Pic stays"), "{notices}");
}

/// An image's offset typed with a parameter keeps reading the part's own value in another design
/// that already has that name.
#[test]
fn a_part_pasted_from_another_design_keeps_its_images_offset() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"lift","expression":"10 mm"}));
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    run(&mut s, "canvas.insert", json!({"path": tiny_image(), "plane": "XY", "offset": "lift", "name": "Pic"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let original = image_centre(&s, "Pic");
    let mut target = Session::default();
    run(&mut target, "parameters.add", json!({"name":"lift","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let copy = target.doc.canvases[0].name.clone();
    near(image_centre(&target, &copy).z, original.z);
}

/// A part's quantity and built part number keep reading the parameters they name when the part is
/// pasted into another design: those parameters come along, renamed where the name is taken.
#[test]
fn a_part_pasted_from_another_design_keeps_the_parameters_its_quantity_and_part_number_name() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"span","expression":"500 mm"}));
    run(&mut s, "parameters.add", json!({"name":"code","expression":"7 mm"}));
    let unit = run(&mut s, "component.create", json!({"name":"Unit","grounded":false}));
    let (unit_id, occurrence) = (unit["component"].as_u64().unwrap(), unit["occurrence"].as_u64().unwrap());
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Cube"}));
    let cable =
        run(&mut s, "component.create", json!({"name":"Cable","parent":unit_id,"virtual":true,"bom_quantity":"2 * span + 50 mm"}))["component"]
            .clone();
    run(&mut s, "component.metadata.set", json!({"component":cable,"part_number_expression":"'CAB-' + number(code, 0)"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let mut target = Session::default();
    run(&mut target, "parameters.add", json!({"name":"span","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let row =
        |t: &mut Session| run(t, "assembly.bom", json!({}))["rows"].as_array().unwrap().iter().find(|r| r["definition"] == "Cable").cloned().unwrap();
    let cable = row(&mut target);
    assert_eq!((&cable["quantity"], &cable["part_number"]), (&json!(1050.0), &json!("CAB-7")), "{cable}");
    // The target's own `span` stays as it was, and the copy follows its own parameter.
    assert!(target.doc.params.iter().any(|p| p.name == "span" && p.expr == "100 mm"));
    run(&mut target, "parameters.change", json!({"name":"span_2","expression":"700 mm"}));
    let cable = row(&mut target);
    assert_eq!(cable["quantity"], json!(1450.0), "{cable}");
}

/// Parameters named like the stand-ins used while renaming do not take each other's place.
#[test]
fn a_pasted_part_number_keeps_parameters_named_like_the_renaming_stand_ins() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"a","expression":"3 mm"}));
    run(&mut s, "parameters.add", json!({"name":"__clone_reference_1","expression":"5 mm"}));
    let part = run(&mut s, "component.create", json!({"name":"Part","virtual":true}));
    run(
        &mut s,
        "component.metadata.set",
        json!({"component":part["component"],"part_number_expression":"number(a, 0) + number(__clone_reference_1, 0)"}),
    );
    run(&mut s, "component.activate", json!({"component":"root"}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    let mut target = Session::default();
    run(&mut target, "parameters.add", json!({"name":"a","expression":"100 mm"}));
    target.foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap()));
    run(&mut target, "component.paste_from_design", json!({}));
    let rows = run(&mut target, "assembly.bom", json!({}))["rows"].clone();
    let row = rows.as_array().unwrap().iter().find(|r| r["definition"] == "Part").unwrap();
    assert_eq!(row["part_number"], json!("35"), "{row}");
}

/// Pasting a component into another design refuses a feature whose `body_features` references
/// a feature outside the copied component tree, instead of silently copying a broken feature id.
#[test]
fn paste_from_design_rejects_external_body_feature_reference() {
    let mut s = Session::default();
    let root_box = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "RootBox"}))["feature"].as_u64().unwrap();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let occurrence = part["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0], "body_name": "PartBox"}));
    run(&mut s, "solid.move", json!({"body_features": [root_box], "translate": [0, 0, 15], "copy": true}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap())),
        ..Session::default()
    };
    let err = target.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(err.contains("feature reference"), "expected external feature reference refusal, got: {err}");
}

/// Copying a component occurrence whose frozen body has a stale named face appearance drops that
/// stale face appearance and keeps the remaining valid face appearance instead of refusing.
#[test]
fn move_copy_drops_stale_named_face_appearance_on_frozen_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Foreign"}));
    run(
        &mut s,
        "solid.box",
        json!({"corner": [2, 2, 5], "length": 4, "width": 4, "height": 6, "operation": "cut", "targets": ["Foreign"], "name": "Pocket"}),
    );
    run(&mut s, "appearance.assign", json!({"body": "Foreign", "faces": [[1, 1, 10]], "color": "#00ff00"}));
    run(&mut s, "appearance.assign", json!({"body": "Foreign", "faces": [[4, 4, 5]], "color": "#ff0000"}));
    // Suppressing the pocket removes its bottom face while keeping the top face override.
    run(&mut s, "timeline.suppress", json!({"feature": "Pocket", "suppressed": true}));
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    let comp = part["component"].as_u64().unwrap();
    let occ = part["occurrence"].as_u64().unwrap();
    run(&mut s, "component.move_bodies", json!({"component": comp, "bodies": ["Foreign"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let reply = run(
        &mut s,
        "solid.move",
        json!({
            "bodies": [],
            "occurrences": [[occ]],
            "copy": true,
            "translate": [20, 0, 0],
            "axis": [0, 0, 1],
            "origin": [0, 0, 0],
            "angle": -90
        }),
    );
    assert_eq!(reply["occurrences"].as_array().map(|a| a.len()), Some(1), "{reply}");
    let copied_faces: Vec<_> = s.doc.appearances.faces.iter().filter(|face| face.body == "Foreign (2)").collect();
    assert_eq!(copied_faces.len(), 1, "only the surviving face appearance is copied: {copied_faces:?}");
    assert_eq!(copied_faces[0].look.color, [0x00, 0xff, 0x00]);
    assert!(copied_faces[0].name.is_some());
}

/// Pasting a component whose frozen body has a stale point-only face appearance drops it with a
/// notice, keeps valid face appearances, and still refuses `strict_name` face paint.
#[test]
fn paste_new_drops_stale_point_face_appearance_and_keeps_strict_refusal() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Foreign"}));
    run(&mut s, "appearance.assign", json!({"body": "Foreign", "faces": [[1, 1, 2]], "color": "#00ff00"}));
    s.doc_mut().appearances.faces.push(solidcraft_doc::appearance::FaceLook {
        body: "Foreign".into(),
        point: cad_values::Vec3::new(100.0, 100.0, 100.0),
        look: solidcraft_doc::appearance::Look::custom([0xff, 0x00, 0x00], 1.0),
        name: None,
        strict_name: false,
        certificate: None,
    });
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component": part, "bodies": ["Foreign"]}));
    let reply = copy(&mut s, part);
    let notices = reply["notices"].to_string();
    assert!(notices.contains("Foreign") && notices.contains("left out"), "{notices}");
    let copied_faces: Vec<_> = s.doc.appearances.faces.iter().filter(|face| face.body == "Foreign (2)").collect();
    assert_eq!(copied_faces.len(), 1, "{copied_faces:?}");
    assert_eq!(copied_faces[0].look.color, [0x00, 0xff, 0x00]);
    assert!(copied_faces[0].name.is_some());

    // Strict face paint on a frozen body is still refused.
    if let Some(face) = s.doc_mut().appearances.faces.iter_mut().find(|face| face.body == "Foreign") {
        face.strict_name = true;
    }
    let err = s.execute("component.paste_new", &json!({"component": part, "translate": [10, 0, 0]})).unwrap_err().to_string();
    assert!(err.contains("cannot copy strict face paint through uncertified foreign re-export"), "{err}");
}

/// A non-strict face appearance saved by positional face name on a frozen body still recovers on
/// its recorded source body and copies to the new component.
#[test]
fn paste_new_recovers_positional_face_name_on_frozen_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Foreign"}));
    let top_point = cad_values::Vec3::new(1.0, 1.0, 2.0);
    let top_index = solidcraft_doc::appearance::face_index_at(s.model.state().body("Foreign").unwrap(), top_point).unwrap();
    s.doc_mut().appearances.faces.push(solidcraft_doc::appearance::FaceLook {
        body: "Foreign".into(),
        point: top_point,
        look: solidcraft_doc::appearance::Look::custom([0x00, 0xff, 0x00], 1.0),
        name: Some(format!("Foreign:face:{top_index}")),
        strict_name: false,
        certificate: None,
    });
    let part = component(&mut s, "Part");
    run(&mut s, "component.move_bodies", json!({"component": part, "bodies": ["Foreign"]}));
    let reply = copy(&mut s, part);
    assert!(reply["notices"].as_array().is_some_and(|n| n.is_empty()), "{reply}");
    let copied_faces: Vec<_> = s.doc.appearances.faces.iter().filter(|face| face.body == "Foreign (2)").collect();
    assert_eq!(copied_faces.len(), 1, "{copied_faces:?}");
    assert_eq!(copied_faces[0].look.color, [0x00, 0xff, 0x00]);
    assert!(copied_faces[0].name.is_some());
}

#[test]
fn a_component_of_seven_small_spheres_copies() {
    let mut s = Session::default();
    let id = component(&mut s, "Balls");
    for i in 0..7 {
        let name = format!("Ball{i}");
        run(&mut s, "solid.sphere", json!({"radius": 4, "center": [10 * i, 0, 0], "operation": "new", "body_name": name}));
    }
    let before = volume(&mut s, id);
    let copied = copy(&mut s, id);
    near(volume(&mut s, copied["component"].as_u64().unwrap()), before);
}

#[test]
fn a_component_of_forty_small_spheres_copies() {
    // The check's budget is per body: forty spheres went far past the old component-wide sum.
    let mut s = Session::default();
    let id = component(&mut s, "Balls");
    for i in 0..40 {
        let name = format!("Ball{i}");
        run(&mut s, "solid.sphere", json!({"radius": 4, "center": [10 * (i % 8), 10 * (i / 8), 0], "operation": "new", "body_name": name}));
    }
    let before = volume(&mut s, id);
    let started = std::time::Instant::now();
    let copied = copy(&mut s, id);
    eprintln!("forty-sphere copy: {:?}", started.elapsed());
    near(volume(&mut s, copied["component"].as_u64().unwrap()), before);
}

#[test]
fn one_body_too_fine_to_check_is_refused_by_name() {
    // 200 million probes over 756 per member: 264 550 boundary members across source and copy.
    assert!(super::proof_work(132_275, 132_275).is_ok());
    let refused = super::proof_work(132_276, 132_275).unwrap_err().to_string();
    assert!(refused.contains("geometry verification exceeds copy work limit"), "{refused}");
    assert!(super::proof_work(usize::MAX, usize::MAX).is_err());
}

#[test]
fn namespace_component_copy_avoids_existing_text_names() {
    let mut source = solidcraft_doc::Document::new("source");
    source.create_parameter_group("servo", None, true).unwrap();
    source.set_param("servo.width", "4 mm", None, None).unwrap();
    source.set_param("span", "servo.width * 2", None, None).unwrap();
    let mut target = Session::default();
    target.doc_mut().set_text_param("servo_width", "existing", None).unwrap();
    let mut names = std::collections::BTreeMap::new();
    super::copy_user_parameters(&mut target, &source, &[], vec!["span".to_string()], &mut names).unwrap();
    assert_eq!(names["servo.width"], "servo_width_2");
    assert_eq!(target.doc.param("span").unwrap().expr, "servo_width_2 * 2");
    assert_eq!(target.doc.param_values().0["span"].v, 8.0);
    let mut table = solidcraft_doc::config::ConfigTable::default();
    table.columns.push(solidcraft_doc::config::Column::Param("servo.width".into()));
    table.clone_targets(&solidcraft_doc::config::ConfigCloneMaps { parameters: names, ..Default::default() }).unwrap();
    assert!(table.columns.contains(&solidcraft_doc::config::Column::Param("servo_width_2".into())));
    let reopened = solidcraft_doc::Document::from_json(&target.doc.to_json()).unwrap();
    assert!(reopened.load_warnings.is_empty(), "{:?}", reopened.load_warnings);
}

#[test]
fn a_copy_of_a_component_kept_out_of_the_history_bar_is_kept_out_too() {
    let mut s = Session::default();
    let knob = component(&mut s, "Knob");
    box2(&mut s);
    let inner = component(&mut s, "Shaft");
    run(&mut s, "component.hide_history", json!({"component": knob}));
    run(&mut s, "component.hide_history", json!({"component": inner}));
    let copied = copy(&mut s, knob);
    let new = copied["component"].as_u64().unwrap();
    let hidden = |s: &Session, id: u64| s.doc.components.iter().find(|c| c.id == id).unwrap().history_hidden;
    assert!(hidden(&s, new), "the copy of a hidden-history component shows its history");
    let copies: Vec<u64> = s.doc.components.iter().filter(|c| c.id != knob && c.id != inner && c.id != new).map(|c| c.id).collect();
    assert!(copies.iter().all(|c| hidden(&s, *c)), "{copies:?}");
    // Showing the copy's history leaves the original's hidden.
    run(&mut s, "component.show_history", json!({"component": new}));
    assert!(hidden(&s, knob) && !hidden(&s, new));
}

#[test]
fn swap_visibility_paste_new_maps_hidden_sketches_in_the_selected_assembly() {
    let mut s = Session::default();
    let assembly = component(&mut s, "Assembly");
    let child = component(&mut s, "Part");
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Aux"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[3,3]}));
    run(&mut s, "sketch.finish", json!({}));
    box2(&mut s);
    run(&mut s, "component.activate", json!({"component":0}));
    let path = s.doc.first_path(child);
    s.visibility.hidden_sketch_copies.entry(sketch).or_default().insert(path.clone());
    let copy = copy(&mut s, assembly)["occurrence"].as_u64().unwrap();
    let hidden = &s.visibility.hidden_sketch_copies;
    assert_eq!(hidden.len(), 2);
    assert!(hidden[&sketch].contains(&path));
    let (&id, paths) = hidden.iter().find(|(id, _)| **id != sketch).unwrap();
    let copy_path = s.doc.first_path(s.doc.feature(id).unwrap().component);
    assert_eq!(copy_path.first(), Some(&copy));
    assert_ne!(copy_path.last(), path.last());
    assert!(paths.contains(&copy_path));
}

#[test]
fn a_copy_of_a_component_shows_its_sketches_and_planes_as_the_original_does() {
    let mut s = Session::default();
    let knob = component(&mut s, "Knob");
    let sketch = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Aux"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[3,3]}));
    run(&mut s, "sketch.finish", json!({}));
    box2(&mut s);
    let plane = run(&mut s, "construct.plane.offset", json!({"base":{"face":[1,1,2]},"offset":2,"name":"Above"}))["feature"].as_u64().unwrap();
    s.visibility.hidden_sketches.push(sketch);
    s.visibility.shown_sketches.push(sketch);
    s.visibility.hidden_profiles.push(sketch);
    s.visibility.shown_dimensions.push(sketch);
    s.doc_mut().plane_extents.insert(plane, [0.0, 0.0, 9.0, 9.0]);
    let new = copy(&mut s, knob)["component"].as_u64().unwrap();
    let in_copy = |s: &Session, name: &str| s.doc.features.iter().find(|f| f.component == new && f.name.starts_with(name)).unwrap().id;
    let (copied_sketch, copied_plane) = (in_copy(&s, "Aux"), in_copy(&s, "Above"));
    let v = &s.visibility;
    assert_eq!(v.hidden_sketches, [sketch, copied_sketch], "a hidden sketch is hidden in the copy");
    assert_eq!(v.shown_sketches, [sketch, copied_sketch]);
    assert_eq!(v.hidden_profiles, [sketch, copied_sketch]);
    assert_eq!(v.shown_dimensions, [sketch, copied_sketch]);
    assert_eq!(s.doc.plane_extents.get(&copied_plane), Some(&[0.0, 0.0, 9.0, 9.0]), "a plane dragged to a size keeps it");
}

/// An assembly with a part in it (a box and a sketch), nothing active: the assembly, its placement,
/// the part, and the part's placement in it.
fn assembly_with_a_part(s: &mut Session) -> [u64; 4] {
    let made = run(s, "component.create", json!({"name": "Assembly", "grounded": false}));
    let part = run(s, "component.create", json!({"name": "Part", "grounded": false}));
    run(s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Block"}));
    run(s, "sketch.create", json!({"name": "Outline", "plane": "XY"}));
    run(s, "sketch.rectangle.two_point", json!({"p0": [-12, -8], "p1": [12, 8]}));
    run(s, "sketch.finish", json!({}));
    run(s, "component.activate", json!({"component": 0}));
    let id = |v: &Value, key: &str| v[key].as_u64().unwrap();
    [id(&made, "component"), id(&made, "occurrence"), id(&part, "component"), id(&part, "occurrence")]
}

/// #37526: a part, or a folder, hidden inside an assembly is hidden in its Paste New copy, and
/// showing it in the copy leaves the source's hidden.
#[test]
fn a_copy_of_an_assembly_hides_the_parts_and_folders_the_original_hides() {
    let mut s = Session::default();
    let [assembly, placed, _, inner] = assembly_with_a_part(&mut s);
    let paste = |s: &mut Session| {
        let made = run(s, "component.paste_new", json!({"component": assembly, "occurrence": placed, "translate": [40, 0, 0]}));
        let (component, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        vec![occurrence, s.doc.occurrences.iter().find(|o| o.parent == component).unwrap().id]
    };
    run(&mut s, "browser.visibility", json!({"paths": [[placed, inner]], "visible": false}));
    let copy = paste(&mut s);
    assert_eq!(s.visibility.hidden_occurrences, [vec![placed, inner], copy.clone()]);
    assert!(!s.occurrence_visible(&copy) && s.occurrence_visible(&copy[..1]));
    run(&mut s, "browser.visibility", json!({"paths": [copy], "visible": true}));
    assert_eq!(s.visibility.hidden_occurrences, [vec![placed, inner]], "the original's part stays hidden");
    run(&mut s, "browser.visibility", json!({"paths": [[placed, inner]], "visible": true}));

    // Its folders: the part's own, and the assembly's.
    let (part_key, own_key) = (format!("o:{placed}/{inner}/sketches"), format!("o:{placed}/bodies"));
    run(&mut s, "browser.visibility", json!({"tree_folders": [part_key.clone(), own_key.clone()], "visible": false}));
    let copy = paste(&mut s);
    let copied = [format!("o:{}/{}/sketches", copy[0], copy[1]), format!("o:{}/bodies", copy[0])];
    assert_eq!(s.visibility.hidden_folders, [part_key, own_key, copied[0].clone(), copied[1].clone()]);
    assert!(s.visibility.hidden_occurrences.is_empty() && s.occurrence_visible(&copy));

    // The assembly hidden whole: its copy shows, as before.
    run(&mut s, "browser.visibility", json!({"paths": [[placed]], "visible": false}));
    let copy = paste(&mut s);
    assert_eq!(s.visibility.hidden_occurrences, [vec![placed]]);
    assert!(s.occurrence_visible(&copy[..1]));
}

/// Another placement of the same component (`occurrence.copy`) hides the parts, folders and browser
/// groups the original hides.
#[test]
fn another_placement_hides_the_parts_folders_and_groups_the_original_hides() {
    let mut s = Session::default();
    let [_, placed, part, inner] = assembly_with_a_part(&mut s);
    let group = run(&mut s, "browser.group", json!({"component": part, "folder": "bodies", "items": ["Block"]}))["group"].as_u64().unwrap();
    let (group_key, folder_key) = (format!("o:{placed}/{inner}/g{group}"), format!("o:{placed}/{inner}/sketches"));
    run(&mut s, "browser.visibility", json!({"tree_folders": [group_key.clone(), folder_key.clone()], "visible": false}));
    run(&mut s, "browser.visibility", json!({"paths": [[placed, inner]], "visible": false}));
    let before = s.visibility.clone();
    let made = run(&mut s, "occurrence.copy", json!({"occurrence": placed, "translate": [40, 0, 0]}))["occurrence"].as_u64().unwrap();
    assert_eq!(s.visibility.hidden_occurrences, [vec![placed, inner], vec![made, inner]]);
    let copied = [format!("o:{made}/{inner}/g{group}"), format!("o:{made}/{inner}/sketches")];
    assert_eq!(s.visibility.hidden_folders, [group_key, folder_key, copied[0].clone(), copied[1].clone()]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.visibility, before, "undone with the copy");
}

#[test]
fn a_copy_of_an_assembly_follows_the_parameters_its_parts_were_moved_by() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let knob = component(&mut s, "Knob");
    let kid = run(&mut s, "component.create", json!({"name": "Kid", "grounded": false}));
    run(&mut s, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"KidBox"}));
    run(&mut s, "component.activate", json!({"component": knob}));
    run(&mut s, "occurrence.move", json!({"occurrence": kid["occurrence"], "translate": ["0 mm", "dy", 0]}));
    let copied = copy(&mut s, knob);
    let new = copied["component"].as_u64().unwrap();
    let placement = |s: &Session, owner: u64| s.doc.occurrences.iter().find(|o| o.parent == owner).unwrap().clone();
    let (source, made) = (placement(&s, knob), placement(&s, new));
    assert_eq!(made.expressed_moves.len(), 1, "the copy's part keeps the move it was typed with");
    assert_eq!(made.expressed_moves[0].translate, source.expressed_moves[0].translate);
    run(&mut s, "parameters.change", json!({"name": "dy", "expression": "25 mm"}));
    let (source_after, made_after) = (placement(&s, knob), placement(&s, new));
    let shift =
        |a: &solidcraft_doc::Mat, b: &solidcraft_doc::Mat| -> Vec<f64> { a.iter().flatten().zip(b.iter().flatten()).map(|(a, b)| b - a).collect() };
    let moved = shift(&source.transform, &source_after.transform);
    assert!(moved.iter().any(|d| d.abs() > 1e-9), "the source's part follows the parameter");
    assert_eq!(shift(&made.transform, &made_after.transform), moved, "the copy's part follows it by as much");
}

/// A material pasted from another design under a name this design has for another material is
/// numbered within the 128 bytes a material library carries, so `library.export` still writes the
/// design.
#[test]
fn a_pasted_materials_numbered_name_is_one_a_material_library_carries() {
    // 64 two-byte characters: 128 bytes.
    let name = "é".repeat(64);
    let mut source = Session::default();
    let part = component(&mut source, "Plate");
    let occ = source.doc.occurrence_of(part).unwrap().id;
    run(&mut source, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plate"}));
    run(&mut source, "material.create", json!({"name":name,"density_g_cm3":2}));
    run(&mut source, "material.assign", json!({"bodies":["Plate"],"material":name}));
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
        ..Session::default()
    };
    run(&mut target, "material.create", json!({"name":name,"density_g_cm3":3}));
    run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    let made: Vec<&str> = target.doc.user_materials.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(made, [name.clone(), format!("{} (2)", "é".repeat(60))]);
    let path = std::env::temp_dir().join(format!("solidcraft-pasted-material-{}.json", std::process::id()));
    run(&mut target, "library.export", json!({"path":path,"overwrite":true}));
    let _ = std::fs::remove_file(path);
}

/// A copy that is its original's own shape is not measured against it (#35940).
#[test]
fn a_pasted_component_equals_the_original_and_is_not_measured() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    box2(&mut s);
    super::MEASURED.set(0);
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    assert_eq!(super::MEASURED.get(), 0, "an exact copy is not measured");
    // A 2 mm cube: 2 * 2 * 2.
    near(volume(&mut s, part), 8.0);
    near(volume(&mut s, new), 8.0);
}

/// A body held with an offset, as the parts of an imported assembly are: its copy has the same
/// offset, so it is not measured either (#35940).
#[test]
fn a_copied_body_with_the_same_offset_is_not_measured() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    box2(&mut s);
    let offset = solidcraft_doc::rigid(cad_values::Vec3::new(7.0, -3.0, 11.0), cad_values::Vec3::ZERO, cad_values::Vec3::Z, 0.5);
    s.doc_mut().body_offsets.insert("Cube".into(), offset);
    s.refresh();
    super::MEASURED.set(0);
    let new = copy(&mut s, part)["component"].as_u64().unwrap();
    assert_eq!(super::MEASURED.get(), 0, "an exact copy is not measured");
    let state = s.model.state();
    let copied = state.bodies.iter().find(|b| s.doc.model_body_component(b) == new).unwrap();
    assert_eq!(s.doc.model_body_offset(copied), Some(&offset));
    // A 2 mm cube: 2 * 2 * 2.
    near(volume(&mut s, new), 8.0);
}

/// What still has to be measured: another shape, and the same shape somewhere else.
#[test]
fn only_the_same_shape_in_the_same_place_is_an_exact_copy() {
    let mut s = Session::default();
    box2(&mut s);
    run(&mut s, "solid.box", json!({"length":3,"width":2,"height":2,"operation":"new_body","body_name":"Longer"}));
    let state = s.model.state();
    let (cube, longer) = (&state.body("Cube").unwrap().body, &state.body("Longer").unwrap().body);
    let mut moved = solidcraft_doc::IDENTITY;
    moved[3][0] = 5.0;
    assert!(super::copied_exactly(cube, None, cube, Some(&solidcraft_doc::IDENTITY)));
    assert!(!super::copied_exactly(cube, None, longer, None));
    assert!(!super::copied_exactly(cube, None, cube, Some(&moved)));
}

/// #35940, #27695: an imported solid that needs repair, held by a component that did not import
/// it, is copied as it is, inside its design and into another: the same record apart from its
/// place, still marked as needing repair. Through STEP it came back as another shape and the
/// copy was refused.
#[cfg(feature = "solidcore")]
#[test]
fn a_copied_import_that_needs_repair_is_the_same_body() {
    let dir = std::env::temp_dir().join(format!("solidcraft-paste-needs-repair-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("block.step");
    // The block's edge ends 4e-4 mm off its vertex: the reader keeps it, SMLib's check fails it.
    let step = include_str!("../../../../tests/step-regressions/block_edge_off_its_face.step")
        .replace("LENGTH_MEASURE(1.E-6)", "LENGTH_MEASURE(1.E-5)")
        .replace(
            "#200=CARTESIAN_POINT('',(0.00000000000000000E0,0.00000000000000000E0,0.00000000000000000E0));",
            "#200=CARTESIAN_POINT('',(4.00000000000000019E-4,0.00000000000000000E0,0.00000000000000000E0));",
        )
        .replace("2.00000000000000004E-3", "0.00000000000000000E0")
        .replace("#320=EDGE_CURVE('',#220,#228,#300,.T.);", "#320=EDGE_CURVE('',#220,#221,#300,.T.);")
        .replace("#403=ORIENTED_EDGE('',#332,.F.);", "")
        .replace(",#403,", ",")
        .replace("#403=ORIENTED_EDGE('',*,*,#332,.F.);", "")
        .replace("#441=ORIENTED_EDGE('',*,*,#332,.T.);", "")
        .replace(",#441,", ",");
    std::fs::write(&file, step).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": file.to_string_lossy()}));
    s.settle_import_checks();
    let name = body_names(&s).remove(0);
    let part = run(&mut s, "component.create", json!({"name":"Part","grounded":false,"activate":false}));
    let (component, occurrence) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
    // The body is held by the component with an offset, as the parts of an imported assembly are.
    let offset = [[0.6, -0.8, 0.0, 7.0], [0.8, 0.6, 0.0, -3.0], [0.0, 0.0, 1.0, 11.0], [0.0, 0.0, 0.0, 1.0]];
    s.doc_mut().body_components.insert(name.clone(), component);
    s.doc_mut().body_offsets.insert(name.clone(), offset);
    s.refresh();
    let placed = |s: &Session, body: &solidcraft_doc::ModelBody| {
        s.doc.model_body_offset(body).map_or_else(|| body.body.clone(), |offset| solidcraft_kernel::transform_matrix(&body.body, *offset).unwrap())
    };
    let body = s.model.state().body(&name).unwrap().clone();
    assert_eq!(s.doc.model_body_offset(&body), Some(&offset), "the source body has an offset");
    let source = placed(&s, &body);
    let needs_repair = |s: &mut Session, body: &str| {
        let defects = run(s, "document.inspect", json!({"bodies":"names"}))["defects"].clone();
        defects.as_array().is_some_and(|all| all.iter().any(|d| d["body"] == body && d["kind"] == "needs_repair"))
    };
    assert!(needs_repair(&mut s, &name), "the source needs repair");

    let check = |s: &mut Session, component: u64| {
        let state = s.model.state();
        let copy = state.bodies.iter().find(|b| s.doc.model_body_component(b) == component).unwrap().clone();
        assert!(placed(s, &copy).same_content(&source), "the copy holds the source's own record");
        assert!(needs_repair(s, &copy.name), "the copy is marked as the source is");
        // The design saved and opened again holds the same body.
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(placed(&reopened, reopened.model.state().body(&copy.name).unwrap()).same_content(&source));
    };
    let copied = copy(&mut s, component)["component"].as_u64().unwrap();
    check(&mut s, copied);

    let foreign_copy = Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![occurrence]]).unwrap()));
    let mut target = Session { foreign_copy, ..Session::default() };
    run(&mut target, "component.paste_from_design", json!({}));
    let pasted = target.model.state().bodies[0].clone();
    let component = target.doc.model_body_component(&pasted);
    check(&mut target, component);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `n` boxes of side 10 in a row, 20 apart, in component `component`, evaluated once.
fn row_of_boxes(s: &mut Session, component: u64, prefix: &str, n: usize) {
    for i in 0..n {
        let kind = serde_json::from_value(serde_json::json!({
            "type": "box", "corner": [20 * i, 0, 0], "length": "10", "width": "10", "height": "10", "operation": "new_body"
        }))
        .unwrap();
        let name = format!("{prefix}{i}");
        let id = s.doc_mut().add_feature(kind, Some(&name)).unwrap();
        let feature = s.doc_mut().feature_mut(id).unwrap();
        feature.component = component;
        feature.body_names = vec![name];
    }
    s.refresh();
}

fn feature_errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect()
}

/// #38339: Paste New of a component of many features. The faces of a body with 400 features or more
/// before it were named by their numbers, so the copy of a fillet that comes that late lost its
/// edge, which was picked on the original under a name from its history: "the reference
/// `F404:-x|F404:-y` no longer exists as it was picked". The copy has the original's round, and the
/// edge it is on is named in it as in the original.
#[test]
fn paste_new_of_many_features_keeps_a_fillet_on_the_last_ones() {
    let mut s = Session::default();
    let part = component(&mut s, "Part");
    row_of_boxes(&mut s, part, "B", 203);
    run(&mut s, "solid.fillet", json!({"edges":[[4040,0,5]],"radius":3,"body":"B202","name":"Round"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let copied = run(&mut s, "component.paste_new", json!({"component":part,"translate":[0,50,0]}))["component"].as_u64().unwrap();
    assert!(feature_errors(&s).is_empty(), "{:?}", feature_errors(&s));
    // A round of radius 3 takes (1 - π/4) 3² of the edge's cross-section, over its 10 mm.
    let volumes = [part, copied].map(|id| volume(&mut s, id));
    near(volumes[0], 203_000.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 90.0);
    near(volumes[1], volumes[0]);
    let round = s.doc.features.iter().rfind(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Fillet { .. })).unwrap();
    let cube = s.doc.features.iter().rfind(|f| f.component == copied && matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap();
    assert_eq!((round.component, round.edge_names.clone()), (copied, vec![format!("F{0}:-x|F{0}:-y", cube.id)]));
}

/// Two parts made after 400 features and joined on their faces, as a design saved before #38339
/// holds them: the faces by their numbers. The joint finds them in the design opened now, and once
/// features before the parts are deleted (#26838), as does a joint picked now.
#[test]
fn a_joint_picked_by_number_past_400_features_finds_its_faces() {
    let mut s = Session::default();
    row_of_boxes(&mut s, 0, "B", 400);
    for (name, x) in [("Lid", 0), ("Base", 100)] {
        component(&mut s, name);
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[x,100,0],"body_name":format!("{name}B")}));
        run(&mut s, "component.activate", json!({"component":0}));
    }
    run(&mut s, "joint.create", json!({"type":"rigid","a":{"occurrence":"Lid","face":[5,105,10]},"b":{"occurrence":"Base","face":[105,105,10]}}));
    let mut saved: serde_json::Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let number = |body: &str| {
        let state = s.model.state();
        let b = state.body(body).unwrap();
        let top = solidcraft_doc::naming::face_names(b).iter().position(|n| n.ends_with(":+z")).unwrap();
        format!("{body}:face:{top}")
    };
    let (lid, base) = (number("LidB"), number("BaseB"));
    let joint = &mut saved["assembly"]["joints"][0];
    for (end, face) in [("a", &lid), ("b", &base)] {
        let name = &mut joint[end]["snap"]["face"];
        assert!(name.as_str().is_some_and(|n| n.starts_with('F') && n.ends_with(":+z")), "{name}");
        *name = serde_json::json!(face);
    }
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    for s in [&mut s, &mut old] {
        for deleted in [0, 10] {
            for i in 0..deleted {
                run(s, "timeline.delete", json!({"feature":format!("B{i}")}));
            }
            let solved = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
            assert!(feature_errors(s).is_empty(), "{:?}", feature_errors(s));
            assert!(solved.errors.is_empty() && solved.conflicts.is_empty(), "{deleted} deleted: {:?}", solved.errors);
        }
    }
}

#[test]
fn a_part_pasted_from_another_design_follows_the_parameters_its_move_was_typed_with() {
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let knob = component(&mut source, "Knob");
    let kid = run(&mut source, "component.create", json!({"name": "Kid", "grounded": false}));
    run(&mut source, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"KidBox"}));
    run(&mut source, "component.activate", json!({"component": knob}));
    run(&mut source, "occurrence.move", json!({"occurrence": kid["occurrence"], "translate": ["0 mm", "dy", 0]}));
    let occ = source.doc.occurrence_of(knob).unwrap().id;
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
        ..Session::default()
    };
    run(&mut target, "parameters.add", json!({"name": "dy", "expression": "3 mm"}));
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    let notices = pasted.to_string();
    let first = pasted["paths"][0][0].as_u64().unwrap();
    let comp = target.doc.occurrences.iter().find(|o| o.id == first).unwrap().component;
    let placement = |s: &Session| s.doc.occurrences.iter().find(|o| o.parent == comp).unwrap().clone();
    let made = placement(&target);
    assert_eq!(made.expressed_moves.len(), 1, "the pasted part keeps its move: {notices}");
    // The target's own `dy` is not the source's: the one that came is named apart, and holds the source's value.
    let name = made.expressed_moves[0].translate[1].clone().unwrap();
    assert_ne!(name, "dy", "{name}");
    assert_eq!(target.doc.param("dy").unwrap().expr, "3 mm");
    run(&mut target, "parameters.change", json!({"name": name, "expression": "25 mm"}));
    let after = placement(&target);
    let moved: Vec<f64> = after.transform.iter().flatten().zip(made.transform.iter().flatten()).map(|(a, b)| a - b).collect();
    assert!(moved.iter().any(|d| (d.abs() - 15.0).abs() < 1e-6), "the pasted part follows the copied parameter by 15 mm: {moved:?}");
}

/// A source design with a part `Kid` in `Knob`, moved by the translation `translate` makes from the name of
/// a generated parameter of the source that belongs to nothing in `Knob` (so it does not come), pasted into a
/// target that has a generated parameter of that name of its own, or not. Gives the target and the reply.
fn pasted_with_a_move(translate: impl Fn(&str) -> Value, target_has_one: bool) -> (Session, Value) {
    let mut source = Session::default();
    run(&mut source, "parameters.add", json!({"name": "dy", "expression": "10 mm"}));
    let generated = source.doc_mut().new_model_param("4 mm", "mm").unwrap();
    let knob = component(&mut source, "Knob");
    let kid = run(&mut source, "component.create", json!({"name": "Kid", "grounded": false}));
    run(&mut source, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"KidBox"}));
    run(&mut source, "component.activate", json!({"component": knob}));
    run(&mut source, "occurrence.move", json!({"occurrence": kid["occurrence"], "translate": translate(&generated)}));
    let occ = source.doc.occurrence_of(knob).unwrap().id;
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
        ..Session::default()
    };
    if target_has_one {
        assert_eq!(target.doc_mut().new_model_param("9 mm", "mm").unwrap(), generated, "the target's own parameter has the source's name");
    }
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    (target, pasted)
}

/// A move typed with a generated parameter that did not come does not follow the pasted design's own parameter
/// of the same name: it is left out, and the reply says so.
#[test]
fn a_part_pasted_from_another_design_does_not_follow_a_parameter_of_the_same_name_that_did_not_come() {
    let (target, pasted) = pasted_with_a_move(|g| json!(["0 mm", g, 0]), true);
    let first = pasted["paths"][0][0].as_u64().unwrap();
    let comp = target.doc.occurrences.iter().find(|o| o.id == first).unwrap().component;
    let made = target.doc.occurrences.iter().find(|o| o.parent == comp).unwrap();
    assert!(made.expressed_moves.is_empty(), "{:?}", made.expressed_moves);
    assert!(pasted.to_string().contains("Kid keeps its place but not the move"), "{pasted}");
}

/// The user parameters a move names are not brought for a move that is left out: `dy` comes only if
/// something that stays uses it.
#[test]
fn a_parameter_only_a_left_out_move_names_is_not_brought_with_the_paste() {
    let (target, pasted) = pasted_with_a_move(|g| json!(["0 mm", format!("dy + {g}"), 0]), false);
    assert!(pasted.to_string().contains("Kid keeps its place but not the move"), "{pasted}");
    assert!(target.doc.param("dy").is_none() && target.doc.param("dy_2").is_none(), "{:?}", target.doc.params);
}

#[test]
fn a_part_pasted_from_a_design_in_other_units_says_its_move_was_left_out() {
    let mut source = Session::default();
    run(&mut source, "document.units", json!({"units": "in"}));
    run(&mut source, "parameters.add", json!({"name": "dy", "expression": "1 in"}));
    let knob = component(&mut source, "Knob");
    let kid = run(&mut source, "component.create", json!({"name": "Kid", "grounded": false}));
    run(&mut source, "solid.box", json!({"length":1,"width":1,"height":1,"body_name":"KidBox"}));
    run(&mut source, "component.activate", json!({"component": knob}));
    run(&mut source, "occurrence.move", json!({"occurrence": kid["occurrence"], "translate": ["0 mm", "dy + 2", 0]}));
    let occ = source.doc.occurrence_of(knob).unwrap().id;
    let mut target = Session {
        foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
        ..Session::default()
    };
    let pasted = run(&mut target, "component.paste_from_design", json!({"translate":[0,80,0]}));
    let first = pasted["paths"][0][0].as_u64().unwrap();
    let comp = target.doc.occurrences.iter().find(|o| o.id == first).unwrap().component;
    let made = target.doc.occurrences.iter().find(|o| o.parent == comp).unwrap();
    assert!(made.expressed_moves.is_empty(), "{:?}", made.expressed_moves);
    assert!(pasted.to_string().contains("Kid keeps its place but not the move"), "{pasted}");
}

/// The copies a pattern of parts placed inside the pasted component are its copies in the paste
/// too: they were placed twice, and shown though the pattern is suppressed.
#[test]
fn a_pasted_component_pattern_keeps_the_copies_it_placed() {
    // Three cubes of 8 mm³, or the first alone when the pattern is suppressed.
    for (suppressed, each) in [(false, 24.0), (true, 8.0)] {
        let mut s = Session::default();
        let rig = component(&mut s, "Rig");
        component(&mut s, "Part");
        box2(&mut s);
        run(&mut s, "component.activate", json!({"component": rig}));
        run(&mut s, "solid.pattern.rectangular", json!({"components": ["Part"], "dir1": [0, 1, 0], "count1": 3, "spacing1": 5, "name": "Pat"}));
        if suppressed {
            run(&mut s, "timeline.suppress", json!({"feature": "Pat", "suppressed": true}));
        }
        run(&mut s, "component.activate", json!({"component": "root"}));
        let pasted = copy(&mut s, rig)["component"].as_u64().unwrap();
        near(volume(&mut s, rig), each);
        near(volume(&mut s, pasted), each);
        assert_eq!(s.doc.occurrences.iter().filter(|o| o.parent == pasted).count(), 3, "suppressed {suppressed}");
    }
}

/// A pattern made in a Unit of a Pin and a Nut, 3 along X, 30 apart, where the Pin's first placement
/// is outside the Unit and the Unit has one of its own: the pattern copies the Pin from that first
/// placement, so the Pin's copies stand outside the Unit, and the Nut's in it. A joint holds the
/// Nut to its first copy. Paste New of the Unit copies the Nut's copies and not the Pin's, which the
/// copied pattern places again (#45064). With a copy left out, the copied pattern's list was
/// emptied, and the pattern placed the Nut's copies a second time beside the copied ones. The list
/// now keeps a place for each copy of the Pin it has none of: it is read in one block for each part,
/// and without those places the Nut's first copy would fall in the Pin's block and be removed with
/// its joint. The copy has its joint, and its Nut's copies once each where the original's are, moved
/// 100 along Y: the box spans (20, 5, 0) to (24, 9, 2), centred at (22 + 30 k, 107, 1).
#[test]
fn paste_new_keeps_a_patterns_copies_in_place_where_some_are_outside_the_copy() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"Pin","activate":true,"grounded":false}));
    run(&mut s, "solid.cylinder", json!({"radius":2,"height":10,"base":[10,10,0],"operation":"new","body_name":"Pin body"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.create", json!({"name":"Unit","activate":true,"grounded":false}));
    let nut = run(&mut s, "component.create", json!({"name":"Nut","parent":"Unit","activate":true,"grounded":false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length":4,"width":4,"height":2,"corner":[20,5,0],"operation":"new","body_name":"Nut body"}));
    run(&mut s, "component.activate", json!({"component":"Unit"}));
    run(&mut s, "occurrence.copy", json!({"component":"Pin","parent":"Unit","translate":[0,40,0]}));
    let row = run(&mut s, "solid.pattern.rectangular", json!({"components":["Pin","Nut"],"dir1":[1,0,0],"count1":3,"spacing1":30}));
    let copies: Vec<u64> = row["occurrences"].as_array().unwrap().iter().map(|o| o.as_u64().unwrap()).collect();
    assert_eq!(copies.len(), 4, "{row}");
    run(&mut s, "joint.as_built", json!({"type":"rigid","a":nut,"b":copies[2],"name":"Hold"}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.paste_new", json!({"component":"Unit","translate":[0,100,0]}));

    let bom = run(&mut s, "assembly.bom", json!({}));
    let counts: Vec<(&str, u64)> =
        bom["rows"].as_array().unwrap().iter().map(|r| (r["definition"].as_str().unwrap(), r["count"].as_u64().unwrap())).collect();
    assert_eq!(counts, [("Nut", 3), ("Nut (2)", 3), ("Pin", 4), ("Pin (2)", 3)]);
    let joints = &s.doc.assembly.joints;
    assert_eq!(joints.iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["Hold", "Hold (2)"]);
    for j in joints {
        assert!(
            j.a.occurrences().chain(j.b.occurrences()).all(|o| s.doc.occurrences.iter().any(|x| x.id == o)),
            "{} holds a placement that is gone",
            j.name
        );
    }
    let measured = run(&mut s, "inspect.measure", json!({}));
    let mut nuts: Vec<[f64; 3]> = measured["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["name"].as_str().unwrap().starts_with("Nut body (2)"))
        .map(|b| [0_usize, 1, 2].map(|i| b["center_of_mass"][i].as_f64().unwrap()))
        .collect();
    nuts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert_eq!(nuts.len(), 3, "{nuts:?}");
    for (c, x) in nuts.iter().zip([22.0, 52.0, 82.0]) {
        assert!((c[0] - x).abs() < 1e-6 && (c[1] - 107.0).abs() < 1e-6 && (c[2] - 1.0).abs() < 1e-6, "{nuts:?}");
    }
}

/// Counts what a paste says of its checks.
#[derive(Default)]
struct Told(std::sync::Mutex<Vec<(usize, usize)>>, std::sync::atomic::AtomicBool);

impl solidcraft_kernel::watch::Watch for Told {
    fn cancelled(&self) -> bool {
        self.1.load(std::sync::atomic::Ordering::Relaxed)
    }
    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        if stage == "checking" {
            self.0.lock().unwrap().push((done, total));
        }
    }
}

/// The copied bodies are checked on several threads (#35940): each is still measured against its
/// own original, the first that differs is named, whoever watches is told how many are done, never fewer than before, and
/// a cancelled paste measures nothing more.
#[test]
fn copied_bodies_are_checked_together_and_the_one_that_differs_is_named() {
    let blocks = |sizes: [f64; 5]| {
        let mut s = Session::default();
        for (i, size) in sizes.into_iter().enumerate() {
            let at = 20.0 * i as f64;
            run(&mut s, "solid.box", json!({"corner":[at, 0, 0], "length": size, "width": 5, "height": 7, "body_name": format!("Block {i}")}));
            // A round hole, so that nothing but measuring shows the two alike.
            run(&mut s, "solid.cylinder", json!({"base":[at + 1.5, 2, -1], "axis":[0, 0, 1], "radius": 1, "height": 9, "operation": "cut"}));
        }
        s
    };
    let (source, same, other) = (blocks([4.0; 5]), blocks([4.0; 5]), blocks([4.0, 4.0, 4.0, 4.5, 4.75]));
    let check = |design: &Session, told: &std::sync::Arc<Told>| {
        let (a, b) = (source.model.state(), design.model.state());
        let pairs: Vec<_> = a.bodies.iter().zip(&b.bodies).collect();
        assert_eq!(pairs.len(), 5);
        super::MEASURED.set(0);
        solidcraft_kernel::watch::watching(told.clone(), || super::check_copies(&source.doc, &design.doc, &pairs))
    };
    let told = std::sync::Arc::new(Told::default());
    check(&same, &told).unwrap();
    let said = told.0.lock().unwrap().clone();
    assert_eq!(said, [(0, 5), (1, 5), (2, 5), (3, 5), (4, 5), (5, 5)]);
    let error = check(&other, &told).unwrap_err().to_string();
    assert!(error.contains("copy geometry differs for body Block 3"), "{error}");
    let stopped = std::sync::Arc::new(Told::default());
    stopped.1.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(check(&other, &stopped).unwrap_err().to_string().contains("cancelled"));
    assert_eq!(*stopped.0.lock().unwrap(), [(0, 5)], "nothing is checked after a cancel");
}

/// The counterbore diameters `inspect.holes` measures in `s`, to 1 µm, smallest first.
fn counterbores(s: &mut Session) -> Vec<f64> {
    let r = run(s, "inspect.holes", json!({}));
    let mut d: Vec<f64> = r["holes"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .iter()
        .filter_map(|h| h["counterbore"]["diameter"].as_f64())
        .map(|d| (d * 1e3).round() / 1e3)
        .collect();
    d.sort_by(f64::total_cmp);
    d
}

/// #36051: a counterbore a screw head sized grows by the hole's allowance while its diameter is the
/// text the head gave, and that text goes along wherever the design is written anew: a part pasted
/// from another design whose `gap` takes the name `gap_2` beside the target's own, and one from an
/// inch design, whose bare lengths are inches (0.02 in gap, 0.008 in allowance). ISO 4762 M3: dk
/// 5.5 mm; 5.5 + 2 × 0.5 + 0.2 = 6.7 mm, and 5.5 + 2 × 0.508 + 0.2032 = 6.719 mm.
#[test]
fn a_head_sized_recess_pasted_from_another_design_still_grows() {
    for (units, gap, allowance, want) in [("mm", "0.5 mm", "0.2 mm", 6.7), ("in", "0.02", "0.008", 6.719)] {
        let mut source = Session::default();
        run(&mut source, "document.units", json!({"units": units}));
        run(&mut source, "parameters.add", json!({"name": "gap", "expression": gap}));
        let knob = component(&mut source, "Knob");
        run(&mut source, "solid.box", json!({"length": "20 mm", "width": "20 mm", "height": "10 mm", "body_name": "KnobBox"}));
        run(
            &mut source,
            "solid.hole",
            json!({"position": ["10 mm", "10 mm", "10 mm"], "clearance": "M3", "head": "ISO 4762", "head_gap": "gap", "allowance": allowance}),
        );
        assert_eq!(counterbores(&mut source), [want], "{units}: in the design it was made in");
        let occ = source.doc.occurrence_of(knob).unwrap().id;
        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
            ..Session::default()
        };
        run(&mut target, "parameters.add", json!({"name": "gap", "expression": "3 mm"}));
        run(&mut target, "component.paste_from_design", json!({"translate": [0, 80, 0]}));
        assert!(target.model.results.iter().all(|r| r.error.is_none()), "{units}");
        assert_eq!(counterbores(&mut target), [want], "{units}: pasted");
    }
}

/// #36051: a hole whose bolt is a text parameter of its design (`screw`, M4: ISO 273 normal 4.5 mm)
/// pasted into another design keeps the size it has there, written out: the target's own `screw`
/// (M8, 9 mm) is none of its, and a target without one takes it too.
#[test]
fn a_hole_following_a_bolt_parameter_is_pasted_at_its_size() {
    for target_screw in [Some("M8"), None] {
        let mut source = Session::default();
        run(&mut source, "parameters.add", json!({"name": "screw", "expression": "M4", "unit": "text"}));
        let knob = component(&mut source, "Knob");
        run(&mut source, "solid.box", json!({"length": 20, "width": 20, "height": 10, "body_name": "KnobBox"}));
        run(&mut source, "solid.hole", json!({"position": [10, 10, 10], "clearance": "screw", "name": "Bolted"}));
        let occ = source.doc.occurrence_of(knob).unwrap().id;
        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![occ]]).unwrap())),
            ..Session::default()
        };
        if let Some(size) = target_screw {
            run(&mut target, "parameters.add", json!({"name": "screw", "expression": size, "unit": "text"}));
        }
        run(&mut target, "component.paste_from_design", json!({"translate": [0, 80, 0]}));
        assert!(target.model.results.iter().all(|r| r.error.is_none()), "{target_screw:?}");
        let r = run(&mut target, "inspect.holes", json!({}));
        let d: Vec<f64> = r["holes"].as_array().unwrap().iter().map(|h| (h["diameter"].as_f64().unwrap() * 1e3).round() / 1e3).collect();
        assert_eq!(d, [4.5], "{target_screw:?}: {r}");
        let sizes: Vec<String> = target
            .doc
            .features
            .iter()
            .filter_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Hole { clearance: Some(c), .. } => Some(c.size.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, ["M4"], "{target_screw:?}");
    }
}

/// The curves a sketch links to a cylinder of radius 10 mm and height 40 mm placed at x = 100 mm, as (command, what it is
/// given, the height the curve ends at, whether it follows the cylinder's height). `Include 3D Geometry` keeps the
/// placement by its path, the others by the name the world gives its body.
fn curves_on(body: &str) -> [(&'static str, Value, f64, bool); 4] {
    [
        ("sketch.helix", json!({"face": [100, 10, 5], "turns": 3, "body": body}), 40.0, true),
        ("sketch.isoparametric_curve", json!({"face": [100, 10, 5], "direction": "v", "body": body}), 40.0, true),
        (
            "surface.offset_curve",
            json!({"face": [100, 10, 5], "body": body, "from": {"edge": [110, 0, 40], "body": body}, "distance": 5}),
            35.0,
            false,
        ),
        ("sketch.include_3d", json!({"refs": [{"edge": [110, 0, 40], "body": body}]}), 40.0, true),
    ]
}

/// `Asm` with two placements of `Part`, a cylinder, the second 100 mm along X: `Asm`, its placement and the second.
fn assembly_of_two_bars(s: &mut Session) -> (u64, u64, u64) {
    let asm = component(s, "Asm");
    component(s, "Part");
    run(s, "solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "name": "Bar"}));
    run(s, "component.activate", json!({"component": asm}));
    let second = run(s, "occurrence.copy", json!({"occurrence": "Part:1", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let placed = s.doc.occurrence_of(asm).unwrap().id;
    (asm, placed, second)
}

/// A 3D sketch in `Asm` with one linked curve.
fn draw_in_assembly(s: &mut Session, asm: u64, (command, given, ..): &(&str, Value, f64, bool)) {
    run(s, "component.activate", json!({"component": asm}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "Lines"}));
    run(s, "sketch.options", json!({"sketch_3d": true}));
    run(s, command, given.clone());
    run(s, "sketch.finish", json!({}));
    run(s, "component.activate", json!({"component": "root"}));
}

/// How high the linked curves of the only sketch in `component` end. They all have their source.
fn curves_end_at(s: &mut Session, component: u64) -> f64 {
    let id = s.doc.features.iter().find(|f| f.component == component && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let r = run(s, "sketch.inspect", json!({"sketch": id}));
    assert!(r["links"].as_array().unwrap().iter().all(|link| link["lost"] != json!(true)), "{r}");
    assert_eq!(s.model.results.iter().find(|r| r.id == id).unwrap().warning, None);
    let ends = r["wires"].as_array().unwrap().iter().flat_map(|w| [w["start"][2].as_f64().unwrap(), w["end"][2].as_f64().unwrap()]);
    ends.fold(f64::NEG_INFINITY, f64::max)
}

fn set_bar_height(s: &mut Session, bar: &str, height: f64) {
    run(s, "timeline.redefine", json!({"feature": bar, "command": "solid.cylinder", "params": {"radius": 10, "height": height, "base": [0, 0, 0]}}));
}

/// #45516: a curve linked to a further placement of a part in the copied assembly is linked to the same placement in
/// the copy: it follows the copy's part and not the original's. The copy lost it before.
#[test]
fn paste_new_takes_a_curve_on_a_further_placement_along() {
    for case in curves_on("Body1 (Asm:1/Part:2)") {
        let mut s = Session::default();
        let (asm, _, second) = assembly_of_two_bars(&mut s);
        draw_in_assembly(&mut s, asm, &case);
        let (command, _, end, follows) = case;
        let r = run(&mut s, "component.paste_new", json!({"component": asm, "translate": [0, 100, 0]}));
        assert_eq!(r["notices"], json!([]), "{command}");
        let copy = r["component"].as_u64().unwrap();
        near(curves_end_at(&mut s, copy), end);
        if !follows {
            continue;
        }
        set_bar_height(&mut s, "Bar", 60.0);
        near(curves_end_at(&mut s, asm), 60.0);
        near(curves_end_at(&mut s, copy), 40.0);
        set_bar_height(&mut s, "Bar (2)", 50.0);
        near(curves_end_at(&mut s, asm), 60.0);
        near(curves_end_at(&mut s, copy), 50.0);
        // A projection goes with the placement it was made on.
        if command == "sketch.include_3d" {
            let copied_second = s.doc.occurrences.iter().filter(|o| o.parent == copy).nth(1).unwrap().id;
            run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [0, 0, 7]}));
            near(curves_end_at(&mut s, asm), 67.0);
            near(curves_end_at(&mut s, copy), 50.0);
            run(&mut s, "occurrence.move", json!({"occurrence": copied_second, "translate": [0, 0, 5]}));
            near(curves_end_at(&mut s, asm), 67.0);
            near(curves_end_at(&mut s, copy), 55.0);
        }
    }
}

/// #45516: such an assembly is pasted into another design, also where one with the same names is there already. It was
/// refused, or its curve was lost.
#[test]
fn a_curve_on_a_further_placement_is_pasted_into_another_design() {
    for case in curves_on("Body1 (Asm:1/Part:2)") {
        let mut source = Session::default();
        let (asm, placed, _) = assembly_of_two_bars(&mut source);
        draw_in_assembly(&mut source, asm, &case);
        let (command, _, end, follows) = case;
        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&source, Vec::new(), vec![vec![placed]]).unwrap())),
            ..Session::default()
        };
        let mut pasted = Vec::new();
        for _ in 0..2 {
            let r = run(&mut target, "component.paste_from_design", json!({}));
            let root = r["paths"][0][0].as_u64().unwrap();
            pasted.push(target.doc.occurrences.iter().find(|o| o.id == root).unwrap().component);
        }
        for copy in &pasted {
            near(curves_end_at(&mut target, *copy), end);
        }
        if follows {
            set_bar_height(&mut target, "Bar (2)", 60.0);
            near(curves_end_at(&mut target, pasted[0]), 40.0);
            near(curves_end_at(&mut target, pasted[1]), 60.0);
        }
        assert!(target.model.results.iter().all(|r| r.error.is_none()), "{command}");
    }
}

/// The assembly inside a component that is placed twice, copied from the second of those: the copy's curve is on its
/// own second part, where its sketch is read.
#[test]
fn a_curve_on_a_further_placement_is_copied_in_its_parents_second_placement() {
    for case in curves_on("Body1 (Parent:1/Asm:1/Part:2)") {
        let mut s = Session::default();
        let parent = component(&mut s, "Parent");
        let (asm, placed, _) = assembly_of_two_bars(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        let second =
            run(&mut s, "occurrence.copy", json!({"component": parent, "parent": 0, "translate": [0, 200, 0]}))["occurrence"].as_u64().unwrap();
        draw_in_assembly(&mut s, asm, &case);
        let (command, _, end, follows) = case;
        let r =
            run(&mut s, "component.paste_new", json!({"component": asm, "occurrence": placed, "path": [second, placed], "translate": [0, 100, 0]}));
        assert_eq!(r["notices"], json!([]), "{command}");
        let copy = r["component"].as_u64().unwrap();
        // A projection keeps its placements by their paths: they go through the parent's second one, as the copy does.
        if command == "sketch.include_3d" {
            let root = r["occurrence"].as_u64().unwrap();
            let bar = s.doc.occurrences.iter().filter(|o| o.parent == copy).nth(1).unwrap().id;
            let sketch = s.doc.features.iter().find_map(|f| match &f.kind {
                solidcraft_doc::FeatureKind::Sketch { sketch, .. } if f.component == copy => Some(sketch),
                _ => None,
            });
            let placement = sketch.unwrap().links[0].placement.as_ref().unwrap();
            assert_eq!((&placement.source, &placement.author), (&vec![second, root, bar], &vec![second, root]));
        }
        near(curves_end_at(&mut s, copy), end);
        if follows {
            set_bar_height(&mut s, "Bar (2)", 50.0);
            near(curves_end_at(&mut s, asm), 40.0);
            near(curves_end_at(&mut s, copy), 50.0);
        }
    }
}

/// A curve on a placement that isn't in the copied one stays with the original, which Paste New says and Paste from
/// Another Design refuses: the part placed beside the assembly, and the part in the assembly's second placement.
#[test]
fn a_curve_on_a_placement_outside_the_copy_stays_outside() {
    for (placed_too, body, face) in [("Part", "Body1 (Part:3)", [0, -90, 5]), ("Asm", "Body1 (Asm:2/Part:1)", [0, -90, 5])] {
        let mut s = Session::default();
        let (asm, placed, _) = assembly_of_two_bars(&mut s);
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": placed_too, "parent": 0, "translate": [0, -100, 0]}));
        draw_in_assembly(&mut s, asm, &("sketch.helix", json!({"face": face, "turns": 3, "body": body}), 40.0, true));
        let mut target = Session {
            foreign_copy: Some(std::sync::Arc::new(crate::ForeignCopy::of(&s, Vec::new(), vec![vec![placed]]).unwrap())),
            ..Session::default()
        };
        let refused = target.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
        assert!(refused.contains(&format!("Lines uses linked body {body}")), "{refused}");
        let r = run(&mut s, "component.paste_new", json!({"component": asm, "translate": [0, 300, 0]}));
        assert_eq!(r["notices"], json!([format!("Lines retains external linked body {body}")]));
    }
}

/// A disc extruded from the rim of the second part, projected. With that part moved but not captured, the original's
/// disc still stands where the part was, and the copy is made with the disc there as well. Once the move is captured the
/// disc goes along, and so does the copy's: that paste was refused, as the copy's disc stayed behind.
#[test]
fn a_disc_on_a_projected_rim_is_copied_with_the_part_moved() {
    for (capture, moved) in [(false, 0.0), (true, 50.0)] {
        let mut s = Session::default();
        let (asm, _, second) = assembly_of_two_bars(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Rim"}));
        run(&mut s, "sketch.project", json!({"refs": [{"edge": [110, 0, 40], "body": "Body1 (Asm:1/Part:2)"}]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Rim", "distance": -5, "operation": "new", "body_name": "Disc"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [0, 50, 0], "capture": capture}));
        run(&mut s, "component.paste_new", json!({"component": asm, "translate": [0, 300, 0]}));
        let r = run(&mut s, "inspect.measure", json!({}));
        for (disc, beside) in [("Disc", 0.0), ("Disc (2)", 300.0)] {
            let body = r["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!(disc)).unwrap();
            near(body["center_of_mass"][1].as_f64().unwrap(), beside + moved);
        }
    }
}

/// Everything a copy keeps of the model. A body is told by its address: two copies of one design
/// share its bodies, so the same address is the same body in everything.
fn kept(m: &crate::CopiedModel) -> String {
    let bodies = |s: &Option<std::sync::Arc<solidcraft_doc::ModelState>>| {
        s.as_ref().map(|s| s.bodies.iter().map(|b| format!("{} {:p}", b.name, std::ptr::from_ref(b))).collect::<Vec<_>>())
    };
    let mut out = format!("{} {:?}\n", m.source_body_count, bodies(&m.state));
    for (id, r) in &m.results {
        out += &format!(
            "{id}: {} {} {:?} {:?} {:?} {:?} {:?} {:?}\n",
            r.skipped,
            r.has_error,
            r.created_bodies,
            r.kept_bodies,
            r.split_bodies,
            r.edited_body,
            bodies(&r.external_before),
            bodies(&r.external_after)
        );
    }
    out
}

/// The copy of the placement `path`, and the one made by reading every body after every feature.
fn copied_both_ways(s: &Session, path: &[u64]) -> [crate::ForeignCopy; 2] {
    [false, true].map(|every| {
        crate::bodies_apart::EVERY_BODY.with(|e| e.set(every));
        let copy = crate::ForeignCopy::of(s, Vec::new(), vec![path.to_vec()]).unwrap();
        crate::bodies_apart::EVERY_BODY.with(|e| e.set(false));
        copy
    })
}

/// An assembly with everything a copy has to take along: a threaded plate, a pin on a hinge, a linked
/// design, a body built outside and moved in, one built inside and moved out, and a cut, a join and a
/// combine made outside on its bodies, which uses one up. Beside it stand parts with nothing to do
/// with it.
fn machine(dir: &std::path::Path) -> (Session, u64, u64) {
    let mut source = Session::default();
    run(&mut source, "solid.box", json!({"length":6,"width":6,"height":30,"body_name":"Bought"}));
    run(&mut source, "file.save", json!({"path": dir.join("bought.sc")}));
    let mut s = Session::default();
    for k in 0..4 {
        run(
            &mut s,
            "solid.box",
            json!({"corner":[200 + 20 * k, 0, 0],"length":10,"width":10,"height":10,"operation":"new","body_name":format!("Other {k}")}),
        );
    }
    run(&mut s, "solid.box", json!({"corner":[0,60,0],"length":20,"width":20,"height":5,"operation":"new","body_name":"Foot"}));
    let unit = component(&mut s, "Unit");
    let plate = component(&mut s, "Plate");
    run(&mut s, "solid.box", json!({"length":60,"width":40,"height":10,"body_name":"Plate"}));
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":12,"base":[50,30,10],"operation":"new","body_name":"Stud"}));
    run(&mut s, "solid.thread", json!({"face":[54,30,16],"designation":"M8","modeled":true}));
    run(&mut s, "solid.box", json!({"corner":[0,20,5],"length":10,"width":10,"height":10,"operation":"new","body_name":"Key"}));
    run(&mut s, "component.activate", json!({"component":unit}));
    let pin = component(&mut s, "Pin");
    run(&mut s, "solid.cylinder", json!({"radius":3,"height":20,"base":[10,10,10],"body_name":"Pin"}));
    run(&mut s, "solid.thread", json!({"face":[13,10,20],"designation":"M6"}));
    run(&mut s, "solid.box", json!({"corner":[-40,0,0],"length":8,"width":8,"height":8,"operation":"new","body_name":"Lent"}));
    run(&mut s, "component.activate", json!({"component":unit}));
    let at = |s: &Session, c: u64| json!({"occurrence": s.doc.occurrence_of(c).unwrap().id, "point": [10, 10, 10], "z": [0, 0, 1]});
    let (a, b) = (at(&s, plate), at(&s, pin));
    run(&mut s, "joint.create", json!({"type":"revolute","a":a,"b":b,"flip":true,"name":"Hinge"}));
    run(&mut s, "component.insert_design", json!({"path": dir.join("bought.sc"), "translate":[30,0,10]}));
    run(&mut s, "component.activate", json!({"component":0}));
    run(&mut s, "component.move_bodies", json!({"bodies":["Foot"],"component":plate}));
    run(&mut s, "component.move_bodies", json!({"bodies":["Lent"],"component":0}));
    run(&mut s, "solid.hole", json!({"position":[30,30,10],"diameter":5}));
    run(&mut s, "solid.box", json!({"corner":[-5,0,0],"length":10,"width":5,"height":10,"operation":"join","targets":["Plate"]}));
    run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Key"],"operation":"cut"}));
    let occurrence = s.doc.occurrence_of(unit).unwrap().id;
    (s, unit, occurrence)
}

/// Copying a component keeps what it kept when every body was read after every feature, and pastes
/// the same: into an empty design, into another with parts of the same names, and into its own, with
/// the linked design's body, the joint and the threads (#46643).
#[test]
fn a_component_is_copied_and_pasted_as_when_every_body_was_read() {
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-copy-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (s, _, unit) = machine(&dir);
    let tops: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| o.id).collect();
    assert!(tops.contains(&unit) && s.doc.links.len() == 1);
    for path in s.doc.occurrences.iter().map(|o| s.doc.first_path(o.component)) {
        let [now, then] = copied_both_ways(&s, &path);
        assert_eq!(kept(&now.model), kept(&then.model), "{path:?}");
    }
    // What the features outside made of the copied bodies: each feature, and the bodies kept from
    // before it and after it.
    let [copy, _] = copied_both_ways(&s, &[unit]);
    let names = |st: &Option<std::sync::Arc<solidcraft_doc::ModelState>>| {
        st.iter().flat_map(|st| st.bodies.iter().map(|b| b.name.clone())).collect::<Vec<_>>().join(" ")
    };
    let outside: Vec<String> = copy
        .model
        .results
        .iter()
        .filter_map(|(id, r)| Some((s.doc.feature(*id)?, r)))
        .skip_while(|(f, _)| f.name != "BodyTransfer1")
        .map(|(f, r)| format!("{}: {} > {}", f.name, names(&r.external_before), names(&r.external_after)))
        .collect();
    let expected = [
        "BodyTransfer1: Foot Plate Key Lent > Foot Plate Key Lent",
        "BodyTransfer2: Lent > Lent",
        "Hole1: Plate > Plate",
        "Box9: Plate > Plate",
        "Combine1: Plate Key > Plate",
    ];
    assert_eq!(outside, expected);

    let (own, _, _) = machine(&dir);
    for (what, into) in [
        ("empty", Session::default()),
        ("the same parts", own),
        ("its own", Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())),
    ] {
        let held = |s: &Session| {
            (s.world_state().unwrap().bodies.len(), s.doc.assembly.joints.len(), s.model.state().modelled_threads.len(), s.doc.links.len())
        };
        let (bodies, joints, threads, links) = held(&into);
        let before = into.doc.to_json();
        let pasted = copied_both_ways(&s, &[unit]).map(|copy| {
            let mut target = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
            target.foreign_copy = Some(std::sync::Arc::new(copy));
            let reply = run(&mut target, "component.paste_from_design", json!({"translate":[0,200,0]}));
            let sizes: Vec<(String, String)> = target
                .world_state()
                .unwrap()
                .bodies
                .iter()
                .map(|b| (b.name.clone(), format!("{} {} {:?}", b.body.face_count(), b.mesh().triangles.len(), b.mesh().bounds())))
                .collect();
            let failed: Vec<String> = target.model.results.iter().filter_map(|r| r.error.clone()).collect();
            (reply, target.doc.to_json(), sizes, failed, held(&target))
        });
        assert_eq!(pasted[0], pasted[1], "{what}");
        let (reply, _, _, failed, now) = &pasted[0];
        // The body of the linked design comes along, its link does not.
        assert_eq!((now, failed.len()), (&(bodies + 5, joints + 1, threads + 1, links), 0), "{what}: {reply} {failed:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Copying one part reads the bodies each feature made, not every body for every feature.
#[test]
fn copying_a_part_reads_only_the_bodies_each_feature_changed() {
    for n in [10, 40] {
        let mut s = Session::default();
        for k in 0..n {
            run(&mut s, "component.activate", json!({"component":0}));
            component(&mut s, &format!("Part {k}"));
            run(&mut s, "solid.box", json!({"corner":[20 * k, 0, 0],"length":10,"width":10,"height":10}));
        }
        let read = &crate::bodies_apart::BODIES_GIVEN;
        read.with(|r| r.set(0));
        let path = s.doc.first_path(s.doc.components.iter().map(|c| c.id).max().unwrap());
        crate::ForeignCopy::of(&s, Vec::new(), vec![path]).unwrap();
        let read = read.with(std::cell::Cell::get);
        assert!((n..=3 * n).contains(&read), "{read} bodies read for {n} parts");
    }
}
