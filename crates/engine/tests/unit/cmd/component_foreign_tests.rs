#![allow(clippy::unwrap_used)]
use crate::{ForeignCopy, Session};
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;
use std::sync::Arc;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}
fn created(s: &mut Session, name: &str) -> (u64, u64) {
    let c = run(s, "component.create", json!({"name": name}));
    (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
}
fn volume(s: &mut Session, id: u64) -> f64 {
    run(s, "component.properties", json!({"component": id}))["total"]["volume_mm3"].as_f64().unwrap()
}
fn design(name: &str) -> Session {
    let mut s = crate::session();
    s.doc_mut().name = name.into();
    s
}
/// `s` copies its placement `path` for another design.
fn copied(s: &Session, path: Vec<u64>) -> Option<Arc<ForeignCopy>> {
    ForeignCopy::of(s, Vec::new(), vec![path]).ok().map(Arc::new)
}

/// A component copied in another design pastes as an independent copy of it and what it holds:
/// its history, its appearances, a part placed twice in it still one component placed twice,
/// where it is in the world, named "(2)" where the name is taken, as one step to undo.
#[test]
fn a_component_from_another_design_pastes_with_its_history() {
    let mut source = design("Bracket");
    let (assembly, at) = created(&mut source, "Assembly");
    let (child, _) = created(&mut source, "Child");
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    run(&mut source, "appearance.assign", json!({"bodies": ["Cube"], "color": "#abcdef"}));
    run(&mut source, "occurrence.copy", json!({"component": child}));
    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
    run(&mut source, "occurrence.move", json!({"occurrence": at, "translate": [0, 30, 0]}));
    let was = source.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    let box_features = source.doc.features.len();

    let mut s = design("Frame");
    created(&mut s, "Assembly");
    run(&mut s, "component.activate", json!({"component": 0}));
    s.foreign_copy = copied(&source, vec![at]);
    let undo = s.undo.len();
    let out = run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(s.undo.len(), undo + 1);
    let new = s.doc.components.iter().find(|c| c.name == "Assembly (2)").expect("named (2)").id;
    assert_eq!(out["paths"], json!([[s.doc.occurrence_of(new).unwrap().id]]));
    let kids: Vec<_> = s.doc.occurrences.iter().filter(|o| o.parent == new).collect();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0].component, kids[1].component, "still one component placed twice");
    assert_eq!(s.doc.features.len(), box_features, "the box's history came along");
    assert!((volume(&mut s, new) - 16.0).abs() < 1e-6);
    assert_eq!(s.doc.appearances.bodies["Cube"].color, [0xab, 0xcd, 0xef]);
    let is = s.world_state().unwrap().body("Cube").unwrap().mesh().bounds();
    assert!(was.min.dist(is.min) < 1e-6 && was.max.dist(is.max) < 1e-6, "{was:?} vs {is:?}");
    // Its history is its own: changing it here leaves the original as it was.
    let copy = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Box { .. })).unwrap();
    let parameter = copy.param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name": parameter, "expression": "3 mm"}));
    assert!((volume(&mut s, new) - 24.0).abs() < 1e-6);
    assert!((volume(&mut source, assembly) - 16.0).abs() < 1e-6);
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(reopened.occurrences.iter().filter(|o| o.parent == new).count(), 2);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.components.iter().all(|c| c.name != "Assembly (2)"));
}

/// The user parameters a pasted component uses come along: as they were where the name is
/// free, else renamed `w_2`, its features following; this design's own `w` stays as it is.
#[test]
fn user_parameters_come_along_renamed_where_taken() {
    let mut source = design("Bracket");
    run(&mut source, "parameters.add", json!({"name": "w", "expression": "4 mm"}));
    let (_, at) = created(&mut source, "Part");
    let feature = run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}))["feature"].as_u64().unwrap();
    let length = source.doc.feature(feature).unwrap().param_names[0].clone();
    run(&mut source, "parameters.change", json!({"name": length, "expression": "w"}));

    let mut s = design("Frame");
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    let w2 = s.doc.params.iter().find(|p| p.name == "w_2").expect("w came along as w_2");
    assert_eq!(w2.expr, "4 mm");
    assert_eq!(s.doc.params.iter().find(|p| p.name == "w").unwrap().expr, "10 mm");
    let part = s.doc.components.iter().find(|c| c.name == "Part").unwrap().id;
    assert!((volume(&mut s, part) - 16.0).abs() < 1e-6);
    run(&mut s, "parameters.change", json!({"name": "w_2", "expression": "1 mm"}));
    assert!((volume(&mut s, part) - 4.0).abs() < 1e-6, "the copy follows w_2");
}

/// A 3D sketch point placed by a parameter whose name is taken here pastes with the renamed
/// parameter in its expressions, and follows that one, not this design's own `w` (#10608).
#[test]
fn a_3d_point_placed_by_a_taken_parameter_follows_it_renamed() {
    let mut source = design("Bracket");
    run(&mut source, "parameters.add", json!({"name": "w", "expression": "4 mm"}));
    let (_, at) = created(&mut source, "Part");
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Marks"}));
    run(&mut source, "sketch.options", json!({"sketch_3d": true}));
    run(&mut source, "sketch.point3d", json!({"point": ["w", 0, "2 * w"]}));
    run(&mut source, "sketch.finish", json!({}));

    let mut s = design("Frame");
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    let sketch = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let exprs = s
        .doc
        .sketch(sketch)
        .unwrap()
        .wire_constraints
        .iter()
        .find_map(|c| match &c.kind {
            solidcraft_sketch::WireConstraintKind::Fix { exprs: Some(e), .. } => Some(e.clone()),
            _ => None,
        })
        .expect("the point's placing Fix came along");
    assert_eq!(exprs.x.as_deref(), Some("w_2"), "{exprs:?}");
    assert!(exprs.z.as_deref().is_some_and(|z| z.contains("w_2")), "{exprs:?}");
    let point = |s: &Session| {
        let world = s.world_state().unwrap();
        world.sketch(sketch).unwrap().sketch.wires[0].fit[0]
    };
    let p = point(&s);
    assert!((p.x - 4.0).abs() < 1e-6 && (p.z - 8.0).abs() < 1e-6, "{p:?}");
    run(&mut s, "parameters.change", json!({"name": "w_2", "expression": "7 mm"}));
    let p = point(&s);
    assert!((p.x - 7.0).abs() < 1e-6 && (p.z - 14.0).abs() < 1e-6, "the copy follows w_2: {p:?}");
    run(&mut s, "parameters.change", json!({"name": "w", "expression": "20 mm"}));
    assert!((point(&s).x - 7.0).abs() < 1e-6, "not this design's own w");
}

/// A component whose features use what isn't in it (here a body outside it) isn't pasted into
/// another design: it is refused, saying what, and the design is left as it was.
#[test]
fn a_component_using_what_is_outside_it_is_refused_saying_what() {
    let mut source = design("Bracket");
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let (_, at) = created(&mut source, "Part");
    run(&mut source, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Pin"}));
    run(&mut source, "solid.move", json!({"bodies": ["Cube"], "translate": [10, 0, 0]}));

    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    let saved = s.doc.to_json();
    let error = s.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("uses body Cube"), "{error}");
    assert_eq!(s.doc.to_json(), saved);
}

/// An end cap in a component, closing a frame member outside it, uses that member and the face
/// it was picked on: it isn't pasted into another design, which has neither.
#[test]
fn an_end_cap_on_a_member_outside_its_component_is_refused_saying_what() {
    let mut source = design("Rack");
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut source, "sketch.options", json!({"sketch_3d": true}));
    run(&mut source, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut source, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    run(&mut source, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": tube}));
    let (_, at) = created(&mut source, "Caps");
    let index = {
        let st = source.model.state();
        let b = st.body("Post").unwrap();
        (0..b.body.face_count())
            .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().z > 0.999 && (pl.origin.z - 300.0).abs() < 1e-6))
            .unwrap()
    };
    run(&mut source, "frame.end_cap", json!({"faces": [{"body": "Post", "index": index, "face": [18.5, 0, 300]}], "thickness": 6}));

    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    let saved = s.doc.to_json();
    let error = s.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("uses feature reference") && error.contains("uses exact face attachment to Post"), "{error}");
    assert_eq!(s.doc.to_json(), saved);
}

/// A Rotate step in a component, turning a frame member outside it, uses that member: it isn't
/// pasted into another design, where the member's feature id could name something else.
#[test]
fn a_rotate_step_on_a_member_outside_its_component_is_refused_saying_what() {
    let mut source = design("Rack");
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Post path"}));
    run(&mut source, "sketch.options", json!({"sketch_3d": true}));
    run(&mut source, "sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]}));
    run(&mut source, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3, "outer_radius": 0});
    run(&mut source, "frame.member", json!({"sketch": "Post path", "name": "Post member", "body_name": "Post", "profile": tube}));
    let index = {
        let st = source.model.state();
        let b = st.body("Post").unwrap();
        (0..b.body.face_count())
            .find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().x > 0.999 && (pl.origin.x - 20.0).abs() < 1e-6))
            .unwrap()
    };
    // The command refuses a member outside the active component, so the step is made at the
    // root and moved in, as an old or hand-edited design can hold it.
    let turn = run(&mut source, "frame.rotate_member", json!({"face": {"body": "Post", "index": index, "face": [20, 0, 150]}, "angle": "30 deg"}));
    let (turns, at) = created(&mut source, "Turns");
    source.doc_mut().feature_mut(turn["feature"].as_u64().unwrap()).unwrap().component = turns;
    source.refresh();

    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    let saved = s.doc.to_json();
    let error = s.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("uses feature reference"), "{error}");
    assert_eq!(s.doc.to_json(), saved);
}

#[test]
fn construction_plane_with_an_external_face_is_refused_when_pasted_into_another_design() {
    let mut source = design("Source");
    run(&mut source, "solid.box", json!({"length":2,"width":2,"height":2,"body_name":"Cube"}));
    let (_, at) = created(&mut source, "Planes");
    run(&mut source, "construct.plane.offset", json!({"base":{"face":[1,1,2]},"offset":2,"name":"Above"}));

    let mut s = design("Destination");
    s.foreign_copy = copied(&source, vec![at]);
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let error = s.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(error.contains("uses exact face attachment to Cube"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
}

/// A component that bodies were moved into (a body transfer, as Create Components from Bodies
/// makes) pastes into another design, which has none of the components the transfer names.
#[test]
fn a_component_bodies_were_moved_into_pastes_into_another_design() {
    let mut source = design("Bracket");
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "Cube"}));
    let (part, at) = created(&mut source, "Part");
    run(&mut source, "component.move_bodies", json!({"bodies": ["Cube"], "component": part}));
    run(&mut source, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Pin"}));

    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    let new = s.doc.components.iter().find(|c| c.name == "Part").unwrap().id;
    let state = s.model.state();
    assert_eq!(s.doc.model_body_component(state.body("Cube").unwrap()), new);
    assert_eq!(s.doc.model_body_component(state.body("Pin").unwrap()), new);
    // The body moved in from outside comes as an imported body.
    assert!(s.doc.find_feature("BodyImport1").is_some_and(|f| f.component == new));
}

/// With `placement: "origin"` (#17621), components pasted from another design go to the origin of
/// the component they go into, not where they were in the world: the first copied component's
/// origin on the target's origin, each body where it was from its own component's origin, and a
/// second copied component kept where it was from the first. A placement other than `world` or
/// `origin` is refused.
#[test]
fn components_pasted_at_the_origin_keep_their_own_origins() {
    let mut source = design("Parts");
    let (_, at_a) = created(&mut source, "A");
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2, "body_name": "CubeA"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    let (_, at_b) = created(&mut source, "B");
    run(&mut source, "solid.box", json!({"length": 3, "width": 3, "height": 3, "body_name": "CubeB"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    for (at, by) in [(at_a, [0, 30, 0]), (at_b, [10, 30, 5])] {
        run(&mut source, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut source, "occurrence.move", json!({"occurrence": at, "translate": by}));
    }
    let bounds = |s: &Session, body: &str| s.world_state().unwrap().body(body).unwrap().mesh().bounds();
    let (was_a, was_b) = (bounds(&source, "CubeA"), bounds(&source, "CubeB"));

    let mut s = design("Assembly");
    let (target, at_target) = created(&mut s, "Target");
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "occurrence.ground", json!({"occurrence": at_target, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": at_target, "translate": [5, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": target}));
    s.foreign_copy = ForeignCopy::of(&source, Vec::new(), vec![vec![at_a], vec![at_b]]).ok().map(Arc::new);
    let refused = s.execute("component.paste_from_design", &json!({"placement": "cursor"}));
    assert!(refused.unwrap_err().to_string().contains("placement"));
    let out = run(&mut s, "component.paste_from_design", json!({"placement": "origin"}));
    assert_eq!(out["paths"].as_array().map(Vec::len), Some(2));

    let pasted = s.doc.components.iter().find(|c| c.name == "A").unwrap().id;
    let placed = s.doc.occurrences.iter().find(|o| o.component == pasted).unwrap();
    assert_eq!(placed.parent, target);
    assert!(solidcraft_doc::is_identity(&placed.transform), "{:?}", placed.transform);
    let (is_a, is_b) = (bounds(&s, "CubeA"), bounds(&s, "CubeB"));
    // In the target (placed at x = 5): A's cube where it is from A's origin, B's where it was from A's.
    let shift = Vec3::new(5.0, -30.0, 0.0);
    assert!(is_a.min.dist(was_a.min + shift) < 1e-6 && is_a.max.dist(was_a.max + shift) < 1e-6, "{was_a:?} vs {is_a:?}");
    assert!(is_b.min.dist(was_b.min + shift) < 1e-6 && is_b.max.dist(was_b.max + shift) < 1e-6, "{was_b:?} vs {is_b:?}");
}

/// A sheet metal part pasted from another design keeps the thickness of its rule: the rule
/// comes along where this design would give it another, and this design's default stays.
#[test]
fn a_sheet_metal_part_brings_its_rule_from_another_design() {
    let mut source = design("Bracket");
    let (part, at) = created(&mut source, "Sheet");
    run(&mut source, "parameters.add", json!({"name": "gauge", "expression": "6 mm"}));
    run(&mut source, "sheet.manage_rules", json!({"name": "Thick", "thickness": "gauge", "active": true}));
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut source, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 10]}));
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "sheet.flange", json!({"sketch": "Base"}));
    assert!((volume(&mut source, part) - 1800.0).abs() < 1e-6);
    run(&mut source, "component.activate", json!({"component": 0}));
    let pasted = |s: &mut Session| {
        run(s, "component.paste_from_design", json!({}));
        let id = s.doc.components.iter().rfind(|c| c.name.starts_with("Sheet")).unwrap().id;
        assert!((volume(s, id) - 1800.0).abs() < 1e-6);
    };

    // The rule's parameter comes with it.
    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    pasted(&mut s);
    assert_eq!(s.doc.sheet_rule(None).name, "Steel (mm)", "this design's default stays");
    assert!(s.doc.param("gauge").is_some());

    // A different rule and parameter of those names here stay as they are.
    let mut s = design("Other");
    run(&mut s, "parameters.add", json!({"name": "gauge", "expression": "1 mm"}));
    run(&mut s, "sheet.manage_rules", json!({"name": "Thick", "thickness": "3 mm", "active": true}));
    s.foreign_copy = copied(&source, vec![at]);
    pasted(&mut s);
    assert_eq!(s.doc.sheet_rule(None).thickness, "3 mm");
    assert_eq!(s.doc.sheet_rule(Some("Thick (2)")).thickness, "gauge_2");

    // Pasted again, the same rule serves: no second copy of it.
    run(&mut source, "sheet.manage_rules", json!({"name": "Thick", "thickness": "6 mm"}));
    let mut s = design("Again");
    s.foreign_copy = copied(&source, vec![at]);
    pasted(&mut s);
    pasted(&mut s);
    assert_eq!(s.doc.sheet.rules.len(), 2);

    // A part here still names a deleted rule: the pasted one does not take its name.
    // `sheet.manage_rules` refuses to delete a rule a part uses, so the rule goes as it went from
    // a design saved before that refusal.
    let mut s = design("Deleted");
    let (own, _) = created(&mut s, "Own");
    run(&mut s, "sheet.manage_rules", json!({"name": "Thick", "thickness": "3 mm"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Plate"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 10]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Plate", "rule": "Thick"}));
    s.doc_mut().sheet.rules.retain(|r| r.name != "Thick");
    s.refresh();
    let before = volume(&mut s, own);
    run(&mut s, "component.activate", json!({"component": 0}));
    s.foreign_copy = copied(&source, vec![at]);
    pasted(&mut s);
    assert!((volume(&mut s, own) - before).abs() < 1e-6);

    // A rule that reads a parameter of a feature left behind is refused by name.
    run(&mut source, "component.create", json!({"name": "Block"}));
    run(&mut source, "solid.box", json!({"length": 2, "width": 2, "height": 2}));
    let outside = source.doc.features.last().unwrap().param_names[0].clone();
    run(&mut source, "component.activate", json!({"component": 0}));
    run(&mut source, "sheet.manage_rules", json!({"name": "Thick", "bend_radius": outside}));
    let mut s = design("Outside");
    s.foreign_copy = copied(&source, vec![at]);
    let refused = s.execute("component.paste_from_design", &json!({})).unwrap_err().to_string();
    assert!(refused.contains(&format!("reads {outside}")), "{refused}");
}

/// A physical material the copied design defines comes along with the bodies made of it, so
/// they weigh what they did. A different material of that name here stays as it is.
#[test]
fn a_material_the_source_design_defines_comes_along() {
    let mut source = design("Bracket");
    let (part, at) = created(&mut source, "Part");
    run(&mut source, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Cube"}));
    run(&mut source, "material.create", json!({"name": "Alloy", "density_g_cm3": 20.0}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Alloy"}));
    run(&mut source, "component.activate", json!({"component": 0}));
    let mass = |s: &mut Session, name: &str| {
        let id = s.doc.components.iter().find(|c| c.name == name).unwrap().id;
        run(s, "component.properties", json!({"component": id}))["total"]["mass_g"].as_f64().unwrap()
    };
    assert!((mass(&mut source, "Part") - 20.0).abs() < 1e-6, "{part}");

    let mut s = design("Frame");
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    assert!((mass(&mut s, "Part") - 20.0).abs() < 1e-6);
    // Pasted again, it is the same material, not a second one of the same values.
    run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(s.doc.user_materials.len(), 1);

    let mut s = design("Other");
    run(&mut s, "material.create", json!({"name": "Alloy", "density_g_cm3": 2.0}));
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    assert!((mass(&mut s, "Part") - 20.0).abs() < 1e-6);
    assert_eq!(s.doc.materials["Cube"], "Alloy (2)");
    assert_eq!(s.doc.user_materials[0].density, 2.0);
    run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(s.doc.user_materials.len(), 2);

    // Only a numbered copy counts as one: another material of the same values keeps to itself.
    let mut s = design("Lab");
    run(&mut s, "material.create", json!({"name": "Alloy (Lab)", "density_g_cm3": 20.0}));
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(s.doc.materials["Cube"], "Alloy");

    // A name that already ends in a number is numbered without a space, and found again.
    run(&mut source, "material.create", json!({"name": "Resin (2)", "density_g_cm3": 20.0}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Resin (2)"}));
    let mut s = design("Resins");
    run(&mut s, "material.create", json!({"name": "Resin (2)", "density_g_cm3": 2.0}));
    s.foreign_copy = copied(&source, vec![at]);
    run(&mut s, "component.paste_from_design", json!({}));
    run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(s.doc.materials["Cube"], "Resin (2)(2)");
    assert_eq!(s.doc.user_materials.len(), 2);
}

/// The friction and restitution of a material (`material.contact`) come along with it, whether a
/// component or its bodies are pasted: a design material's under the name its copy gets, a
/// built-in one's unless this design has its own. Two materials that differ only in friction are
/// not the same.
#[test]
fn a_materials_contact_comes_along_from_another_design() {
    let contact = |static_friction: f64| solidcraft_doc::ContactProperties { static_friction, dynamic_friction: 0.5, restitution: 0.1 };
    let set = |s: &mut Session, material: &str, static_friction: f64| {
        let p = json!({"material": material, "static_friction": static_friction, "dynamic_friction": 0.5, "restitution": 0.1});
        run(s, "material.contact", p);
    };
    let mut source = design("Bracket");
    let (_, at) = created(&mut source, "Part");
    let bodies = ["Cube", "Pad", "Plain"];
    for (i, body) in bodies.iter().enumerate() {
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20 * i, 0, 0], "body_name": body}));
    }
    run(&mut source, "material.create", json!({"name": "Grip", "density_g_cm3": 1.2}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Steel"}));
    run(&mut source, "material.assign", json!({"bodies": ["Pad"], "material": "Grip"}));
    for (material, friction) in [("Steel", 0.8), ("Grip", 0.9), ("Default", 0.7), ("Brass", 0.3)] {
        set(&mut source, material, friction);
    }
    run(&mut source, "component.activate", json!({"component": 0}));
    let names = || bodies.iter().map(|b| b.to_string()).collect::<Vec<_>>();
    let copies = [copied(&source, vec![at]), ForeignCopy::of(&source, names(), Vec::new()).ok().map(Arc::new)];
    for (copy, whole) in copies.into_iter().zip([true, false]) {
        let mut s = design("Frame");
        s.foreign_copy = copy.clone();
        run(&mut s, "component.paste_from_design", json!({}));
        for (body, material, friction) in [("Cube", "Steel", 0.8), ("Pad", "Grip", 0.9), ("Plain", "Default", 0.7)] {
            assert_eq!(s.doc.body_contact(body), Some((material.to_string(), contact(friction))), "component: {whole}");
        }
        assert_eq!(s.doc.material_contact("Brass"), None, "no copied body is made of it");

        // This design's Steel keeps its own values, and its Grip, alike but for the friction, stays
        // apart from the one brought, which a second paste finds again.
        let mut s = design("Other");
        run(&mut s, "material.create", json!({"name": "Grip", "density_g_cm3": 1.2}));
        set(&mut s, "Steel", 0.2);
        s.foreign_copy = copy;
        run(&mut s, "component.paste_from_design", json!({}));
        run(&mut s, "component.paste_from_design", json!({}));
        assert_eq!(s.doc.body_contact("Cube"), Some(("Steel".to_string(), contact(0.2))), "component: {whole}");
        assert_eq!(s.doc.body_contact("Pad"), Some(("Grip (2)".to_string(), contact(0.9))), "component: {whole}");
        assert_eq!(s.doc.material_contact("Grip"), None);
        assert_eq!(s.doc.user_materials.len(), 2);
    }
}

/// A body keeps what it is drawn with, its print face and its plastic rule when its component is
/// copied, by Paste New and from another design, as a rename keeps them.
#[test]
fn a_copied_body_keeps_its_print_face_plastic_rule_and_edge_settings() {
    let mut source = design("Bracket");
    let (part, at) = created(&mut source, "Part");
    run(&mut source, "solid.box", json!({"length": 20, "width": 10, "height": 5, "body_name": "Cube"}));
    run(&mut source, "parameters.add", json!({"name": "wall", "expression": "2 mm"}));
    run(&mut source, "plastic.manage_rules", json!({"name": "Housing", "thickness": "wall", "draft": "3 deg"}));
    run(&mut source, "plastic.assign_rule", json!({"bodies": ["Cube"], "rule": "Housing"}));
    run(&mut source, "body.print_face", json!({"body": "Cube", "point": [20, 5, 2]}));
    run(&mut source, "body.edge_lines", json!({"body": "Cube", "show": false}));
    source.doc_mut().triangle_edge_bodies.insert("Cube".into());

    let check = |s: &Session, body: &str| {
        assert_eq!(s.doc.plastic.assigned.get(body).map(String::as_str), Some("Housing"), "{body}");
        assert!(s.doc.plastic_rule("Housing").is_some(), "the rule came along");
        assert!(s.doc.edgeless_bodies.contains(body), "{body}");
        assert!(s.doc.triangle_edge_bodies.contains(body), "{body}");
        let state = s.model.state();
        let face = s.doc.print_face(&state, state.body(body).unwrap()).expect("a print face").unwrap();
        assert!(face.normal.x > 0.99, "{face:?}");
    };

    run(&mut source, "component.activate", json!({"component": 0}));
    let mut other = design("Frame");
    other.foreign_copy = copied(&source, vec![at]);
    run(&mut other, "component.paste_from_design", json!({}));
    check(&other, "Cube");

    // The rule's parameter comes along, under another name where this design has its own.
    let mut taken = design("Taken");
    run(&mut taken, "parameters.add", json!({"name": "wall", "expression": "5 mm"}));
    taken.foreign_copy = copied(&source, vec![at]);
    run(&mut taken, "component.paste_from_design", json!({}));
    let rule = taken.doc.plastic_rule("Housing").unwrap();
    assert_eq!(rule.thickness, "wall_2");
    let (values, _) = taken.doc.param_values();
    assert!((taken.doc.plastic_values(&values, &rule).unwrap().thickness - 2.0).abs() < 1e-9);

    run(&mut source, "component.paste_new", json!({"component": part}));
    check(&source, "Cube (2)");
    check(&source, "Cube");
}

/// Bodies copied in another design paste made of what they were made of and looking as they
/// looked there, as a copy in their own design does: their material (one that design defines
/// comes along), the mass they are given, their own look, else the look of the component they were in.
#[test]
fn bodies_from_another_design_keep_their_material_and_look() {
    let mut source = design("Bracket");
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"}));
    run(&mut source, "material.assign", json!({"bodies": ["Cube"], "material": "Brass"}));
    run(&mut source, "appearance.assign", json!({"bodies": ["Cube"], "color": "#abcdef"}));
    run(&mut source, "body.mass", json!({"body": "Cube", "mass": 0.25}));
    let (part, at) = created(&mut source, "Part");
    run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "body_name": "Peg"}));
    run(&mut source, "material.create", json!({"name": "Alloy", "density_g_cm3": 20.0}));
    run(&mut source, "material.assign", json!({"bodies": ["Peg"], "material": "Alloy"}));
    // A copy that is made of Alloy because the body it copies is.
    run(&mut source, "solid.move", json!({"bodies": ["Peg"], "copy": true, "translate": [0, 20, 0]}));
    run(&mut source, "appearance.assign", json!({"components": [part.to_string()], "color": "#123456"}));
    run(&mut source, "component.activate", json!({"component": 0}));

    let mut s = design("Frame");
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "body_name": "Cube"}));
    s.foreign_copy = ForeignCopy::of(&source, vec!["Cube".into(), "Peg".into()], Vec::new()).ok().map(Arc::new);
    let out = run(&mut s, "component.paste_from_design", json!({}));
    assert_eq!(out["bodies"], json!(["Cube (2)", "Peg"]));
    assert_eq!(s.doc.body_material("Cube (2)"), "Brass");
    assert_eq!(s.doc.body_material("Peg"), "Alloy");
    assert_eq!((s.doc.body_mass("Cube (2)"), s.doc.body_mass("Cube"), s.doc.body_mass("Peg")), (Some(0.25), None, None));
    assert_eq!(s.doc.user_material("Alloy").map(|m| m.density), Some(20.0));
    assert_eq!(s.doc.appearances.bodies.get("Cube (2)").map(|look| look.color), Some([0xab, 0xcd, 0xef]));
    assert_eq!(s.doc.appearances.bodies.get("Peg").map(|look| look.color), Some([0x12, 0x34, 0x56]));
    assert!(!s.doc.materials.contains_key("Cube"), "the body that was here keeps what it had");

    // In a design with an Alloy of its own, every copy of a body takes the Alloy brought along,
    // and so does a body that is Alloy as a copy of another (copied with a component here).
    let alloy = |s: &Session, body: &str| s.doc.user_material(&s.doc.body_material(body)).map(|m| m.density);
    let mut other = design("Other");
    run(&mut other, "material.create", json!({"name": "Alloy", "density_g_cm3": 2.0}));
    // Peg as both placements of its part show it.
    run(&mut source, "occurrence.copy", json!({"component": part, "translate": [0, 0, 50]}));
    let pegs: Vec<String> = source.world_state().unwrap().bodies.iter().filter(|b| b.definition_name() == "Peg").map(|b| b.name.clone()).collect();
    assert_eq!(pegs.len(), 2, "{pegs:?}");
    other.foreign_copy = ForeignCopy::of(&source, pegs, Vec::new()).ok().map(Arc::new);
    assert_eq!(run(&mut other, "component.paste_from_design", json!({}))["bodies"], json!(["Peg", "Peg (2)"]));
    assert_eq!((alloy(&other, "Peg"), alloy(&other, "Peg (2)")), (Some(20.0), Some(20.0)));
    let mut other = design("Third");
    run(&mut other, "material.create", json!({"name": "Alloy", "density_g_cm3": 2.0}));
    other.foreign_copy = ForeignCopy::of(&source, vec!["Peg (2)".into()], vec![vec![at]]).ok().map(Arc::new);
    assert_eq!(run(&mut other, "component.paste_from_design", json!({}))["bodies"], json!(["Peg (2)"]));
    assert_eq!(alloy(&other, "Peg (2)"), Some(20.0));
}

/// A solid and a closed surface copied together from another design keep their own names: the
/// pasted Block is the 20 mm box, Can the closed surface.
#[test]
fn a_solid_and_a_closed_surface_from_another_design_keep_their_names() {
    let mut source = design("Parts");
    run(&mut source, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [50, 0, 0], "body_name": "Block"}));
    run(&mut source, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    let made = run(&mut source, "sketch.line", json!({"points": [[0, 0], [5, 0], [5, 10], [0, 10]]}));
    let curves = made["created"]["curves"].clone();
    run(&mut source, "sketch.finish", json!({}));
    run(&mut source, "surface.revolve", json!({"sketch": "Profile", "curves": curves, "axis": "y", "body_name": "Can"}));
    run(&mut source, "appearance.assign", json!({"bodies": ["Block"], "color": "#abcdef"}));
    let mut s = design("Target");
    s.foreign_copy = ForeignCopy::of(&source, vec!["Block".into(), "Can".into()], Vec::new()).ok().map(Arc::new);
    run(&mut s, "component.paste_from_design", json!({}));
    let state = s.model.state();
    let kinds: Vec<_> = state.bodies.iter().map(|b| (b.name.clone(), b.is_surface(), b.body.exact_bounds().map(|x| x.min.x.round()))).collect();
    let block = state.body("Block").unwrap_or_else(|| panic!("{kinds:?}"));
    let can = state.body("Can").unwrap_or_else(|| panic!("{kinds:?}"));
    assert!(!block.is_surface() && can.is_surface(), "{kinds:?}");
    let volume = solidcraft_kernel::measure(&block.body).unwrap().volume;
    assert!((volume - 8000.0).abs() < 1e-6, "{volume}: {kinds:?}");
}

/// A mesh body copied in another design pastes as a mesh body, alone and beside a solid, where it
/// is in the world and looking as it did, in one step to undo. It made the whole paste fail (#45776).
#[test]
fn a_mesh_body_from_another_design_pastes_as_a_mesh_body() {
    let dir = crate::tests::Folder::new("paste-mesh");
    let path = dir.path("wedge.obj");
    // A wedge 9 x 7 x 5: volume 9 * 7 * 5 / 2 = 157.5.
    std::fs::write(&path, "v 0 0 0\nv 9 0 0\nv 9 7 0\nv 0 7 0\nv 0 0 5\nv 0 7 5\nf 1 4 3 2\nf 1 5 6 4\nf 2 3 6 5\nf 1 2 5\nf 4 6 3\n").unwrap();
    let mut source = design("Scan");
    let mesh = run(&mut source, "file.insert_mesh", json!({"path": path, "units": "mm"}))["bodies"][0].as_str().unwrap().to_string();
    run(&mut source, "solid.box", json!({"length": 20, "width": 14, "height": 6, "corner": [30, 0, 0], "body_name": "Block"}));
    run(&mut source, "appearance.assign", json!({"bodies": [mesh], "color": "#abcdef"}));
    run(&mut source, "material.assign", json!({"bodies": [mesh], "material": "Brass"}));
    let was = source.world_state().unwrap().body(&mesh).unwrap().mesh().bounds();
    let diagonals = source.world_state().unwrap().body(&mesh).unwrap().body.fan_diagonals().map(<[_]>::len);

    for bodies in [vec![mesh.clone()], vec![mesh.clone(), "Block".to_string()]] {
        let mut s = design("Frame");
        // The target has a component that stands elsewhere: the bodies keep their world places.
        let (_, at) = created(&mut s, "Holder");
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.ground", json!({"occurrence": at, "grounded": false}));
        run(&mut s, "occurrence.move", json!({"occurrence": at, "translate": [0, 100, 0], "capture": true}));
        let holder = s.doc.components.iter().find(|c| c.name == "Holder").unwrap().id;
        s.foreign_copy = ForeignCopy::of(&source, bodies.clone(), Vec::new()).ok().map(Arc::new);
        let (undo, before) = (s.undo.len(), s.doc.features.len());
        let out = run(&mut s, "component.paste_from_design", json!({"component": holder}));
        assert_eq!(out["bodies"], json!(bodies));
        assert_eq!(out["features"].as_array().unwrap().len(), bodies.len(), "a feature for each kind: {out}");
        assert_eq!(out["feature"], out["features"][0]);
        assert_eq!(s.undo.len(), undo + 1, "one step");
        let world = s.world_state().unwrap();
        let pasted = world.body(&mesh).unwrap();
        assert!(pasted.body.is_mesh());
        assert_eq!(pasted.body.fan_diagonals().map(<[_]>::len), diagonals);
        let is = pasted.mesh().bounds();
        assert!(was.min.dist(is.min) < 1e-9 && was.max.dist(is.max) < 1e-9, "{was:?} vs {is:?}");
        assert!((solidcraft_kernel::measure(&pasted.body).unwrap().volume - 157.5).abs() < 1e-6);
        assert_eq!(s.doc.appearances.bodies.get(&mesh).map(|look| look.color), Some([0xab, 0xcd, 0xef]));
        assert_eq!(s.doc.body_material(&mesh), "Brass");
        if bodies.len() == 2 {
            let block = world.body("Block").unwrap();
            assert!(!block.body.is_mesh());
            assert!((solidcraft_kernel::measure(&block.body).unwrap().volume - 1680.0).abs() < 1e-6);
        }
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        assert_eq!(reopened.features.len(), before + bodies.len());
        let stored = reopened.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::MeshImport { meshes, .. } => {
                Some((f.component, f.body_names.clone(), meshes.iter().map(|m| m.name.clone()).collect::<Vec<_>>()))
            }
            _ => None,
        });
        assert_eq!(stored, Some((holder, vec![mesh.clone()], vec![mesh.clone()])));
        // Pasted again, each is a copy beside the first, under a name of its own.
        let again: Vec<String> = bodies.iter().map(|b| format!("{b} (2)")).collect();
        assert_eq!(run(&mut s, "component.paste_from_design", json!({"component": holder}))["bodies"], json!(again));
        assert!(s.world_state().unwrap().body(&again[0]).unwrap().body.is_mesh());
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.features.len(), before);
    }
}
