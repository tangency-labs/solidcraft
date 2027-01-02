//! `solid.move`: with `copy: true` the original body stays where it was, a new body is
//! pushed at the transform, and an older design file (no `copy` key at all) still loads.
use super::*;
use solidcraft_derive::json;
use solidcraft_doc::CopyTurnLine;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap()
}

fn cube20(s: &mut Session, name: &str) {
    run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": name}));
}

fn volume(body: &solidcraft_doc::ModelBody) -> f64 {
    solidcraft_kernel::measure(&body.body).unwrap().volume
}

/// A box of 20 mm with its corner at `corner`, as a body of its own.
fn cube20_at(s: &mut Session, name: &str, corner: [i32; 3]) {
    run(s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": name, "corner": corner}));
}

/// The copy of `source`: the body that sits where the source landed after the move. Which
/// copy is which is read from the geometry, not from the order the bodies are listed in.
fn copy_of(s: &Session, source: &str, translate: Vec3) -> String {
    let state = s.model.state();
    let from = state.body(source).expect("the source body is in the model").mesh().bounds().min;
    let want = Vec3::new(from.x + translate.x, from.y + translate.y, from.z + translate.z);
    state
        .bodies
        .iter()
        .find(|b| b.name != source && b.mesh().bounds().min.dist(want) < 1e-6)
        .map(|b| b.name.clone())
        .expect("the move must have copied the body")
}

/// The name of the body a command made, as the command reported it.
fn created(reply: &Value) -> String {
    reply["created_bodies"].as_array().and_then(|a| a.first()).and_then(Value::as_str).expect("the command must report the body it made").to_string()
}

#[test]
fn a_body_copy_keeps_its_placed_position_in_another_component() {
    for rotated in [false, true] {
        for target in ["root", "Source", "Target"] {
            let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
            run(&mut s, "component.create", json!({"name": "Source", "grounded": false}));
            run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Cube"}));
            let mut placement = json!({"occurrence": "Source:1", "translate": [50, 10, 20]});
            if rotated {
                placement["axis"] = json!([0, 0, 1]);
                placement["angle"] = json!("90 deg");
            }
            run(&mut s, "occurrence.move", placement);
            run(&mut s, "component.activate", json!({"component": "root"}));
            if target == "Target" {
                run(&mut s, "component.create", json!({"name": "Target", "grounded": false}));
                run(&mut s, "occurrence.move", json!({"occurrence": "Target:1", "translate": [100, 30, -10], "axis": [0, 0, 1], "angle": "90 deg"}));
            } else {
                run(&mut s, "component.activate", json!({"component": target}));
            }
            let before = s.doc.clone();
            let owner = s.active_component;
            let original = s.world_state().unwrap().body("Cube").unwrap().body.exact_bounds().unwrap();
            let reply = run(&mut s, "solid.move", json!({"bodies": ["Cube"], "copy": true, "translate": [5, 0, 0]}));
            let copy = created(&reply);
            assert_eq!(s.doc.feature(reply["feature"].as_u64().unwrap()).unwrap().component, owner);
            let want_min = if rotated { Vec3::new(35.0, 10.0, 20.0) } else { Vec3::new(55.0, 10.0, 20.0) };
            let want_max = if rotated { Vec3::new(55.0, 20.0, 50.0) } else { Vec3::new(65.0, 30.0, 50.0) };
            for session in [&s, &Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())] {
                let state = session.world_state().unwrap();
                let bounds = state.body(&copy).unwrap().body.exact_bounds().unwrap();
                assert!(bounds.min.dist(want_min) < 1e-7 && bounds.max.dist(want_max) < 1e-7, "{rotated}, {target}: {bounds:?}");
                assert_eq!(state.body("Cube").unwrap().body.exact_bounds().unwrap(), original);
                assert!((volume(state.body(&copy).unwrap()) - 6000.0).abs() < 1e-6);
            }
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc, before);
            run(&mut s, "edit.redo", json!({}));
            assert!(s.world_state().unwrap().body(&copy).unwrap().body.exact_bounds().unwrap().min.dist(want_min) < 1e-7);
        }
    }
}

#[test]
fn copies_of_two_placements_of_one_body_keep_their_separate_positions() {
    let mut s = Session::default();
    let (_, first) = part_with_cube(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [50, 10, 20]}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let mut names = s.occurrence_bodies(&[first], true).unwrap();
    names.extend(s.occurrence_bodies(&[second], true).unwrap());
    let reply = run(&mut s, "solid.move", json!({"bodies": names, "translate": [5, 0, 0], "copy": true}));
    let copies = reply["created_bodies"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    let mut xs: Vec<_> =
        copies.iter().map(|name| s.world_state().unwrap().body(name.as_str().unwrap()).unwrap().body.exact_bounds().unwrap().min.x).collect();
    xs.sort_by(f64::total_cmp);
    assert_eq!(xs, [55.0, 155.0]);
}

#[test]
fn editing_a_copy_keeps_the_selected_placement_after_the_source_moves() {
    let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Session::default() };
    let (_, first) = part_with_cube(&mut s);
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let name = s.occurrence_bodies(&[second], true).unwrap().remove(0);
    let reply = run(&mut s, "solid.move", json!({"bodies": [name], "translate": [5, 0, 0], "copy": true}));
    let copy = created(&reply);
    // Return every occurrence to the identity: saved copy frames must survive even when
    // the command boundary no longer sees a placed component.
    run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [-100, 0, 0]}));
    run(&mut s, "selection.delete", json!({"occurrences": [second]}));
    assert!(s.doc.occurrences.iter().any(|o| o.id == first));
    assert!(!crate::frames::placed(&s));
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": reply["feature"], "command": "solid.move", "params": {"bodies": ["Peg"], "translate": [6, 0, 0], "copy": true}}),
    );
    let bounds = s.world_state().unwrap().body(&copy).unwrap().body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(106.0, 0.0, 0.0)) < 1e-7, "{bounds:?}");
}

#[test]
fn a_copy_keeps_a_transferred_bodys_effective_placement() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [50, 10, 20]}));
    run(&mut s, "component.move_bodies", json!({"component": "Part", "bodies": ["Cube"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [5, 0, 0], "copy": true}));
    let bounds = s.world_state().unwrap().body(&created(&reply)).unwrap().body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(5.0, 0.0, 0.0)) < 1e-7, "{bounds:?}");
}

#[test]
fn a_copy_from_root_into_a_turned_component_keeps_its_world_rotation() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Cube"}));
    run(&mut s, "component.create", json!({"name": "Target", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Target:1", "translate": [50, 10, 20], "axis": [0, 0, 1], "angle": "90 deg"}));
    let reply = run(
        &mut s,
        "solid.move",
        json!({"bodies": ["Cube"], "copy": true, "translate": [5, 0, 0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}),
    );
    let bounds = s.world_state().unwrap().body(&created(&reply)).unwrap().body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(-15.0, 0.0, 0.0)) < 1e-7 && bounds.max.dist(Vec3::new(5.0, 10.0, 30.0)) < 1e-7, "{bounds:?}");
}

#[test]
fn selecting_another_occurrence_when_editing_a_copy_captures_that_occurrence() {
    let mut s = Session::default();
    let (_, first) = part_with_cube(&mut s);
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Peg"], "copy": true, "translate": [5, 0, 0]}));
    let name = s.occurrence_bodies(&[second], true).unwrap().remove(0);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": reply["feature"], "command": "solid.move", "params": {"bodies": [name], "copy": true, "translate": [6, 0, 0]}}),
    );
    let bounds = s.world_state().unwrap().body(&created(&reply)).unwrap().body.exact_bounds().unwrap();
    assert!(bounds.min.dist(Vec3::new(106.0, 0.0, 0.0)) < 1e-7, "{bounds:?}");
    assert_eq!(world_min(&s, &[first]), Vec3::ZERO);
}

#[test]
fn saved_copy_placements_are_validated_and_missing_ones_keep_legacy_geometry() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [50, 10, 20]}));
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Peg"], "copy": true, "translate": [5, 0, 0]}));
    let id = reply["feature"].as_u64().unwrap();
    let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let feature = old["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
    feature.as_object_mut().unwrap().remove("copy_frames");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    assert_eq!(reopened.world_state().unwrap().body(&created(&reply)).unwrap().body.exact_bounds().unwrap().min, Vec3::new(5.0, 0.0, 0.0));
    run(
        &mut reopened,
        "timeline.redefine",
        json!({"feature": id, "command": "solid.move", "params": {"bodies": ["Peg"], "copy": true, "translate": [5, 0, 0]}}),
    );
    assert_eq!(reopened.world_state().unwrap().body(&created(&reply)).unwrap().body.exact_bounds().unwrap().min, Vec3::new(5.0, 0.0, 0.0));
    let mut scaled = solidcraft_doc::IDENTITY;
    scaled[0][0] = 2.0;
    for frames in [json!([solidcraft_doc::IDENTITY, solidcraft_doc::IDENTITY]), json!([scaled])] {
        let mut invalid = old.clone();
        let feature = invalid["features"].as_array_mut().unwrap().iter_mut().find(|f| f["id"] == id).unwrap();
        feature["copy_frames"] = frames;
        let reopened = Session::new(solidcraft_doc::Document::from_json(&invalid.to_string()).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_some());
    }
}

#[test]
fn copy_keeps_the_original_and_adds_a_transformed_body() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [30, 0, 0], "copy": true}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 2, "a copy move must add one body, not replace the original");

    let original = state.body("Cube").unwrap();
    let original_bounds = original.mesh().bounds();
    assert!(original_bounds.min.dist(Vec3::ZERO) < 1e-6, "the original body must stay at its own position: {original_bounds:?}");
    assert!(original_bounds.max.dist(Vec3::new(20.0, 20.0, 20.0)) < 1e-6, "{original_bounds:?}");

    let copy = state.bodies.iter().find(|b| b.name != "Cube").unwrap();
    let copy_bounds = copy.mesh().bounds();
    assert!(copy_bounds.min.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-6, "the copy must land at the translated position: {copy_bounds:?}");
    assert!(copy_bounds.max.dist(Vec3::new(50.0, 20.0, 20.0)) < 1e-6, "{copy_bounds:?}");

    let original_volume = volume(original);
    let copy_volume = volume(copy);
    assert!((original_volume - 8000.0).abs() < 1e-3, "original volume: {original_volume}");
    assert!((copy_volume - 8000.0).abs() < 1e-3, "copy volume: {copy_volume}");
    assert!((original_volume - copy_volume).abs() < 1e-6, "the copy must have the same mass properties as the source");

    let total: f64 = state.bodies.iter().map(volume).sum();
    assert!((total - 16000.0).abs() < 1e-3, "total volume across both bodies: {total}");
}

#[test]
fn without_copy_the_move_still_replaces_the_body_in_place() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [30, 0, 0]}));
    let state = s.model.state();
    assert_eq!(state.bodies.len(), 1, "a plain move must not create a second body");
    let moved = state.body("Cube").unwrap();
    let bounds = moved.mesh().bounds();
    assert!(bounds.min.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-6, "{bounds:?}");
}

#[test]
fn a_copied_body_keeps_the_appearance_of_the_body_it_came_from() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "appearance.assign", json!({"bodies": ["Cube"], "appearance": "ABS - Blue"}));
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [30, 0, 0], "copy": true}));
    let copy = created(&reply);
    let source = s.doc.appearances.bodies.get("Cube").expect("the source body keeps its look").clone();
    assert_eq!(s.doc.appearances.bodies.get(&copy), Some(&source), "the copy must keep the appearance of the body it came from");
}

/// Editing a copying Move from the History redefines it on a scratch session, where the old Move
/// is still in the timeline as a suppressed placeholder (#7741).
#[test]
fn a_copying_move_can_be_edited_from_the_history() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "appearance.assign", json!({"bodies": ["Cube"], "appearance": "ABS - Blue"}));
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [30, 0, 0], "copy": true}));
    let feature = reply["feature"].clone();
    let copy = created(&reply);
    let edit = json!({"feature": feature, "command": "solid.move", "params": {"bodies": ["Cube"], "translate": [40, 0, 0], "copy": true}});
    s.execute("timeline.redefine", &edit).expect("editing a copying move must keep copying");
    assert_eq!(s.model.state().bodies.len(), 2, "the edited move still makes one copy");
    assert_eq!(copy_of(&s, "Cube", Vec3::new(40.0, 0.0, 0.0)), copy, "the copy keeps its name and moves to the new place");
    let source = s.doc.appearances.bodies.get("Cube").expect("the source body keeps its look").clone();
    assert_eq!(s.doc.appearances.bodies.get(&copy), Some(&source), "the edited copy keeps the look of the body it came from");
}

#[test]
fn a_copied_body_keeps_the_material_of_the_body_it_came_from() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "material.assign", json!({"bodies": ["Cube"], "material": "Aluminum"}));
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [30, 0, 0], "copy": true}));
    let copy = created(&reply);
    let source = s.doc.materials.get("Cube").expect("the source body keeps its material").clone();
    assert_eq!(s.doc.resolved_body_material(&copy), Some(source.as_str()), "the copy must keep the material of the body it came from");
}

#[test]
fn each_copied_body_keeps_the_look_and_the_material_of_the_body_it_came_from() {
    let mut s = Session::default();
    cube20(&mut s, "Alpha");
    cube20_at(&mut s, "Beta", [50, 0, 0]);
    run(&mut s, "appearance.assign", json!({"bodies": ["Alpha"], "appearance": "ABS - Blue"}));
    run(&mut s, "appearance.assign", json!({"bodies": ["Beta"], "appearance": "ABS - Red"}));
    run(&mut s, "material.assign", json!({"bodies": ["Alpha"], "material": "Aluminum"}));
    run(&mut s, "material.assign", json!({"bodies": ["Beta"], "material": "Steel"}));

    // One move, two bodies: each copy keeps the look of the body it came from, not the look of
    // the body copied before it.
    run(&mut s, "solid.move", json!({"bodies": ["Beta", "Alpha"], "translate": [30, 0, 0], "copy": true}));
    assert_eq!(s.model.state().bodies.len(), 4, "two sources and their two copies");

    let translate = Vec3::new(30.0, 0.0, 0.0);
    let alpha = copy_of(&s, "Alpha", translate);
    let beta = copy_of(&s, "Beta", translate);
    assert_ne!(alpha, beta, "the two bodies must have two different copies");

    let alpha_look = s.doc.appearances.bodies.get("Alpha").expect("the source body keeps its look").name.clone();
    let beta_look = s.doc.appearances.bodies.get("Beta").expect("the source body keeps its look").name.clone();
    assert_ne!(alpha_look, beta_look, "the two bodies must have different looks for this to mean anything");
    assert_eq!(
        s.doc.appearances.bodies.get(&alpha).map(|l| l.name.clone()),
        Some(alpha_look.clone()),
        "the copy of Alpha must keep the look of Alpha"
    );
    assert_eq!(s.doc.appearances.bodies.get(&beta).map(|l| l.name.clone()), Some(beta_look.clone()), "the copy of Beta must keep the look of Beta");
    assert_eq!(s.doc.resolved_body_material(&alpha), Some("Aluminum"), "the copy of Alpha must keep the material of Alpha");
    assert_eq!(s.doc.resolved_body_material(&beta), Some("Steel"), "the copy of Beta must keep the material of Beta");
}

#[test]
fn an_older_design_with_no_copy_key_at_all_still_loads_and_moves_in_place() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "translate": [5, 0, 0]}));
    let saved = s.doc.to_json();
    assert!(!saved.contains("\"copy\""), "a move without the flag must serialize with no `copy` key, as an older file would read: {saved}");

    // Simulate a design saved before this feature existed: strip the key even if present, then
    // reopen through the same loader a real design file goes through.
    let mut old: Value = serde_json::from_str(&saved).unwrap();
    let features = old.get_mut("features").and_then(Value::as_array_mut).expect("features array");
    let mut touched = false;
    for f in features.iter_mut() {
        if f.get("type").and_then(Value::as_str) == Some("move")
            && let Some(obj) = f.as_object_mut()
        {
            obj.remove("copy");
            touched = true;
        }
    }
    assert!(touched, "the move feature must be present in the saved design");

    let migrated = solidcraft_doc::Document::from_json(&old.to_string()).unwrap();
    let reopened = Session::new(migrated);
    let state = reopened.model.state();
    assert_eq!(state.bodies.len(), 1, "a pre-copy design must still move the one body in place, never duplicate it");
    let moved = state.body("Cube").unwrap();
    assert!(moved.mesh().bounds().min.dist(Vec3::new(5.0, 0.0, 0.0)) < 1e-6);
}

/// A component `Part` holding a 20 mm cube at the origin, placed once at the root.
fn part_with_cube(s: &mut Session) -> (u64, u64) {
    let made = run(s, "component.create", json!({"name": "Part", "grounded": false}));
    cube20(s, "Peg");
    run(s, "component.activate", json!({"component": "root"}));
    (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap())
}

/// The component an occurrence is an instance of.
fn component_of(s: &Session, occurrence: u64) -> u64 {
    s.doc.occurrences.iter().find(|o| o.id == occurrence).expect("the occurrence exists").component
}

/// The lowest corner of the first body a placement shows, in the world.
fn world_min(s: &Session, path: &[u64]) -> Vec3 {
    let names = s.occurrence_bodies(path, true).unwrap();
    s.world_state().unwrap().body(&names[0]).unwrap().mesh().bounds().min
}

#[test]
fn copying_a_picked_component_makes_an_independent_component_at_the_moved_place() {
    let mut s = Session::default();
    let (part, occurrence) = part_with_cube(&mut s);
    let before = s.doc.clone();
    let source = world_min(&s, &[occurrence]);
    let reply = run(&mut s, "solid.move", json!({"bodies": [], "occurrences": [[occurrence]], "copy": true, "translate": [50, 0, 0]}));
    let copy = reply["occurrences"][0].as_u64().expect("the move reports the copy it made");
    let copied = component_of(&s, copy);
    assert_ne!(copied, part, "an independent copy of the component, not another instance of it");
    let name = &s.doc.components.iter().find(|c| c.id == copied).expect("the copy is a component").name;
    assert_eq!(name, "Part (2)", "named the way Paste New names its copies");
    assert!(world_min(&s, &[copy]).dist(Vec3::new(source.x + 50.0, source.y, source.z)) < 1e-6, "the copy lands at the moved place");
    assert!(world_min(&s, &[occurrence]).dist(source) < 1e-6, "the original component stays where it was");
    assert_eq!(s.occurrence_bodies(&[occurrence], true).unwrap().len(), 1, "the original keeps its body");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo removes the copy");
}

/// `Lid`, a 50 x 40 x 4 mm plate with a post under it, whose sketch projects the top of `Foot`,
/// a 30 x 20 x 8 mm block in another component. The lid is held by `parent` (0: the design); its
/// occurrence.
fn lid_on_a_projected_post(s: &mut Session, parent: u64) -> u64 {
    run(s, "component.create", json!({"name": "Foot", "parent": 0, "activate": true}));
    run(s, "solid.box", json!({"length": 30, "width": 20, "height": 8, "corner": [0, 0, 0], "body_name": "FootBody"}));
    run(s, "component.activate", json!({"component": 0}));
    let lid =
        run(s, "component.create", json!({"name": "Lid", "parent": parent, "activate": true, "grounded": false}))["occurrence"].as_u64().unwrap();
    run(s, "solid.box", json!({"length": 50, "width": 40, "height": 4, "corner": [-10, -10, 15], "body_name": "LidBody"}));
    run(s, "sketch.create", json!({"plane": "XY", "name": "PostSketch"}));
    run(s, "sketch.project", json!({"refs": [{"face": [15, 10, 8], "body": "FootBody"}]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "PostSketch", "distance": 17, "operation": "join", "targets": ["LidBody"], "name": "Post"}));
    run(s, "component.activate", json!({"component": 0}));
    lid
}

/// Volume, face count and lowest corner of the one body a placement shows, in the world.
fn shape_at(s: &Session, path: &[u64]) -> (f64, usize, Vec3) {
    let names = s.occurrence_bodies(path, true).unwrap();
    assert_eq!(names.len(), 1, "{names:?}");
    let m = solidcraft_kernel::measure(&s.world_state().unwrap().body(&names[0]).unwrap().body).unwrap();
    (m.volume, m.faces, m.bbox.min)
}

/// #42663: the move of a copied component is a step after the copy's features, as a plain Move of
/// it is. The copy's sketch projects the foot from where the original's does, so its post stays
/// under its lid. As its placement from the start, a move sideways left the post at the foot.
#[test]
fn a_copied_component_keeps_its_shape_when_its_sketch_projects_another_one() {
    let mut s = Session::default();
    let lid = lid_on_a_projected_post(&mut s, 0);
    let steps = |s: &Session| s.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::CapturePosition { .. })).count();
    let original = shape_at(&s, &[lid]);
    assert!((original.0 - 17_000.0).abs() < 1e-6, "{original:?}");
    let before = s.doc.clone();
    for (params, corner) in [
        (json!({"translate": [25, 0, 0]}), Vec3::new(15.0, -10.0, 0.0)),
        (json!({"translate": [0, 100, 0]}), Vec3::new(-10.0, 90.0, 0.0)),
        (json!({"translate": [0, 0, 40]}), Vec3::new(-10.0, -10.0, 40.0)),
        // A quarter turn takes the lid's -10..40 by -10..30 to -30..10 by -10..40.
        (json!({"translate": [60, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}), Vec3::new(30.0, -10.0, 0.0)),
    ] {
        let mut p = params.clone();
        p["occurrences"] = json!([[lid]]);
        p["copy"] = json!(true);
        let copy = run(&mut s, "solid.move", p)["occurrences"][0].as_u64().unwrap();
        let made = shape_at(&s, &[copy]);
        assert!((made.0 - original.0).abs() < 1e-6 && made.1 == original.1, "{params}: {made:?}, the original {original:?}");
        assert!(made.2.dist(corner) < 1e-6, "{params}: {made:?}");
        assert_eq!(shape_at(&s, &[lid]), original, "{params}");
        assert_eq!(steps(&s), 1, "{params}");
        assert!(s.uncaptured_moves().is_empty());
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        reopened.refresh();
        let again = shape_at(&reopened, &[copy]);
        assert!((again.0 - original.0).abs() < 1e-6 && again.2.dist(corner) < 1e-6, "{params}: {again:?}");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "one undo removes the copy and its move");
    }
    // In place there is no move to record.
    run(&mut s, "solid.move", json!({"occurrences": [[lid]], "copy": true, "translate": [0, 0, 0]}));
    assert_eq!(steps(&s), 0);
}

/// #42663: a copying move records its copies in one step, with the move as typed, and leaves a
/// move of another component that waits to be captured alone.
#[test]
fn a_copying_move_is_one_step_of_its_own_and_follows_its_parameter() {
    let mut s = Session::default();
    let lid = lid_on_a_projected_post(&mut s, 0);
    let other = run(&mut s, "component.create", json!({"name": "Other", "activate": true, "grounded": false}))["occurrence"].as_u64().unwrap();
    cube20_at(&mut s, "Cube", [0, 0, 200]);
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "parameters.add", json!({"name": "Gap", "expression": "25 mm"}));
    run(&mut s, "occurrence.move", json!({"occurrence": other, "translate": [0, 0, 7], "capture": false}));
    let original = shape_at(&s, &[lid]);
    let reply = run(&mut s, "solid.move", json!({"occurrences": [[lid], [other]], "copy": true, "translate": ["Gap", 0, 0]}));
    let copies: Vec<u64> = reply["occurrences"].as_array().unwrap().iter().map(|o| o.as_u64().unwrap()).collect();
    let steps: Vec<Vec<u64>> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::CapturePosition { moves, .. } => Some(moves.iter().map(|m| m.occurrence).collect()),
            _ => None,
        })
        .collect();
    assert_eq!(steps, std::slice::from_ref(&copies), "one step for both copies, after both are made");
    assert_eq!(s.uncaptured_moves().keys().copied().collect::<Vec<_>>(), [other], "the waiting move still waits");
    for gap in [25.0, 80.0] {
        run(&mut s, "parameters.change", json!({"name": "Gap", "expression": format!("{gap} mm")}));
        let made = shape_at(&s, &[copies[0]]);
        assert!((made.0 - original.0).abs() < 1e-6 && made.1 == original.1, "{gap}: {made:?}");
        assert!(made.2.dist(original.2 + Vec3::new(gap, 0.0, 0.0)) < 1e-6, "{gap}: {made:?}");
    }
}

/// #42663: a copy that a step moved can be copied again, by a move, by Paste New and with the
/// assembly that holds it: the new copy starts where the first one's features were built.
#[test]
fn a_moved_copy_can_be_copied_again_in_its_shape() {
    let mut s = Session::default();
    let lid = lid_on_a_projected_post(&mut s, 0);
    let original = shape_at(&s, &[lid]);
    let same = |s: &Session, path: &[u64], corner: Vec3| {
        let made = shape_at(s, path);
        assert!((made.0 - original.0).abs() < 1e-6 && made.1 == original.1, "{made:?}, the original {original:?}");
        assert!(made.2.dist(corner) < 1e-6, "{made:?}");
    };
    let copied = |s: &mut Session, path: &[u64], by: [i32; 3]| {
        run(s, "solid.move", json!({"occurrences": [path], "copy": true, "translate": by}))["occurrences"][0].as_u64().unwrap()
    };
    let first = copied(&mut s, &[lid], [25, 0, 0]);
    let second = copied(&mut s, &[first], [0, 100, 0]);
    let third = copied(&mut s, &[second], [0, 0, 60]);
    let copied_part = component_of(&s, first);
    let pasted = run(&mut s, "component.paste_new", json!({"component": copied_part, "translate": [0, 0, 5]}))["occurrence"].as_u64().unwrap();
    same(&s, &[first], Vec3::new(15.0, -10.0, 0.0));
    same(&s, &[second], Vec3::new(15.0, 90.0, 0.0));
    same(&s, &[third], Vec3::new(15.0, 90.0, 60.0));
    same(&s, &[pasted], Vec3::new(15.0, -10.0, 5.0));
    // Two of them in one move, and the part itself beside where it was built, also while a move
    // of it waits to be captured.
    let both = run(&mut s, "solid.move", json!({"occurrences": [[first], [second]], "copy": true, "translate": [0, 0, 200]}));
    let both: Vec<u64> = both["occurrences"].as_array().unwrap().iter().map(|o| o.as_u64().unwrap()).collect();
    same(&s, &[both[0]], Vec3::new(15.0, -10.0, 200.0));
    same(&s, &[both[1]], Vec3::new(15.0, 90.0, 200.0));
    let part = component_of(&s, lid);
    let beside = run(&mut s, "component.paste_new", json!({"component": part, "translate": [0, 30, 0]}));
    let step = beside["features"].as_array().unwrap().last().unwrap().as_u64().unwrap();
    assert!(matches!(s.doc.feature(step).unwrap().kind, FeatureKind::CapturePosition { .. }), "{beside}");
    same(&s, &[beside["occurrence"].as_u64().unwrap()], Vec3::new(-10.0, 20.0, 0.0));
    run(&mut s, "occurrence.move", json!({"occurrence": lid, "translate": [0, 70, 0], "capture": false}));
    let waiting = run(&mut s, "component.paste_new", json!({"component": part}))["occurrence"].as_u64().unwrap();
    same(&s, &[waiting], Vec3::new(-10.0, 60.0, 0.0));

    let mut s = Session::default();
    let asm = run(&mut s, "component.create", json!({"name": "Asm", "grounded": false}))["occurrence"].as_u64().unwrap();
    let holder = component_of(&s, asm);
    let lid = lid_on_a_projected_post(&mut s, holder);
    let inner = copied(&mut s, &[asm, lid], [25, 0, 0]);
    same(&s, &[asm, inner], Vec3::new(15.0, -10.0, 0.0));
    let twin = copied(&mut s, &[asm], [0, 80, 60]);
    let held: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == component_of(&s, twin)).map(|o| o.id).collect();
    assert_eq!(held.len(), 2);
    same(&s, &[twin, held[0]], Vec3::new(-10.0, 70.0, 60.0));
    same(&s, &[twin, held[1]], Vec3::new(15.0, 70.0, 60.0));
    // Copied once more, the copied assembly starts where the first one was built.
    let again = copied(&mut s, &[twin], [100, 0, 0]);
    let held: Vec<u64> = s.doc.occurrences.iter().filter(|o| o.parent == component_of(&s, again)).map(|o| o.id).collect();
    same(&s, &[again, held[0]], Vec3::new(90.0, 70.0, 60.0));
}

/// #42663: the step belongs to the component that holds the copy and moves it in that one's
/// frame: a turn of the assembly takes the copy along, and deleting the original, active while it
/// was copied, leaves the copy where it is.
#[test]
fn a_copys_move_belongs_to_the_component_that_holds_it() {
    let mut s = Session::default();
    let asm = run(&mut s, "component.create", json!({"name": "Asm", "grounded": false}))["occurrence"].as_u64().unwrap();
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": "Asm"}))["occurrence"].as_u64().unwrap();
    cube20(&mut s, "Peg");
    // `Inner` is still active.
    let reply = run(&mut s, "solid.move", json!({"occurrences": [[asm, inner]], "copy": true, "translate": [50, 0, 0]}));
    let copy = reply["occurrences"][0].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    assert!(world_min(&s, &[asm, copy]).dist(Vec3::new(50.0, 0.0, 0.0)) < 1e-6);
    run(&mut s, "occurrence.move", json!({"occurrence": asm, "axis": [0, 0, 1], "angle": "90 deg"}));
    // The copy's 50..70 by 0..20 becomes -20..0 by 50..70.
    assert!(world_min(&s, &[asm, copy]).dist(Vec3::new(-20.0, 50.0, 0.0)) < 1e-6, "{:?}", world_min(&s, &[asm, copy]));
    run(&mut s, "component.delete", json!({"component": "Inner"}));
    assert!(world_min(&s, &[asm, copy]).dist(Vec3::new(-20.0, 50.0, 0.0)) < 1e-6, "{:?}", world_min(&s, &[asm, copy]));
}

/// #42663: a move reads the bare 1 of `Gap + 1` as a millimetre, the timeline in the design's unit.
/// In an inch design the copy still stands where the same Move brings the original, and follows
/// `Gap`. A formula the unit can't be written into is kept as numbers (the last one).
#[test]
fn a_copy_in_an_inch_design_stands_where_the_move_put_it() {
    for (typed, at_one_inch, at_two_inches) in [
        ("Gap + 1", 26.4, 51.8),
        ("2 * Gap - 1", 49.8, 100.6),
        ("3 + 1", 4.0, 4.0),
        ("Gap + 1 in", 50.8, 76.2),
        ("2 * Gap", 50.8, 101.6),
        ("1", 1.0, 1.0),
        ("max(Gap, 2)", 25.4, 25.4),
    ] {
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units": "in"}));
        run(&mut s, "parameters.add", json!({"name": "Gap", "expression": "1 in"}));
        let part = run(&mut s, "component.create", json!({"name": "Part", "activate": true, "grounded": false}))["occurrence"].as_u64().unwrap();
        cube20(&mut s, "Peg");
        run(&mut s, "component.activate", json!({"component": 0}));
        let start = world_min(&s, &[part]).x;
        let reply = run(&mut s, "solid.move", json!({"occurrences": [[part]], "copy": true, "translate": [typed, 0, 0]}));
        let copy = reply["occurrences"][0].as_u64().unwrap();
        let assert_moved = |s: &Session, by: f64, when: &str| {
            let moved = world_min(s, &[copy]).x - start;
            assert!((moved - by).abs() < 1e-6, "{typed}, {when}: moved {moved} mm, not {by}");
        };
        assert_moved(&s, at_one_inch, "at once");
        run(&mut s, "occurrence.move", json!({"occurrence": part, "translate": [typed, 0, 0], "capture": false}));
        assert_moved(&s, world_min(&s, &[part]).x - start, "as a Move of the original");
        run(&mut s, "parameters.change", json!({"name": "Gap", "expression": "2 in"}));
        assert_moved(&s, at_two_inches, "Gap = 2 in");
    }
}

#[test]
fn a_copied_component_turns_with_the_move() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    let reply = run(
        &mut s,
        "solid.move",
        json!({"bodies": [], "occurrences": [[occurrence]], "copy": true, "translate": [0, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}),
    );
    let copy = reply["occurrences"][0].as_u64().unwrap();
    // A quarter turn about the origin takes the cube's x from 0..20 to -20..0 and y to 0..20.
    assert!(world_min(&s, &[copy]).dist(Vec3::new(-20.0, 0.0, 0.0)) < 1e-6, "the copy turns with the move");
    assert!(world_min(&s, &[occurrence]).dist(Vec3::ZERO) < 1e-6, "the original does not turn");
}

#[test]
fn bodies_and_a_component_copied_together_are_one_undo_step() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    cube20_at(&mut s, "Top", [0, 0, 50]);
    let before = s.doc.clone();
    let count = s.model.state().bodies.len();
    let reply = run(&mut s, "solid.move", json!({"bodies": ["Top"], "occurrences": [[occurrence]], "copy": true, "translate": [50, 0, 0]}));
    assert_eq!(reply["occurrences"].as_array().map(Vec::len), Some(1));
    assert!(reply.get("feature").is_some(), "the reply is a solid.move reply: the body feature's, with the copies alongside");
    assert_eq!(s.model.state().bodies.len(), count + 2, "a copy of the body and of the component");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo removes both copies");
}

/// A copying move of a component and of bodies in differently turned frames (a block in the root
/// and a screw inserted lying down) is one move: the component's copy turns with it, the bodies
/// split into one feature per frame as a move of them alone does (#9660), in one undo step.
#[test]
fn a_copied_component_and_bodies_in_differently_turned_frames_are_one_undo_step() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 10, "center": [0, 0, 5], "body_name": "Block"}));
    run(
        &mut s,
        "parts.insert",
        json!({"family": "socket_head_cap_screw", "size": "M3", "length": 12, "point": [0, 0, 10], "direction": [1, 0, 0], "name": "screw"}),
    );
    let before = s.doc.clone();
    let reply = run(
        &mut s,
        "solid.move",
        json!({"bodies": ["Block", "Body1"], "occurrences": [[occurrence]], "copy": true, "axis": [0, 0, 1], "angle": "90 deg"}),
    );
    assert_eq!(reply["features"].as_array().map(Vec::len), Some(2), "one Move feature per frame");
    let copy = reply["occurrences"][0].as_u64().expect("the move reports the copy it made");
    assert!(world_min(&s, &[copy]).dist(Vec3::new(-20.0, 0.0, 0.0)) < 1e-6, "the copy turns with the move");
    assert!(world_min(&s, &[occurrence]).dist(Vec3::ZERO) < 1e-6, "the original does not turn");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc, before, "one undo removes the copies of the component and of the bodies");
}

#[test]
fn a_component_picked_with_its_parent_is_copied_once_inside_the_parents_copy() {
    let mut s = Session::default();
    // `Outer` at the root holds `Inner`, which holds a 20 mm cube.
    let outer = run(&mut s, "component.create", json!({"name": "Outer", "grounded": false}))["occurrence"].as_u64().unwrap();
    let inner = run(&mut s, "component.create", json!({"name": "Inner", "parent": "Outer"}))["occurrence"].as_u64().unwrap();
    cube20(&mut s, "Peg");
    run(&mut s, "component.activate", json!({"component": "root"}));
    let counts = |s: &Session| (s.doc.components.len(), s.doc.occurrences.len(), s.model.state().bodies.len());
    assert_eq!(counts(&s), (2, 2, 1), "components, occurrences and bodies before the move");
    let before = s.doc.clone();
    let source = world_min(&s, &[outer, inner]);

    // Both are picked, Inner inside Outer: Inner comes with its parent's copy, so one copy is made.
    let reply = run(&mut s, "solid.move", json!({"bodies": [], "occurrences": [[outer], [outer, inner]], "copy": true, "translate": [50, 0, 0]}));
    assert_eq!(reply["occurrences"].as_array().map(Vec::len), Some(1), "one copy: Inner is copied inside Outer's copy");
    let copy = reply["occurrences"][0].as_u64().unwrap();
    assert_eq!(counts(&s), (4, 4, 2), "the copy of Outer and its own Inner, with the cube copied once");
    assert!(
        world_min(&s, &[copy]).dist(Vec3::new(source.x + 50.0, source.y, source.z)) < 1e-6,
        "the copied cube sits 50 mm along X from the original"
    );
    assert!(world_min(&s, &[outer, inner]).dist(source) < 1e-6, "the original cube stays where it was");

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(counts(&s), (2, 2, 1), "one undo puts back the two components, two occurrences and one body");
    assert_eq!(s.doc, before, "one undo removes the whole copy");
}

#[test]
fn a_copy_that_fails_part_way_changes_nothing() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    let before = s.doc.clone();
    let undo = s.undo.len();
    // The first component copies; the second names no occurrence, so the whole move is refused.
    let error = s.execute("solid.move", &json!({"bodies": [], "occurrences": [[occurrence], [999_999]], "copy": true, "translate": [50, 0, 0]}));
    assert!(error.is_err());
    assert_eq!(s.doc, before, "the first copy is rolled back with the rest");
    assert_eq!(s.undo.len(), undo, "a refused move leaves no undo step");
}

#[test]
fn components_move_only_as_copies() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    let before = s.doc.clone();
    let error = s.execute("solid.move", &json!({"bodies": [], "occurrences": [[occurrence]], "translate": [50, 0, 0]})).unwrap_err();
    assert!(error.to_string().contains("copy"), "{error}");
    assert_eq!(s.doc, before, "a refused move changes nothing");
}

#[test]
fn bodies_that_are_not_a_list_are_refused_with_components() {
    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    let before = s.doc.clone();
    let error = s.execute("solid.move", &json!({"bodies": "Peg", "occurrences": [[occurrence]], "copy": true, "translate": [50, 0, 0]})).unwrap_err();
    assert!(error.to_string().contains("bodies"), "{error}");
    assert_eq!(s.doc, before, "a refused move changes nothing");
}

/// Asserts that `body`'s world bounds are `min`..`max` within 1e-6 mm.
fn assert_bounds(s: &Session, body: &str, min: Vec3, max: Vec3) {
    let bounds = s.world_state().unwrap().body(body).unwrap().mesh().bounds();
    assert!(bounds.min.dist(min) < 1e-6 && bounds.max.dist(max) < 1e-6, "{body}: {bounds:?}, expected {min:?}..{max:?}");
}

/// A quarter turn about the box's own centre leaves it where it was, also after a save and reopen.
#[test]
fn explicit_origin_rotates_in_place_and_survives_reopen() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [100, 0, 0], "body_name": "B"}));
    run(&mut s, "solid.move", json!({"bodies": ["B"], "origin": ["105 mm", "5 mm", 0], "angle": "90 deg"}));
    for session in [&s, &Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())] {
        assert_bounds(session, "B", Vec3::new(100.0, 0.0, 0.0), Vec3::new(110.0, 10.0, 10.0));
    }
}

/// A rigid matrix, flat 3×4 or as 4×4 rows, transforms a copy and leaves the source; both survive a reopen.
#[test]
fn matrix_moves_a_copy_and_survives_reopen() {
    for matrix in [json!([0, -1, 0, 30, 1, 0, 0, 0, 0, 0, 1, 0]), json!([[0, -1, 0, 30], [1, 0, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])] {
        let mut s = Session::default();
        cube20(&mut s, "Cube");
        run(&mut s, "solid.move", json!({"bodies": ["Cube"], "matrix": matrix, "copy": true, "body_name": "Copy"}));
        for session in [&s, &Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap())] {
            assert_bounds(session, "Cube", Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
            assert_bounds(session, "Copy", Vec3::new(10.0, 0.0, 0.0), Vec3::new(30.0, 20.0, 20.0));
        }
    }
}

/// Malformed origins, axes and angles, non-rigid matrices (scale, mirror, shear, projective), a matrix
/// combined with another transform key, and a tolerance without a matrix are refused before the
/// design changes.
#[test]
fn invalid_move_transforms_are_refused_without_changing_the_design() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    let saved = s.doc.to_json();
    let rigid = json!([1, 0, 0, 30, 0, 1, 0, 0, 0, 0, 1, 0]);
    let mut cases = vec![
        json!({"origin": [1, 2]}),
        json!({"origin": [0, true, 0]}),
        json!({"origin": ["1e12 mm", 0, 0]}),
        json!({"axis": [0, 0, 0], "angle": 90}),
        json!({"axis": "no"}),
        json!({"angle": false}),
        json!({"copy": "true"}),
        json!({"copy": true, "_copy_frames": [solidcraft_doc::IDENTITY]}),
        json!({"matrix": [1, 2, 3]}),
        json!({"matrix": [2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}),
        json!({"matrix": [-1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}),
        json!({"matrix": [1, 0.1, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}),
        json!({"matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0.1, 1]}),
        json!({"matrix": rigid, "tolerance": 0.1}),
        json!({"tolerance": 0.001}),
    ];
    for (key, value) in [("translate", json!([1, 0, 0])), ("origin", json!([0, 0, 0])), ("axis", json!([0, 0, 1])), ("angle", json!("0 deg"))] {
        cases.push(json!({"matrix": rigid, key: null}));
        cases.push(json!({"matrix": rigid, key: value}));
    }
    for mut p in cases {
        p["bodies"] = json!(["Cube"]);
        assert!(s.execute("solid.move", &p).is_err(), "accepted {p}");
        assert_eq!(s.doc.to_json(), saved, "changed design after rejecting {p}");
    }
}

/// The axis and angle read back from a matrix rebuild the same rotation, near zero and near a half turn.
#[test]
fn matrix_axis_angle_preserves_small_and_half_turns() {
    use solidcraft_doc::{apply_point, rigid};
    for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(0.0, 1.0, -1.0), Vec3::new(-1.0, 2.0, -3.0)] {
        for angle in [0.0, 1e-12, 0.2, std::f64::consts::PI - 1e-8, std::f64::consts::PI, std::f64::consts::PI + 1e-8] {
            let matrix = rigid(Vec3::ZERO, Vec3::ZERO, axis, angle);
            let (a, theta) = super::super::component::matrix::axis_angle(&matrix);
            let restored = rigid(Vec3::ZERO, Vec3::ZERO, a, theta);
            for point in [Vec3::X, Vec3::Y, Vec3::Z] {
                assert!(apply_point(&matrix, point).dist(apply_point(&restored, point)) < 1e-10, "{axis:?}, {angle}");
            }
        }
    }
}

/// An origin given by a parameter follows that parameter, and the move undoes as one step.
#[test]
fn origin_remains_parametric_and_undoable() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "parameters.change", json!({"name": "pivot", "expression": "10 mm"}));
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "origin": ["pivot", 10, 0], "angle": "180 deg", "name": "Turn"}));
    assert_bounds(&s, "Cube", Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
    run(&mut s, "parameters.change", json!({"name": "pivot", "expression": "20 mm"}));
    assert_bounds(&s, "Cube", Vec3::new(20.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 20.0));
    run(&mut s, "edit.undo", json!({}));
    assert_bounds(&s, "Cube", Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
}

/// A matrix's translation column is millimetres whatever the design's units.
#[test]
fn matrix_translation_is_in_mm_even_in_an_inch_design() {
    let mut s = Session::default();
    cube20(&mut s, "Cube");
    run(&mut s, "document.units", json!({"units": "in"}));
    run(&mut s, "solid.move", json!({"bodies": ["Cube"], "matrix": [1,0,0,30, 0,1,0,0, 0,0,1,0]}));
    assert_bounds(&s, "Cube", Vec3::new(30.0, 0.0, 0.0), Vec3::new(50.0, 20.0, 20.0));
}

/// An origin or a matrix applies alike to component copies and to bodies split across placed frames,
/// each as one undo step.
#[test]
fn origins_and_matrices_preserve_component_copies_and_split_body_moves() {
    for transform in [json!({"origin": [110, 10, 0], "angle": "90 deg"}), json!({"matrix": [0,-1,0,120, 1,0,0,-100, 0,0,1,0]})] {
        let mut s = Session { param_check: crate::schema::ParamCheck::Strict, ..Default::default() };
        let (_, occurrence) = part_with_cube(&mut s);
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [100, 0, 0]}));
        cube20_at(&mut s, "Top", [0, 0, 50]);
        let before = s.doc.clone();
        let mut p = transform.clone();
        p["bodies"] = json!(["Top"]);
        p["occurrences"] = json!([[occurrence]]);
        p["copy"] = json!(true);
        let reply = run(&mut s, "solid.move", p);
        let copy = reply["occurrences"][0].as_u64().unwrap();
        assert!(world_min(&s, &[copy]).dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-6, "{transform}");
        assert_bounds(&s, reply["created_bodies"][0].as_str().unwrap(), Vec3::new(100.0, -100.0, 50.0), Vec3::new(120.0, -80.0, 70.0));
        assert_bounds(&s, "Peg", Vec3::new(100.0, 0.0, 0.0), Vec3::new(120.0, 20.0, 20.0));
        assert_bounds(&s, "Top", Vec3::new(0.0, 0.0, 50.0), Vec3::new(20.0, 20.0, 70.0));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "one undo restores all bodies and components");

        let mut p = transform.clone();
        p["bodies"] = json!(["Peg", "Top"]);
        let reply = run(&mut s, "solid.move", p);
        assert_eq!(reply["features"].as_array().map(Vec::len), Some(2), "one feature per placed frame: {transform}");
        assert_bounds(&s, "Peg", Vec3::new(100.0, 0.0, 0.0), Vec3::new(120.0, 20.0, 20.0));
        assert_bounds(&s, "Top", Vec3::new(100.0, -100.0, 50.0), Vec3::new(120.0, -80.0, 70.0));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "one undo restores both moved bodies");
    }
}

/// A move that makes a copy is called Copy/Move in the History and one that doesn't Move, each
/// numbered on its own. A given name is kept, and so is the name a step has when an edit makes it
/// a copy or not (#41276).
#[test]
fn a_move_that_copies_is_named_copy_move() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let mut step = |params: Value| {
        let reply = run(&mut s, "solid.move", params);
        let id = reply["feature"].as_u64().unwrap();
        (id, s.doc.feature(id).unwrap().name.clone())
    };
    let (copied, name) = step(json!({"bodies": ["Body1"], "translate": [20, 0, 0], "copy": true}));
    assert_eq!(name, "Copy/Move1");
    let (moved, name) = step(json!({"bodies": ["Body1"], "translate": [0, 5, 0]}));
    assert_eq!(name, "Move1");
    assert_eq!(step(json!({"bodies": ["Body1"], "translate": [0, 30, 0], "copy": true})).1, "Copy/Move2");
    assert_eq!(step(json!({"bodies": ["Body1"], "translate": [0, 5, 0], "copy": false})).1, "Move2");
    assert_eq!(step(json!({"bodies": ["Body1"], "translate": [0, 0, 30], "copy": true, "name": "Spare"})).1, "Spare");
    run(&mut s, "timeline.edit", json!({"feature": "Copy/Move1", "set": {"translate": [25, 0, 0]}}));
    let mut redefine = |name: &str, copy: bool| {
        let params = json!({"bodies": ["Body1"], "translate": [25, 0, 0], "copy": copy});
        run(&mut s, "timeline.redefine", json!({"feature": name, "command": "solid.move", "params": params}));
    };
    redefine("Copy/Move1", false);
    redefine("Move1", true);
    assert_eq!(s.doc.feature(copied).unwrap().name, "Copy/Move1");
    assert_eq!(s.doc.feature(moved).unwrap().name, "Move1");
}

/// The 40 × 30 × 10 mm box of #17974, `Body1`, with a 10° turn about its top right edge (along Y,
/// through x = 40, z = 10) as `Move1`, the edge kept as `about` when `about` is set, then a 20 mm
/// move along X as `Move2`.
fn box_turned_then_moved(about: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance": 10}));
    let mut turn = json!({"bodies": ["Body1"], "origin": [40, 0, 10], "axis": [0, 1, 0], "angle": "10 deg"});
    if about {
        turn["about"] = json!({"edge": [40, 15, 10], "body": "Body1"});
    }
    run(&mut s, "solid.move", turn);
    run(&mut s, "solid.move", json!({"bodies": ["Body1"], "translate": [20, 0, 0]}));
    s
}

/// `Body1`'s bounding box corners.
fn body1_box(s: &Session) -> (Vec3, Vec3) {
    let b = s.model.state().body("Body1").expect("Body1 is in the model").mesh().bounds();
    (b.min, b.max)
}

/// Whether two boxes have the same corners, coordinate by coordinate within 1e-6 mm.
fn same_box(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> bool {
    let coordinates = |(min, max): (Vec3, Vec3)| [min.x, min.y, min.z, max.x, max.y, max.z];
    coordinates(a).iter().zip(coordinates(b)).all(|(x, y)| (x - y).abs() < 1e-6)
}

/// `Move1`'s error and warning.
fn move1_notes(s: &Session) -> (Option<String>, Option<String>) {
    let id = s.doc.find_feature("Move1").expect("Move1 is in the timeline").id;
    let r = s.model.result(id).expect("Move1 was computed");
    (r.error.clone(), r.warning.clone())
}

#[test]
fn a_turn_about_a_picked_edge_follows_the_edge_when_a_move_is_dragged_before_it() {
    let turned_then_moved = body1_box(&box_turned_then_moved(true));
    // #17974's numbers for turn, then move: the box's lowest point stays above the XY plane.
    assert!((turned_then_moved.0.z - 0.15).abs() < 0.01, "{turned_then_moved:?}");
    let mut s = box_turned_then_moved(true);
    run(&mut s, "timeline.reorder", json!({"feature": "Move2", "position": 2}));
    // The edge moved with the box to x = 60 and the turn turns about it there: the same box as
    // turning first and moving after, not one that dips 3.3 mm below the XY plane.
    assert!(same_box(body1_box(&s), turned_then_moved), "{:?} vs {turned_then_moved:?}", body1_box(&s));
    assert_eq!(move1_notes(&s), (None, None));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(same_box(body1_box(&reopened), turned_then_moved), "{:?}", body1_box(&reopened));
}

#[test]
fn a_turn_saved_without_an_edge_still_turns_about_the_saved_line() {
    // As in designs made before #17974: the turn keeps turning about x = 40, so with the move
    // dragged before it the box dips below the XY plane, as the issue measured.
    let mut s = box_turned_then_moved(false);
    run(&mut s, "timeline.reorder", json!({"feature": "Move2", "position": 2}));
    assert!((body1_box(&s).0.z + 3.32).abs() < 0.01, "{:?}", body1_box(&s));
    assert!(!s.doc.to_json().contains("rotate_about"), "a move without `about` saves no `rotate_about`");
}

#[test]
fn a_turn_whose_edge_is_not_found_turns_about_the_saved_line_and_says_so() {
    let mut s = box_turned_then_moved(true);
    run(&mut s, "timeline.reorder", json!({"feature": "Move2", "position": 2}));
    // Point the kept reference at the box's flat top face, which has no axis to turn about.
    let saved = s.doc.to_json();
    assert!(saved.contains("rotate_about"), "the move keeps the picked edge");
    let mut doc: Value = serde_json::from_str(&saved).unwrap();
    fn retarget(v: &mut Value) {
        match v {
            Value::Object(o) => {
                if o.contains_key("rotate_about") {
                    o.insert("rotate_about".into(), json!({"type": "face", "at": [50, 15, 10]}));
                }
                o.values_mut().for_each(retarget);
            }
            Value::Array(a) => a.iter_mut().for_each(retarget),
            _ => {}
        }
    }
    retarget(&mut doc);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    let (error, warning) = move1_notes(&reopened);
    assert_eq!(error, None);
    let warning = warning.expect("the move says its edge was not found");
    assert!(warning.contains("the edge this turn was picked on was not found"), "{warning}");
    // It turns about the saved line instead, as a move without the edge does.
    assert!((body1_box(&reopened).0.z + 3.32).abs() < 0.01, "{:?}", body1_box(&reopened));
}

#[test]
fn a_move_about_an_edge_needs_an_axis_and_an_angle() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Body1"}));
    let about = json!({"edge": [40, 15, 10], "body": "Body1"});
    let e = s.execute("solid.move", &json!({"bodies": ["Body1"], "about": about})).unwrap_err().to_string();
    assert!(e.contains("needs `axis` and `angle`"), "{e}");
    let e = s
        .execute("solid.move", &json!({"bodies": ["Body1"], "axis": [0, 1, 0], "angle": "10 deg", "about": {"edge": [500, 0, 0]}}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("no edge"), "{e}");
}

#[test]
fn a_turn_about_an_edge_of_a_body_in_a_turned_component_is_taken() {
    // A 40 × 30 × 10 mm block in a component turned a quarter about Z and moved 100 mm along X,
    // turned 10° about a top edge of the block as the world shows it (along X), with the world
    // line the dialog would send. The move is taken and keeps the edge. With a box of the root
    // moved too, the move is split into one Move per frame.
    for with_root_box in [false, true] {
        let mut s = Session::default();
        if with_root_box {
            run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-50, 0, 0], "body_name": "Root box"}));
        }
        run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "occurrence.move", json!({"occurrence": "Part:1", "translate": [100, 0, 0], "axis": [0, 0, 1], "angle": "90 deg"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let before = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
        assert!(((before.max.x - before.min.x) - 30.0).abs() < 1e-6, "the block lies along Y in the world: {before:?}");
        let (x, y, z) = ((before.min.x + before.max.x) / 2.0, before.max.y, before.max.z);
        let bodies = if with_root_box { json!(["Block", "Root box"]) } else { json!(["Block"]) };
        let turn = json!({"bodies": bodies, "origin": [before.min.x, y, z], "axis": [1, 0, 0], "angle": "10 deg",
            "about": {"edge": [x, y, z], "body": "Block"}});
        let reply = run(&mut s, "solid.move", turn);
        let id = reply["feature"].as_u64().unwrap();
        let r = s.model.result(id).unwrap();
        assert_eq!((r.error.clone(), r.warning.clone()), (None, None), "{with_root_box}");
        assert!(s.doc.to_json().contains("rotate_about"), "{with_root_box}: the move keeps the picked edge");
        // Turned 10° about a top edge, the block's top is no longer level.
        let after = s.world_state().unwrap().body("Block").unwrap().body.exact_bounds().unwrap();
        assert!(after.max.z > 11.0 || after.min.z < -1.0, "{with_root_box}: {after:?}");
    }
}

#[test]
fn filleted_spline_extrusion_moved_far_from_origin_still_measures() {
    // Regression for #29322: a small extruded closed fit-point spline with a closed-form
    // plane-and-wall round moved >= 9000 mm (with or without rotation) must still recertify
    // and measure identically to the unmoved body.
    let cases = [
        json!({"bodies": ["Part"], "translate": [9000.0, 0.0, 0.0]}),
        json!({"bodies": ["Part"], "translate": [10000.0, 0.0, 0.0]}),
        json!({"bodies": ["Part"], "translate": [-10000.0, 0.0, 0.0]}),
        json!({"bodies": ["Part"], "translate": [0.0, 10000.0, 0.0]}),
        json!({"bodies": ["Part"], "translate": [10000.0, -5000.0, 3000.0], "axis": [1, 2, 3], "angle": "37 deg"}),
    ];
    let mut base_vol = None;
    let mut base_area = None;
    for move_params in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "Outline", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({
                "periodic": true,
                "points": [[2.0, 0.0], [1.51, 1.14], [0.0, 1.35], [-1.51, 1.14], [-2.0, 0.0], [-1.31, -0.986], [0.0, -1.65], [1.31, -0.986]]
            }),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Outline", "distance": 2.0, "operation": "new", "body_name": "Part"}));
        run(&mut s, "solid.fillet", json!({"edges": [[0.0, -1.65, 2.0]], "radius": 0.17}));
        if base_vol.is_none() {
            let m = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap();
            assert_eq!((m.faces, m.edges), (4, 5));
            base_vol = Some(m.volume);
            base_area = Some(m.area);
        }
        run(&mut s, "solid.move", move_params.clone());
        let moved = solidcraft_kernel::measure(&s.model.state().body("Part").unwrap().body)
            .unwrap_or_else(|e| panic!("moved body should measure for {move_params}: {e}"));
        assert_eq!((moved.faces, moved.edges), (4, 5), "{move_params}");
        let bv = base_vol.unwrap();
        let ba = base_area.unwrap();
        assert!((moved.volume - bv).abs() < 1e-5, "{move_params}: volume {} != {bv}", moved.volume);
        assert!((moved.area - ba).abs() < 1e-5, "{move_params}: area {} != {ba}", moved.area);
    }
}

/// A move of a part in a component turned 90 degrees about Z, welded to a block in the root, takes
/// the block along, both by the world vector given (#24180): the move is split by frame once, not
/// mapped into the part's frame first and then split again. One body named without a list, which
/// `bodies` also takes, moves the same way, welded or not.
#[test]
fn a_part_in_a_turned_component_welded_to_a_root_part_moves_with_it_by_the_world_vector() {
    for (welded, listed) in [(true, true), (true, false), (false, false)] {
        let mut s = Session::default();
        let (_, occurrence) = part_with_cube(&mut s);
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}));
        cube20_at(&mut s, "Block", [0, 0, -20]);
        let peg = s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone();
        let pick = |body: &str| solidcraft_doc::weld::WeldPick {
            point: None,
            edge: None,
            face: Some([0.0, 0.0, 0.0]),
            body: Some(body.into()),
            index: Some(0),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut settings = solidcraft_doc::weld::WeldSettings::default();
        settings.picks.insert("line".into(), vec![pick(&peg), pick("Block")]);
        if welded {
            s.doc_mut().welds.push(solidcraft_doc::weld::WeldRecord {
                id: 900,
                tests: Vec::new(),
                number: 1,
                label: None,
                settings,
                symbol: None,
                symbol_place: None,
                suppressed: false,
                symbol_deleted: false,
                review: None,
            });
        }
        let bodies = if listed { json!([peg.clone()]) } else { json!(peg.clone()) };
        let min = |s: &Session, name: &str| s.world_state().unwrap().body(name).unwrap().mesh().bounds().min;
        let (peg_was, block_was) = (min(&s, &peg), min(&s, "Block"));
        let reply = run(&mut s, "solid.move", json!({"bodies": bodies, "translate": [10, 0, 0]}));
        let case = format!("welded {welded}, listed {listed}");
        assert_eq!(reply["note"].as_str().is_some_and(|n| n.contains("`Block`")), welded, "{case}: {reply}");
        let ten = Vec3::new(10.0, 0.0, 0.0);
        assert!(min(&s, &peg).dist(peg_was + ten) < 1e-6, "{case}, the part: {:?} from {peg_was:?}", min(&s, &peg));
        let block = if welded { block_was + ten } else { block_was };
        assert!(min(&s, "Block").dist(block) < 1e-6, "{case}, the block: {:?} from {block_was:?}", min(&s, "Block"));
    }
}

/// A welded part named through its feature (`body_features`) takes its partner along, as one
/// named in `bodies` does (#24180): for Move and for Align, which also refuses a target on the
/// partner. In a turned component, where one feature can't move both frames, the move is refused
/// rather than leaving the partner behind.
#[test]
fn a_welded_part_named_through_its_feature_takes_its_partner_along() {
    let weld = |s: &mut Session, a: &str, b: &str| {
        let pick = |body: &str| solidcraft_doc::weld::WeldPick {
            point: None,
            edge: None,
            face: Some([0.0, 0.0, 0.0]),
            body: Some(body.into()),
            index: Some(0),
            name: None,
            from_edges: None,
            source: None,
        };
        let mut settings = solidcraft_doc::weld::WeldSettings::default();
        settings.picks.insert("line".into(), vec![pick(a), pick(b)]);
        s.doc_mut().welds.push(solidcraft_doc::weld::WeldRecord {
            id: 900,
            tests: Vec::new(),
            number: 1,
            label: None,
            settings,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
            review: None,
        });
    };
    let min = |s: &Session, name: &str| s.world_state().unwrap().body(name).unwrap().mesh().bounds().min;
    for (cmd, params) in [("solid.move", json!({"translate": [0, 50, 0]})), ("solid.align", json!({"from": [0, 0, 20], "to": [0, 50, 20]}))] {
        let mut s = Session::default();
        let feature = run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "Peg"}))["feature"].clone();
        cube20_at(&mut s, "Block", [20, 0, 0]);
        weld(&mut s, "Peg", "Block");
        let (peg_was, block_was) = (min(&s, "Peg"), min(&s, "Block"));
        let mut p = params.clone();
        p["body_features"] = json!([feature]);
        if cmd == "solid.align" {
            let mut onto_partner = p.clone();
            onto_partner["to"] = json!([30, 10, 20]);
            let error = s.execute(cmd, &onto_partner).unwrap_err().to_string();
            assert!(error.contains("Block"), "{error}");
        }
        let reply = run(&mut s, cmd, p);
        assert!(reply["note"].as_str().is_some_and(|n| n.contains("`Block`")), "{cmd}: {reply}");
        let by = Vec3::new(0.0, 50.0, 0.0);
        assert!(min(&s, "Peg").dist(peg_was + by) < 1e-6, "{cmd}: {:?}", min(&s, "Peg"));
        assert!(min(&s, "Block").dist(block_was + by) < 1e-6, "{cmd}: {:?}", min(&s, "Block"));
    }

    let mut s = Session::default();
    let (_, occurrence) = part_with_cube(&mut s);
    run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}));
    cube20_at(&mut s, "Block", [0, 0, -20]);
    let peg = s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone();
    weld(&mut s, &peg, "Block");
    let feature = s.doc.features.iter().find(|f| f.component != 0).map(|f| f.id).unwrap();
    let before = s.doc.clone();
    let error = s.execute("solid.move", &json!({"body_features": [feature], "translate": [10, 0, 0]})).unwrap_err().to_string();
    assert!(error.contains("frame"), "{error}");
    assert_eq!(s.doc, before, "a refused move changes nothing");
}

/// A copy of a part in a turned component goes by the world vector given, also with the part
/// named without a list.
#[test]
fn a_copy_of_a_part_in_a_turned_component_named_without_a_list_goes_by_the_world_vector() {
    for listed in [true, false] {
        let mut s = Session::default();
        let (_, occurrence) = part_with_cube(&mut s);
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "axis": [0, 0, 1], "angle": "90 deg"}));
        let peg = s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone();
        let bodies = if listed { json!([peg.clone()]) } else { json!(peg.clone()) };
        let min = |s: &Session, name: &str| s.world_state().unwrap().body(name).unwrap().mesh().bounds().min;
        let was = min(&s, &peg);
        let reply = run(&mut s, "solid.move", json!({"bodies": bodies, "translate": [100, 0, 0], "copy": true}));
        let copy = created(&reply);
        assert!(min(&s, &copy).dist(was + Vec3::new(100.0, 0.0, 0.0)) < 1e-6, "listed {listed}: {:?} from {was:?}", min(&s, &copy));
    }
}

/// The x extent of a body's exact box.
fn x_extent(s: &Session, body: &str) -> [f64; 2] {
    let b = s.model.state().body(body).expect("the body is in the model").body.exact_bounds().unwrap();
    [b.min.x, b.max.x]
}

fn assert_x(s: &Session, body: &str, want: [f64; 2]) {
    let got = x_extent(s, body);
    assert!((got[0] - want[0]).abs() < 1e-6 && (got[1] - want[1]).abs() < 1e-6, "{body}: {got:?}, not {want:?}");
}

/// A 40 x 20 x 10 box moved 250 along X, then copied with a half turn about the line along Z
/// through `origin` and a move of -100. Returns the first move's id and the copy's name.
fn turned_copy(s: &mut Session, origin: [&str; 3], follow: bool) -> (u64, String) {
    run(s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "A"}));
    let first = run(s, "solid.move", json!({"bodies": ["A"], "translate": [250, 0, 0]}))["feature"].as_u64().unwrap();
    let p = json!({"bodies": ["A"], "copy": true, "origin": origin, "axis": [0, 0, 1], "angle": "180 deg",
        "translate": ["-100 mm", "0 mm", "0 mm"], "follow_bodies": follow});
    let copy = created(&run(s, "solid.move", p));
    (first, copy)
}

fn move_to(s: &mut Session, feature: u64, x: &str) {
    run(s, "timeline.edit", json!({"feature": feature, "set": {"translate": [x, "0 mm", "0 mm"]}}));
}

/// #36706: the box stands at x 250..290, centre (270, 10, 5). A half turn about that centre keeps
/// the extent and -100 puts the copy at 150..190. With the box moved to 280..320 the centre is
/// (300, 10, 5), so the copy is at 180..220. A turn left at (270, 10) would give
/// 540 - [280, 320] - 100 = 120..160.
#[test]
fn a_turn_about_the_bodies_centre_follows_them() {
    let mut s = Session::default();
    let (first, copy) = turned_copy(&mut s, ["270 mm", "10 mm", "5 mm"], true);
    assert_x(&s, &copy, [150.0, 190.0]);
    move_to(&mut s, first, "280 mm");
    assert_x(&s, "A", [280.0, 320.0]);
    assert_x(&s, &copy, [180.0, 220.0]);

    // A turn point given by an edit stays where it is given: about (300, 10) the copy stays at
    // 180..220, and after the box goes back to 250..290 it is at 600 - [250, 290] - 100.
    let turn = s.doc.features.last().unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": turn, "set": {"origin": ["300 mm", "10 mm", "5 mm"]}}));
    move_to(&mut s, first, "250 mm");
    assert_x(&s, &copy, [210.0, 250.0]);
}

/// A point off the centre keeps its place from it: (250, 0) is 20 and 10 short of (270, 10).
/// 500 - [250, 290] - 100 = 110..150, then about (280, 0): 560 - [280, 320] - 100 = 140..180.
/// Without `follow_bodies` the point stays: 500 - [280, 320] - 100 = 80..120.
#[test]
fn an_origin_follows_the_bodies_only_when_asked() {
    for (follow, after) in [(true, [140.0, 180.0]), (false, [80.0, 120.0])] {
        let mut s = Session::default();
        let (first, copy) = turned_copy(&mut s, ["250 mm", "0 mm", "0 mm"], follow);
        assert_x(&s, &copy, [110.0, 150.0]);
        move_to(&mut s, first, "280 mm");
        assert_x(&s, &copy, after);
    }
    let mut s = Session::default();
    cube20(&mut s, "A");
    assert!(s.execute("solid.move", &json!({"bodies": ["A"], "angle": "90 deg", "follow_bodies": true})).is_err());
}

/// 0.69.0 saved this turned copy with its point as plain numbers, (270, 10, 5). It opens with the
/// copy at 150..190 and, the point staying there, the box moved to 280..320 gives 120..160, as
/// 0.69.0 builds it.
#[test]
fn a_turned_copy_saved_by_0_69_0_keeps_its_turn_point() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/move-copy-turned-about-centre-0.69.0.sc");
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    let first = s.doc.features.iter().find(|f| f.name == "Move 1").expect("the first move").id;
    let copy = s.model.state().bodies.iter().find(|b| b.name != "A").expect("the copy").name.clone();
    assert_x(&s, &copy, [150.0, 190.0]);
    move_to(&mut s, first, "280 mm");
    assert_x(&s, "A", [280.0, 320.0]);
    assert_x(&s, &copy, [120.0, 160.0]);
}

/// A turn about an edge made without an `origin` turns about where the edge was once the feature
/// that made it is suppressed, as its warning says, not about the design's origin.
#[test]
fn a_turn_given_no_origin_stays_about_where_its_lost_edge_was() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [4, 4, 40], "body_name": "Nub"}));
    let post = run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 6, "corner": [25, 5, 10], "body_name": "Post"}));
    run(&mut s, "solid.move", json!({"bodies": ["Nub"], "about": {"edge": [25, 5, 13]}, "axis": [0, 0, 1], "angle": "90 deg"}));
    let nub = |s: &Session| {
        let b = s.model.state().body("Nub").expect("Nub is in the model").mesh().bounds();
        (b.min, b.max)
    };
    let turned = nub(&s);
    assert!(same_box(turned, (Vec3::new(23.0, -16.0, 40.0), Vec3::new(26.0, -13.0, 43.0))), "{turned:?}");
    run(&mut s, "timeline.suppress", json!({"feature": post["feature"]}));
    assert!(same_box(nub(&s), turned), "{:?} vs {turned:?}", nub(&s));
    let warning = move1_notes(&s).1.expect("the move says its edge was not found");
    assert!(warning.contains("the edge this turn was picked on was not found"), "{warning}");
}

/// `Block`, 10 x 6 x 4 mm at the origin of `Part`, which is placed there and, a second time, 100 mm
/// along X; and `Post`, 4 x 4 x 10 mm in the root, with a corner edge along Z at (50, 0). The root
/// is active. Gives the two placements and the names the block has at them.
fn block_twice_beside_a_post() -> (Session, [u64; 2], [String; 2]) {
    let mut s = Session::default();
    let first = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let second = run(&mut s, "occurrence.copy", json!({"component": "Part", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    run(
        &mut s,
        "solid.box",
        json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"}),
    );
    let name = |o: u64| s.occurrence_bodies(&[o], true).unwrap().remove(0);
    let names = [name(first), name(second)];
    (s, [first, second], names)
}

/// Copies `body`, turned by `angle` about the edge along Z through (`x`, `y`) of the body `of`.
/// Gives the copy's name.
fn copy_about_edge(s: &mut Session, body: &str, of: &str, [x, y]: [i32; 2], angle: &str) -> String {
    let about = json!({"edge": [x, y, 2], "body": of});
    let p = json!({"bodies": [body], "origin": [x, y, 0], "axis": [0, 0, 1], "angle": angle, "about": about, "copy": true});
    created(&run(s, "solid.move", p))
}

/// Checks the world box of `copy`, `[x, y, z]` from and to, as the design stands and opened again.
fn assert_copy_at(s: &Session, copy: &str, [x, y, z]: [[f64; 2]; 3], when: &str) {
    let want = (Vec3::new(x[0], y[0], z[0]), Vec3::new(x[1], y[1], z[1]));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for (s, how) in [(s, "as it stands"), (&reopened, "opened again")] {
        let b = s.world_state().unwrap().body(copy).unwrap().body.exact_bounds().unwrap();
        assert!(same_box((b.min, b.max), want), "{when}, {how}: {b:?}, not {want:?}");
    }
}

fn shift(s: &mut Session, occurrence: u64, by: [i32; 3]) {
    run(s, "occurrence.move", json!({"occurrence": occurrence, "translate": by}));
}

/// Half a turn about (50, 0) takes x to 100 - x and y to -y: the block at the second placement, x
/// 100 to 110, goes to -10 to 0, and the one at the first, x 0 to 10, to 90 to 100 (#45276).
#[test]
fn a_copy_turned_about_another_bodys_edge_goes_by_the_placement_it_was_picked_at() {
    for (picked, x) in [(1, [-10.0, 0.0]), (0, [90.0, 100.0])] {
        let (mut s, placements, names) = block_twice_beside_a_post();
        let copy = copy_about_edge(&mut s, &names[picked], "Post", [50, 0], "180 deg");
        let at = [x, [-6.0, 0.0], [0.0, 4.0]];
        assert_copy_at(&s, &copy, at, "made");
        // The copy is of the block where it stood: neither placement takes it along.
        shift(&mut s, placements[picked], [10, 0, 0]);
        assert_copy_at(&s, &copy, at, "the copied placement moved");
        shift(&mut s, placements[1 - picked], [0, 25, 0]);
        assert_copy_at(&s, &copy, at, "both placements moved");
        // The post 5 mm further along X takes the turn with it: x goes to 110 - x.
        let post = s.doc.find_feature("Post box").unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [55, 0, 0]}}));
        assert_copy_at(&s, &copy, [x.map(|x| x + 10.0), at[1], at[2]], "the post moved");
    }
}

#[test]
fn a_copy_turned_about_an_edge_of_its_own_part_goes_by_the_placement_it_was_picked_at() {
    // About its own edge at (110, 0), x goes to 220 - x: 110 to 120. Its part moves later, with the
    // edge, and the copy stays.
    let (mut s, [first, second], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[1], &names[1], [110, 0], "180 deg");
    let at = [[110.0, 120.0], [-6.0, 0.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "about its own edge");
    shift(&mut s, second, [10, 0, 0]);
    assert_copy_at(&s, &copy, at, "its part moved");
    shift(&mut s, first, [0, 25, 0]);
    assert_copy_at(&s, &copy, at, "the other placement moved");
}

#[test]
fn a_copy_turned_about_an_edge_is_right_for_a_turned_placement_and_in_another_component() {
    // The second placement turned half round about X: x 100 to 110, y -6 to 0, z -4 to 0. A quarter
    // about (50, 0): x becomes 50 - y and y becomes x - 50.
    let (mut s, [_, second], _) = block_twice_beside_a_post();
    run(&mut s, "occurrence.move", json!({"occurrence": second, "axis": [1, 0, 0], "angle": "180 deg"}));
    let name = s.occurrence_bodies(&[second], true).unwrap().remove(0);
    let copy = copy_about_edge(&mut s, &name, "Post", [50, 0], "90 deg");
    assert_copy_at(&s, &copy, [[50.0, 56.0], [50.0, 60.0], [-4.0, 0.0]], "a placement turned over");

    // Made in a component 30 mm along Y, about the edge of a post there, at (50, 30) in the world:
    // x goes to 100 - x and y to 60 - y. The copy is that component's, and goes with it.
    let (mut s, _, [_, name]) = block_twice_beside_a_post();
    let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Pole", "operation": "new"}));
    shift(&mut s, stand, [0, 30, 0]);
    let copy = copy_about_edge(&mut s, &name, "Pole", [50, 30], "180 deg");
    assert_copy_at(&s, &copy, [[-10.0, 0.0], [54.0, 60.0], [0.0, 4.0]], "made in another component");
    shift(&mut s, stand, [0, 10, 0]);
    assert_copy_at(&s, &copy, [[-10.0, 0.0], [64.0, 70.0], [0.0, 4.0]], "that component moved");
}

/// The copy stays about its line when the copied part and the edge move together.
#[test]
fn a_copy_turned_about_an_edge_stays_when_an_assembly_or_its_own_component_moves() {
    // Block and post are two parts of one assembly, which moves 10 mm: nothing changes between
    // them. The copy is the root's, at x 100 - (0 to 10).
    let mut s = Session::default();
    let assembly = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "parent": "Assembly"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.create", json!({"name": "Stake", "grounded": false, "parent": "Assembly"}));
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    let at = [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "made in the root");
    shift(&mut s, assembly, [10, 0, 0]);
    assert_copy_at(&s, &copy, at, "the assembly moved");

    // Made in another component about the root's post: the copy goes with that component when it moves.
    let (mut s, _, names) = block_twice_beside_a_post();
    let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]], "made in a component");
    shift(&mut s, stand, [0, 10, 0]);
    assert_copy_at(&s, &copy, [[90.0, 100.0], [4.0, 10.0], [0.0, 4.0]], "that component moved");
}

#[test]
fn a_copy_turned_about_an_edge_is_right_where_placements_are_easily_mixed_up() {
    // The block's own edge at the second placement, with another component active.
    let (mut s, _, [_, name]) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    let copy = copy_about_edge(&mut s, &name, &name, [110, 0], "180 deg");
    assert_copy_at(&s, &copy, [[110.0, 120.0], [-6.0, 0.0], [0.0, 4.0]], "its own edge, seen from a component");

    // Made in the second placement of a component, 30 mm along Y: there it is at x 90 to 100, y -6
    // to 0, so at the first placement it is 30 mm lower.
    let (mut s, _, names) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-36.0, -30.0], [0.0, 4.0]], "made in a second placement");

    // A second placement on top of the first, which is dragged away after the block was copied
    // about its own edge: x 0 to 10 about x = 10.
    let (mut s, [first, second], names) = block_twice_beside_a_post();
    shift(&mut s, second, [-100, 0, 0]);
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    let at = [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "two placements in one place");
    shift(&mut s, first, [50, 0, 0]);
    assert_copy_at(&s, &copy, at, "the copied one dragged away");
}

/// The edge is edited after the copied part has moved, or seen from another placement than the one
/// the copy was made in.
#[test]
fn a_copy_turned_about_an_edge_follows_an_edit_of_it_after_its_part_has_moved() {
    // One placement only: the block's own edge x = 10 is at 20 once the part has moved, and at 14
    // with the block 4 mm long. The copy is of the block where it stood: x 4 to 8.
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Block", [10, 0], "180 deg");
    shift(&mut s, part, [10, 0, 0]);
    assert_copy_at(&s, &copy, [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]], "the part moved");
    let block = s.doc.find_feature("Block box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 4}}));
    assert_copy_at(&s, &copy, [[4.0, 8.0], [-6.0, 0.0], [0.0, 4.0]], "then the block was made shorter");

    // Made in a component's second placement, 30 mm along Y, about the root's post, which goes 5 mm
    // along X: the copy goes 10 mm along X, and stays 30 mm lower at the first placement.
    let (mut s, _, names) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [55, 0, 0]}}));
    assert_copy_at(&s, &copy, [[100.0, 110.0], [-36.0, -30.0], [0.0, 4.0]], "made in a second placement, the post moved");

    // Made in a component placed once, the post goes so far that the block's other placement is
    // nearer to the saved line: the copy is still of the first one, x 210 - (0 to 10).
    let (mut s, _, names) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [105, 0, 0]}}));
    assert_copy_at(&s, &copy, [[200.0, 210.0], [-6.0, 0.0], [0.0, 4.0]], "the post moved far");

    // The root's block, about the component's own pole at its second placement, 30 mm along Y: there
    // the copy is at y 54 to 60, so 24 to 30 at the first. The pole goes 5 mm along X.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    let pole = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Pole", "operation": "new", "name": "Pole box"});
    run(&mut s, "solid.box", pole);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    let pole = s.occurrence_bodies(&[at], true).unwrap().remove(0);
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, "Block", &pole, [50, 30], "180 deg");
    assert_copy_at(&s, &copy, [[90.0, 100.0], [24.0, 30.0], [0.0, 4.0]], "about the component's own pole");
    let pole = s.doc.find_feature("Pole box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": pole, "set": {"corner": [55, 0, 0]}}));
    assert_copy_at(&s, &copy, [[100.0, 110.0], [24.0, 30.0], [0.0, 4.0]], "the component's own pole moved");

    // The component has moved 10 mm along Y since, and the copy with it.
    let (mut s, _, names) = block_twice_beside_a_post();
    let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    shift(&mut s, stand, [0, 10, 0]);
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [55, 0, 0]}}));
    assert_copy_at(&s, &copy, [[100.0, 110.0], [4.0, 10.0], [0.0, 4.0]], "the component moved, then the post");

    // Made in the first of a component's two placements.
    let (mut s, _, names) = block_twice_beside_a_post();
    let first = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}));
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": first}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [105, 0, 0]}}));
    assert_copy_at(&s, &copy, [[200.0, 210.0], [-6.0, 0.0], [0.0, 4.0]], "made in a first placement, the post moved far");

    // Made in the second of them, of the block's first placement.
    let (mut s, _, names) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [105, 0, 0]}}));
    assert_copy_at(&s, &copy, [[200.0, 210.0], [-36.0, -30.0], [0.0, 4.0]], "made in a second placement, the post moved far");

    // The same about the block's own edge at y = 26, which goes to y = 6: y 12 - (0 to 6).
    let (mut s, _, names) = block_twice_beside_a_post();
    let block = s.doc.find_feature("Block box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"width": 26}}));
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 26], "180 deg");
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"width": 6}}));
    assert_copy_at(&s, &copy, [[10.0, 20.0], [-24.0, -18.0], [0.0, 4.0]], "made in a second placement, its own edge moved far");

    // The same of a block of the root, and the post goes 20 mm back along Y: y -40 - (0 to 6).
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    run(&mut s, "solid.box", post);
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let at = run(&mut s, "occurrence.copy", json!({"component": "Stand", "translate": [0, 30, 0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "Stand", "occurrence": at}));
    let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [50, -20, 0]}}));
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-76.0, -70.0], [0.0, 4.0]], "a block of the root, the post moved");

    // Block and post are two parts of one assembly, which moves 10 mm; the post then goes 5 mm
    // along X in it. The copy is the root's: x 110 - (0 to 10).
    let mut s = Session::default();
    let assembly = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "parent": "Assembly"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.create", json!({"name": "Stake", "grounded": false, "parent": "Assembly"}));
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    run(&mut s, "solid.box", post);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    shift(&mut s, assembly, [10, 0, 0]);
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [55, 0, 0]}}));
    assert_copy_at(&s, &copy, [[100.0, 110.0], [-6.0, 0.0], [0.0, 4.0]], "the assembly moved, then the post in it");
}

/// Another placement of the block comes to stand as far from the post as the copied one was: the
/// copy is still of the one it was made of.
#[test]
fn a_copy_turned_about_an_edge_keeps_its_placement_when_another_one_takes_its_place() {
    let (mut s, [first, second], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[1], "Post", [50, 0], "180 deg");
    shift(&mut s, second, [10, 0, 0]);
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [55, 0, 0]}}));
    assert_copy_at(&s, &copy, [[0.0, 10.0], [-6.0, 0.0], [0.0, 4.0]], "the block and the post moved");
    let assembly = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.copy", json!({"component": "Assembly", "translate": [105, 0, 0]}));
    // The block then also stands at x = 105, 50 mm from the post, as the copied one was.
    let into = json!({"occurrence": first, "parent": assembly["component"], "parent_path": [assembly["occurrence"]]});
    run(&mut s, "occurrence.reparent", into);
    assert_copy_at(&s, &copy, [[0.0, 10.0], [-6.0, 0.0], [0.0, 4.0]], "another placement as far from the post");
}

/// Without `origin` the copy keeps where the edge was as its own placement sees it: it stays when
/// the edge is gone.
#[test]
fn a_copy_turned_about_an_edge_without_an_origin_stays_when_the_edge_is_gone() {
    let (mut s, _, [_, name]) = block_twice_beside_a_post();
    let p = json!({"bodies": [name], "axis": [0, 0, 1], "angle": "180 deg", "about": {"edge": [50, 0, 2], "body": "Post"}, "copy": true});
    let copy = created(&run(&mut s, "solid.move", p));
    let at = [[-10.0, 0.0], [-6.0, 0.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "made");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": post}));
    assert_copy_at(&s, &copy, at, "the post suppressed");
}

/// Edges of two placements on one line: the copy goes by the edge that was picked.
#[test]
fn a_copy_turned_about_an_edge_goes_by_the_picked_one_of_several_placements() {
    let about = |s: &mut Session, body: &str, of: &str, at: [i32; 3]| {
        let about = json!({"edge": at, "body": of});
        let p = json!({"bodies": [body], "origin": [at[0], at[1], 0], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
        created(&run(s, "solid.move", p))
    };
    // The second block stands 100 mm above the first. About its edge x = 10, x goes to 20 - x, and to
    // 30 - x once the upper one has moved 5 mm.
    let (mut s, [_, second], names) = block_twice_beside_a_post();
    shift(&mut s, second, [-100, 0, 100]);
    let copy = about(&mut s, &names[0], &names[1], [10, 0, 102]);
    assert_copy_at(&s, &copy, [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]], "about the edge above");
    shift(&mut s, second, [5, 0, 0]);
    assert_copy_at(&s, &copy, [[20.0, 30.0], [-6.0, 0.0], [0.0, 4.0]], "the upper block moved");
}

/// Two placements that share an edge, the second turned half round about it: either one's edge is the
/// block's own, and the copy stays when both move.
#[test]
fn a_copy_turned_about_an_edge_that_two_placements_share_stays_when_both_move() {
    let (mut s, [first, second], _) = block_twice_beside_a_post();
    shift(&mut s, second, [-100, 0, 0]);
    run(&mut s, "occurrence.move", json!({"occurrence": second, "space": "world", "origin": [10, 0, 0], "axis": [0, 0, 1], "angle": "180 deg"}));
    let name = s.occurrence_bodies(&[second], true).unwrap().remove(0);
    // The second block is at x 10 to 20, y -6 to 0: half a turn about (10, 0) takes it onto the first.
    let copy = copy_about_edge(&mut s, &name, &name, [10, 0], "180 deg");
    let at = [[0.0, 10.0], [0.0, 6.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "made");
    shift(&mut s, first, [0, 30, 0]);
    shift(&mut s, second, [0, 30, 0]);
    assert_copy_at(&s, &copy, at, "both placements moved");
}

/// Edit Feature with the same edge picked again after its part moved far: where the edge was, the other
/// placement's is now the nearest, and the copy still stays with its own.
#[test]
fn a_copy_turned_about_an_edge_keeps_its_placement_when_the_edge_is_picked_again_after_a_move() {
    let (mut s, [first, _], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    let at = [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]];
    shift(&mut s, first, [0, 200, 0]);
    assert_copy_at(&s, &copy, at, "its part moved");
    let id = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
    let about = json!({"edge": [10, 200, 2], "body": names[0]});
    let params = json!({"bodies": ["Block"], "origin": [10, 200, 0], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.move", "params": params}));
    assert_copy_at(&s, &copy, at, "the edge picked again");
}

/// Edit Feature after the block was made longer, which moves its edge: another placement's edge turns
/// the copy about that one, and its own about its own.
#[test]
fn a_copy_turned_about_an_edge_takes_the_picked_edge_after_the_part_was_edited() {
    for (picked, edge, x) in [(1, 112, [212.0, 224.0]), (0, 12, [12.0, 24.0])] {
        let (mut s, _, names) = block_twice_beside_a_post();
        let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
        let block = s.doc.find_feature("Block box").unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 12}}));
        assert_copy_at(&s, &copy, [[12.0, 24.0], [-6.0, 0.0], [0.0, 4.0]], "the block made longer");
        let id = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
        let about = json!({"edge": [edge, 0, 2], "body": names[picked]});
        let params = json!({"bodies": ["Block"], "origin": [edge, 0, 0], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
        run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.move", "params": params}));
        assert_copy_at(&s, &copy, [x, [-6.0, 0.0], [0.0, 4.0]], &format!("the edge at {edge} picked"));
    }
}

/// Edit Feature with the same edge of another placement: the turn goes about that one. An older copy
/// keeps, without an `origin`, the line it turns about for when the edge is gone.
#[test]
fn a_copy_turned_about_an_edge_takes_another_placements_edge_in_an_edit() {
    let again = |s: &mut Session, name: &str, about: Value| {
        let id = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
        let params = json!({"bodies": [name], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
        run(s, "timeline.redefine", json!({"feature": id, "command": "solid.move", "params": params}));
    };
    // The first block about its own edge x = 10, then about the second one's, x = 110: 220 - (0 to 10).
    let (mut s, _, names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    assert_copy_at(&s, &copy, [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]], "about its own edge");
    again(&mut s, &names[0], json!({"edge": [110, 0, 2], "body": names[1]}));
    assert_copy_at(&s, &copy, [[210.0, 220.0], [-6.0, 0.0], [0.0, 4.0]], "about the other placement's edge");

    // Block and pole in one part, the copy of an older design. The part moves 10 mm, the copy is given
    // again as it is, and the pole goes: the copy stays, about x = 50 of the part.
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    run(
        &mut s,
        "solid.box",
        json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Pole", "operation": "new", "name": "Pole box"}),
    );
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Pole", [50, 0], "180 deg");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    assert_eq!(features.iter_mut().filter_map(|f| f.as_object_mut()?.remove("turn_line")).count(), 1);
    let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    shift(&mut s, part, [10, 0, 0]);
    let about = s.doc.features.iter().find_map(|f| match &f.kind {
        FeatureKind::Move { rotate_about, .. } => rotate_about.clone(),
        _ => None,
    });
    again(&mut s, "Block", json!(about.unwrap()));
    let bounds = |s: &Session| {
        let b = s.world_state().unwrap().body(&copy).unwrap().body.exact_bounds().unwrap();
        (b.min, b.max)
    };
    let live = bounds(&s);
    let pole = s.doc.find_feature("Pole box").unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": pole}));
    assert!(same_box(bounds(&s), live), "the pole suppressed: {:?}, not {live:?}", bounds(&s));
}

/// Placements 10 and 100 mm apart, as far as the block is long or another component is moved: they
/// can give the same numbers by chance.
#[test]
fn a_copy_turned_about_an_edge_is_right_where_placements_stand_at_equal_distances() {
    // Side by side. The first block is copied about its own edge x = 10 and then made 20 mm long,
    // so the edge is at x = 20 and the copy at 20 to 40.
    for active in ["root", "Part"] {
        let (mut s, [_, second], names) = block_twice_beside_a_post();
        shift(&mut s, second, [-90, 0, 0]);
        run(&mut s, "component.activate", json!({"component": active}));
        let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
        assert_copy_at(&s, &copy, [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]], active);
        let block = s.doc.find_feature("Block box").unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 20}}));
        assert_copy_at(&s, &copy, [[20.0, 40.0], [-6.0, 0.0], [0.0, 4.0]], &format!("{active}, block edited"));
    }
}

/// A part moves and is then edited by just as much, or an edge comes to lie as another placement had
/// it: the copy goes by the placement it was made of, not by where the numbers are the same.
#[test]
fn a_copy_turned_about_an_edge_is_right_when_an_edit_undoes_a_move() {
    // One placement. The block's edge x = 10 goes to 16 with the part and back to 10 with the block
    // 4 mm long. The copy is of the block where it stood, x 0 to 4, about x = 4.
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Block", [10, 0], "180 deg");
    shift(&mut s, part, [6, 0, 0]);
    let block = s.doc.find_feature("Block box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 4}}));
    assert_copy_at(&s, &copy, [[4.0, 8.0], [-6.0, 0.0], [0.0, 4.0]], "moved 6 mm, 6 mm shorter");

    // Two placements, the same about the first one's own edge.
    let (mut s, [first, _], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    shift(&mut s, first, [10, 0, 0]);
    let block = s.doc.find_feature("Block box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": block, "set": {"length": 4}}));
    assert_copy_at(&s, &copy, [[4.0, 8.0], [-6.0, 0.0], [0.0, 4.0]], "one of two moved, then shorter");

    // Made in a component of the first block. The post goes 100 mm, as far as the blocks are apart:
    // x 300 - (0 to 10).
    let (mut s, _, names) = block_twice_beside_a_post();
    run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}));
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [150, 0, 0]}}));
    assert_copy_at(&s, &copy, [[290.0, 300.0], [-6.0, 0.0], [0.0, 4.0]], "the post as far on as the other block");

    // That component goes 10 mm along X with its copy, then the post to x = 56: 10 + 112 - (0 to 10).
    let (mut s, _, names) = block_twice_beside_a_post();
    let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    let copy = copy_about_edge(&mut s, &names[0], "Post", [50, 0], "180 deg");
    shift(&mut s, stand, [10, 0, 0]);
    let post = s.doc.find_feature("Post box").unwrap().id;
    run(&mut s, "timeline.edit", json!({"feature": post, "set": {"corner": [56, 0, 0]}}));
    assert_copy_at(&s, &copy, [[112.0, 122.0], [-6.0, 0.0], [0.0, 4.0]], "the component moved along X, then the post");
}

/// A copy saved before its placement was (`turn_line`) turns as it did: about the line as the
/// block's first placement has it. Editing its angle doesn't change that.
#[test]
fn an_older_copy_turned_about_an_edge_stays_as_it_was() {
    for (picked, edge, x) in [(0, 10, [10.0, 20.0]), (1, 110, [110.0, 120.0])] {
        let (mut s, [first, _], names) = block_twice_beside_a_post();
        let copy = copy_about_edge(&mut s, &names[picked], &names[picked], [edge, 0], "180 deg");
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let features = saved["features"].as_array_mut().unwrap();
        let old = features.iter_mut().filter_map(|f| f.as_object_mut()?.remove("turn_line")).count();
        assert_eq!(old, 1, "the copy saves how its turn finds the line");
        let mut s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        if picked == 1 {
            // The edge of the second placement, 100 mm further on than the block has it.
            let wrong = s.world_state().unwrap().body(&copy).unwrap().body.exact_bounds().unwrap();
            assert!((wrong.min.x - 310.0).abs() < 1e-6, "as the last release turns it: {wrong:?}");
            continue;
        }
        let at = [x, [-6.0, 0.0], [0.0, 4.0]];
        assert_copy_at(&s, &copy, at, "an older copy");
        shift(&mut s, first, [10, 0, 0]);
        assert_copy_at(&s, &copy, at, "its part moved");
        let move1 = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
        run(&mut s, "timeline.edit", json!({"feature": move1, "set": {"angle": "90 deg"}}));
        assert_copy_at(&s, &copy, [[4.0, 10.0], [-10.0, 0.0], [0.0, 4.0]], "turned by less");
    }
}

/// Edit Feature gives the copy's bodies and edge back as they are: it stays with its placement.
#[test]
fn a_copy_turned_about_an_edge_keeps_its_placement_when_it_is_edited() {
    let (mut s, [_, second], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[1], &names[1], [110, 0], "180 deg");
    let (id, saved) = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            FeatureKind::Move { rotate_about, turn_line: Some(by), .. } => Some((f.id, (rotate_about.clone().unwrap(), *by))),
            _ => None,
        })
        .expect("the copy saves how its turn finds the line");
    shift(&mut s, second, [10, 0, 0]);
    let params = json!({"bodies": ["Block"], "origin": [110, 0, 0], "axis": [0, 0, 1], "angle": "90 deg", "about": saved.0, "copy": true});
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.move", "params": params}));
    let Some(FeatureKind::Move { turn_line, .. }) = s.doc.feature(id).map(|f| &f.kind) else { panic!("no move") };
    assert_eq!((saved.1, *turn_line), (CopyTurnLine::OwnPart, Some(CopyTurnLine::OwnPart)));
    // A quarter about the block's own edge (110, 0): x 110 - y and y from -10 to 0.
    assert_copy_at(&s, &copy, [[104.0, 110.0], [-10.0, 0.0], [0.0, 4.0]], "edited after its part moved");
}

/// An assembly with such a copy in it, pasted as a new one: the new copy goes by the new block and
/// post.
#[test]
fn a_copy_turned_about_an_edge_is_pasted_with_its_assembly() {
    let mut s = Session::default();
    let assembly = run(&mut s, "component.create", json!({"name": "Assembly", "grounded": false}))["component"].as_u64().unwrap();
    run(&mut s, "component.create", json!({"name": "Part", "grounded": false, "parent": "Assembly"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "Assembly"}));
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    run(&mut s, "solid.box", post);
    copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    let lines = |s: &Session| -> Vec<CopyTurnLine> {
        let of = |f: &solidcraft_doc::Feature| match &f.kind {
            FeatureKind::Move { turn_line, .. } => *turn_line,
            _ => None,
        };
        s.doc.features.iter().filter_map(of).collect()
    };
    assert_eq!(lines(&s), [CopyTurnLine::CopiedAt]);
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.paste_new", json!({"component": assembly, "translate": [0, 100, 0]}));
    assert_eq!(lines(&s), [CopyTurnLine::CopiedAt; 2]);
    // The new post 5 mm along X takes the new copy with it, to x 110 - (0 to 10), and not the old one.
    let posts: Vec<u64> = s.doc.features.iter().filter(|f| f.name.starts_with("Post box")).map(|f| f.id).collect();
    assert_eq!(posts.len(), 2, "{posts:?}");
    run(&mut s, "timeline.edit", json!({"feature": posts[1], "set": {"corner": [55, 0, 0]}}));
    let world = s.world_state().unwrap();
    for x in [[90.0, -6.0], [100.0, 94.0]] {
        let there =
            |b: &solidcraft_doc::ModelBody| b.body.exact_bounds().is_ok_and(|b| (b.min.x - x[0]).abs() < 1e-6 && (b.min.y - x[1]).abs() < 1e-6);
        assert!(world.bodies.iter().any(there), "no copy at {x:?}");
    }
}

/// `Assembly` with the block in `Part` and a post in `Stake`, `Part` active. Gives the assembly's
/// component.
fn block_and_post_in_an_assembly(s: &mut Session) -> u64 {
    let assembly = run(s, "component.create", json!({"name": "Assembly", "grounded": false}))["component"].as_u64().unwrap();
    run(s, "component.create", json!({"name": "Stake", "grounded": false, "parent": "Assembly"}));
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    run(s, "solid.box", post);
    run(s, "component.create", json!({"name": "Part", "grounded": false, "parent": "Assembly"}));
    run(s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
    assembly
}

fn edit(s: &mut Session, name: &str, set: Value) {
    let id = s.doc.find_feature(name).unwrap().id;
    run(s, "timeline.edit", json!({"feature": id, "set": set}));
}

/// The block and its copy put in another component: the copy still turns about the same edge.
#[test]
fn a_copy_turned_about_an_edge_keeps_it_when_its_features_move_to_another_component() {
    let moved = |s: &mut Session, to: &str| {
        let copy = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
        let block = s.doc.find_feature("Block box").unwrap().id;
        run(s, "component.move_features", json!({"features": [block, copy], "component": to}));
    };
    // About the block's own edge x = 10, from the root and from a part. The component then goes 30 mm
    // along Y with both, and the block gets 4 mm long: x 4 to 8.
    for from in ["root", "Part"] {
        let mut s = Session::default();
        if from == "Part" {
            run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        }
        run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
        let copy = copy_about_edge(&mut s, "Block", "Block", [10, 0], "180 deg");
        let other = run(&mut s, "component.create", json!({"name": "Other", "grounded": false, "parent": 0}))["occurrence"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component": "root"}));
        moved(&mut s, "Other");
        assert_copy_at(&s, &copy, [[10.0, 20.0], [-6.0, 0.0], [0.0, 4.0]], from);
        shift(&mut s, other, [0, 30, 0]);
        assert_copy_at(&s, &copy, [[10.0, 20.0], [24.0, 30.0], [0.0, 4.0]], &format!("{from}, the component moved"));
        edit(&mut s, "Block box", json!({"length": 4}));
        assert_copy_at(&s, &copy, [[4.0, 8.0], [24.0, 30.0], [0.0, 4.0]], &format!("{from}, then the block shorter"));
    }

    // About the post of the same assembly, to a part 20 mm along Y in it: nothing changes in the
    // world, and the post 5 mm along X takes the copy to x 110 - (0 to 10).
    let mut s = Session::default();
    block_and_post_in_an_assembly(&mut s);
    let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    let other = run(&mut s, "component.create", json!({"name": "Other", "grounded": false, "parent": "Assembly"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    shift(&mut s, other, [0, 20, 0]);
    moved(&mut s, "Other");
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]], "moved to a part that stands elsewhere");
    edit(&mut s, "Post box", json!({"corner": [55, 0, 0]}));
    assert_copy_at(&s, &copy, [[100.0, 110.0], [-6.0, 0.0], [0.0, 4.0]], "then the post moved");

    // The root's post put in the block's part, or both in a new component: they then go 30 mm along Y
    // together, and a copy of the root stays where it is.
    for both in [false, true] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
        run(&mut s, "solid.box", post);
        let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
        let (mut into, mut together) = ("Part", part);
        let mut features = vec![s.doc.find_feature("Post box").unwrap().id];
        if both {
            together = run(&mut s, "component.create", json!({"name": "Other", "grounded": false, "parent": 0}))["occurrence"].as_u64().unwrap();
            run(&mut s, "component.activate", json!({"component": "root"}));
            into = "Other";
            features.push(s.doc.find_feature("Block box").unwrap().id);
        }
        run(&mut s, "component.move_features", json!({"features": features, "component": into}));
        let at = [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]];
        assert_copy_at(&s, &copy, at, into);
        shift(&mut s, together, [0, 30, 0]);
        assert_copy_at(&s, &copy, at, &format!("{into} moved with both"));
        // A second placement of the two changes nothing about the first.
        run(&mut s, "occurrence.copy", json!({"component": into, "parent": 0, "translate": [0, 0, 100]}));
        assert_copy_at(&s, &copy, at, &format!("{into} placed twice"));
        edit(&mut s, "Post box", json!({"corner": [55, 0, 0]}));
        assert_copy_at(&s, &copy, [[100.0, 110.0], at[1], at[2]], &format!("{into}, then the post moved"));
    }

    // A copy that turns as an older one since the post came to its part goes on so, wherever the two
    // are put after the part moved 30 mm along Y.
    for then in ["the post back", "its component back", "all to the root", "extract"] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
        let stake = (then == "its component back")
            .then(|| run(&mut s, "component.create", json!({"name": "Stake", "grounded": false}))["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", post);
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
        let made = s.doc.features.last().unwrap().id;
        run(&mut s, "component.activate", json!({"component": "root"}));
        let [block, post] = ["Block box", "Post box"].map(|name| s.doc.find_feature(name).unwrap().id);
        match stake {
            Some(stake) => run(&mut s, "occurrence.reparent", json!({"occurrence": stake, "parent": "Part"})),
            None => run(&mut s, "component.move_features", json!({"features": [post], "component": "Part"})),
        };
        shift(&mut s, part, [0, 30, 0]);
        let mut at = [[90.0, 100.0], [24.0, 30.0], [0.0, 4.0]];
        assert_copy_at(&s, &copy, at, "the post and the block in one part");
        match then {
            "extract" => {
                let dir = std::env::temp_dir().join(format!("solidcraft-extract-older-turned-copy-{}", std::process::id()));
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join("Part.solidcraft");
                run(&mut s, "component.extract", json!({"component": "Part", "path": path}));
                s = Session::default();
                run(&mut s, "doc.open", json!({"path": path}));
                std::fs::remove_dir_all(&dir).unwrap();
                at[1] = [-6.0, 0.0];
            }
            "its component back" => drop(run(&mut s, "occurrence.reparent", json!({"occurrence": stake, "parent": 0}))),
            _ => {
                let features = if then == "the post back" { vec![post] } else { vec![block, post, made] };
                run(&mut s, "component.move_features", json!({"features": features, "component": "root"}));
            }
        }
        assert_copy_at(&s, &copy, at, then);
    }

    // The root's block copied with the post's component active, then all three put in a new component:
    // the copy goes 30 mm along Y with it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new", "name": "Block box"}));
    run(&mut s, "component.create", json!({"name": "Stake", "grounded": false}));
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    run(&mut s, "solid.box", post);
    let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
    let made = s.doc.features.last().unwrap().id;
    let other = run(&mut s, "component.create", json!({"name": "Other", "grounded": false, "parent": 0}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": "root"}));
    let features = [s.doc.find_feature("Post box").unwrap().id, s.doc.find_feature("Block box").unwrap().id, made];
    run(&mut s, "component.move_features", json!({"features": features, "component": "Other"}));
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]], "all in Other");
    shift(&mut s, other, [0, 30, 0]);
    assert_copy_at(&s, &copy, [[90.0, 100.0], [24.0, 30.0], [0.0, 4.0]], "all moved in Other");
}

/// A component with such a copy in it, extracted to a design of its own: the copy turns about the
/// same edge there.
#[test]
fn a_copy_turned_about_an_edge_keeps_it_in_an_extracted_component() {
    let dir = std::env::temp_dir().join(format!("solidcraft-extract-turned-copy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // About the block's own edge x = 10 of a part 20 mm along Y, and about the post of an assembly
    // that stands there. The new design has each where the component has it.
    for (name, edge, made, edited) in [("Part", 10, [10.0, 20.0], [4.0, 8.0]), ("Assembly", 50, [90.0, 100.0], [100.0, 110.0])] {
        let mut s = Session::default();
        block_and_post_in_an_assembly(&mut s);
        let placed = s.doc.occurrences.iter().find(|o| s.doc.components.iter().any(|c| c.id == o.component && c.name == name)).unwrap().id;
        shift(&mut s, placed, [0, 20, 0]);
        let of = if name == "Part" { "Block" } else { "Post" };
        let copy = copy_about_edge(&mut s, "Block", of, [edge, 20], "180 deg");
        run(&mut s, "component.activate", json!({"component": "root"}));
        let path = dir.join(format!("{name}.solidcraft"));
        run(&mut s, "component.extract", json!({"component": name, "path": path}));
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        assert_copy_at(&s, &copy, [made, [-6.0, 0.0], [0.0, 4.0]], name);
        if name == "Part" {
            edit(&mut s, "Block box", json!({"length": 4}));
        } else {
            edit(&mut s, "Post box", json!({"corner": [55, 0, 0]}));
        }
        assert_copy_at(&s, &copy, [edited, [-6.0, 0.0], [0.0, 4.0]], &format!("{name}, edited in its own design"));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Puts the one Move of `s` in again with `bodies` and `about`, without an `origin`.
fn redefine_copy(s: &mut Session, bodies: &str, about: Value) {
    let id = s.doc.features.iter().find(|f| matches!(f.kind, FeatureKind::Move { .. })).unwrap().id;
    let params = json!({"bodies": [bodies], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
    run(s, "timeline.redefine", json!({"feature": id, "command": "solid.move", "params": params}));
}

/// Another placement's edge given to the copy later turns it about that one: by a direct edit, by Edit
/// Feature once the copied part has moved along the edge, and for an older copy whose placements have
/// changed places.
#[test]
fn a_copy_turned_about_an_edge_takes_another_edge_given_later() {
    let [y, z] = [[-6.0, 0.0], [0.0, 4.0]];
    // About the block's own edge x = 10; then about the second one's, x = 110: 220 - (0 to 10).
    let (mut s, _, names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    let (id, mut about) = s
        .doc
        .features
        .iter()
        .find_map(|f| match &f.kind {
            FeatureKind::Move { rotate_about: Some(about), .. } => Some((f.id, serde_json::to_value(about).unwrap())),
            _ => None,
        })
        .unwrap();
    about["at"][0] = json!(110.0);
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"rotate_about": about}}));
    assert_copy_at(&s, &copy, [[210.0, 220.0], y, z], "the edge edited");

    let (mut s, [first, _], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    shift(&mut s, first, [0, 0, 20]);
    assert_copy_at(&s, &copy, [[10.0, 20.0], y, z], "the copied part moved along the edge");
    redefine_copy(&mut s, "Block", json!({"edge": [110, 0, 2], "body": names[1]}));
    assert_copy_at(&s, &copy, [[210.0, 220.0], y, z], "the other edge picked after that");

    let (mut s, [first, second], names) = block_twice_beside_a_post();
    let copy = copy_about_edge(&mut s, &names[0], &names[0], [10, 0], "180 deg");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let features = saved["features"].as_array_mut().unwrap();
    assert_eq!(features.iter_mut().filter_map(|f| f.as_object_mut()?.remove("turn_line")).count(), 1);
    s = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    shift(&mut s, first, [100, 0, 0]);
    shift(&mut s, second, [-100, 0, 0]);
    redefine_copy(&mut s, "Block", json!({"edge": [110, 0, 2], "body": names[0]}));
    assert_copy_at(&s, &copy, [[10.0, 20.0], y, z], "an older copy, its own edge picked again");
}

/// Without an `origin`, Edit Feature after the part moved saves the edge as the part has it: the copy
/// stays when the edge is gone.
#[test]
fn a_copy_turned_about_an_edge_edited_after_a_move_stays_when_the_edge_is_gone() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    let pole = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Pole", "operation": "new", "name": "Pole box"});
    run(&mut s, "solid.box", pole);
    run(&mut s, "component.activate", json!({"component": "root"}));
    let copy = copy_about_edge(&mut s, "Block", "Pole", [50, 0], "180 deg");
    shift(&mut s, part, [10, 0, 0]);
    redefine_copy(&mut s, "Block", json!({"edge": [60, 0, 2], "body": "Pole"}));
    let at = [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]];
    assert_copy_at(&s, &copy, at, "edited after its part moved");
    let pole = s.doc.find_feature("Pole box").unwrap().id;
    run(&mut s, "timeline.suppress", json!({"feature": pole}));
    assert_copy_at(&s, &copy, at, "the pole suppressed");
}

/// Copied together with a block of a second placement, the post itself turns about its edge as it is:
/// x 100 - (50 to 54), y 0 to -4.
#[test]
fn a_copy_turned_about_an_edge_with_a_body_of_another_placement_goes_as_before() {
    let (mut s, _, [_, name]) = block_twice_beside_a_post();
    let about = json!({"edge": [50, 0, 2], "body": "Post"});
    let p = json!({"bodies": [name, "Post"], "origin": [50, 0, 0], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
    run(&mut s, "solid.move", p);
    let at = (Vec3::new(46.0, -4.0, 0.0), Vec3::new(50.0, 0.0, 10.0));
    let there = |b: &solidcraft_doc::ModelBody| b.body.exact_bounds().is_ok_and(|b| same_box((b.min, b.max), at));
    assert!(s.world_state().unwrap().bodies.iter().any(there), "no copy of the post at {at:?}");
}

/// Copied together with a feature's bodies, which go by where they stand now: x 20 to 30 goes to 70 to
/// 80, and to 50 to 60 once its part has moved by 20 mm. So it is too when the feature is added later.
#[test]
fn a_copy_turned_about_an_edge_with_a_features_bodies_goes_as_before() {
    for (picked, later) in [(0, false), (1, false), (0, true)] {
        let (mut s, [first, _], names) = block_twice_beside_a_post();
        run(&mut s, "component.activate", json!({"component": "Part"}));
        let rib = json!({"length": 10, "width": 6, "height": 8, "corner": [20, 0, 0], "body_name": "Rib", "operation": "new", "name": "Rib box"});
        let rib = run(&mut s, "solid.box", rib)["feature"].clone();
        run(&mut s, "component.activate", json!({"component": "root"}));
        let about = json!({"edge": [50, 0, 2], "body": "Post"});
        let mut p = json!({"bodies": [names[picked]], "origin": [50, 0, 0], "axis": [0, 0, 1], "angle": "180 deg", "about": about, "copy": true});
        if !later {
            p["body_features"] = json!([rib]);
        }
        let copy = run(&mut s, "solid.move", p)["feature"].clone();
        if later {
            run(&mut s, "timeline.edit", json!({"feature": copy, "set": {"body_features": [rib]}}));
        }
        for (by, x) in [(0, 70.0), (20, 50.0)] {
            if by != 0 {
                shift(&mut s, first, [by, 0, 0]);
            }
            let at = (Vec3::new(x, -6.0, 0.0), Vec3::new(x + 10.0, 0.0, 8.0));
            let there = |b: &solidcraft_doc::ModelBody| b.body.exact_bounds().is_ok_and(|b| same_box((b.min, b.max), at));
            assert!(
                s.world_state().unwrap().bodies.iter().any(there),
                "placement {picked}, added later {later}, moved {by}: no copy of the rib at {at:?}"
            );
        }
    }
}

/// Edit Feature in a component that stands as far off as two posts are apart: the other post picked is
/// the one the copy turns about.
#[test]
fn a_copy_turned_about_an_edge_takes_the_other_post_in_a_moved_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"}));
    let near = run(&mut s, "component.create", json!({"name": "Stake", "grounded": false}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let far = run(&mut s, "occurrence.copy", json!({"component": "Stake", "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
    let [near, far] = [near, far].map(|o| s.occurrence_bodies(&[o], true).unwrap().remove(0));
    let stand = run(&mut s, "component.create", json!({"name": "Stand", "grounded": false}))["occurrence"].as_u64().unwrap();
    shift(&mut s, stand, [-100, 0, 0]);
    let copy = copy_about_edge(&mut s, "Block", &far, [150, 0], "180 deg");
    redefine_copy(&mut s, "Block", json!({"edge": [50, 0, 2], "body": near}));
    assert_copy_at(&s, &copy, [[90.0, 100.0], [-6.0, 0.0], [0.0, 4.0]], "the near post picked");
}

/// Putting the edge in another component moves no copy, whether the copied part has moved before or not.
#[test]
fn a_copy_turned_about_an_edge_stays_when_the_edge_goes_to_another_component() {
    let [y, z] = [[-6.0, 0.0], [0.0, 4.0]];
    let block = json!({"length": 10, "width": 6, "height": 4, "body_name": "Block", "operation": "new"});
    let post = json!({"length": 4, "width": 4, "height": 10, "corner": [50, 0, 0], "body_name": "Post", "operation": "new", "name": "Post box"});
    // Block and post are two parts. The block moves 10 mm, and the post comes into its part, as a
    // component or as a feature: the copy is where it was before that.
    for reparent in [true, false] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", block.clone());
        let stake = run(&mut s, "component.create", json!({"name": "Stake", "grounded": false, "parent": 0}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", post.clone());
        run(&mut s, "component.activate", json!({"component": "root"}));
        let copy = copy_about_edge(&mut s, "Block", "Post", [50, 0], "180 deg");
        shift(&mut s, part, [10, 0, 0]);
        let bounds = |s: &Session| {
            let b = s.world_state().unwrap().body(&copy).unwrap().body.exact_bounds().unwrap();
            (b.min, b.max)
        };
        let before = bounds(&s);
        if reparent {
            run(&mut s, "occurrence.reparent", json!({"occurrence": stake, "parent": "Part"}));
        } else {
            let id = s.doc.find_feature("Post box").unwrap().id;
            run(&mut s, "component.move_features", json!({"features": [id], "component": "Part"}));
        }
        assert!(same_box(bounds(&s), before), "reparent {reparent}: {:?}, not {before:?}", bounds(&s));
    }
    // The root's post put in a component of its own, with the block copied at either placement and
    // moved since. Then the post goes 5 mm along X, and the copy with it.
    for (picked, x) in [(1, [-10.0, 0.0]), (0, [90.0, 100.0])] {
        let (mut s, placements, names) = block_twice_beside_a_post();
        let copy = copy_about_edge(&mut s, &names[picked], "Post", [50, 0], "180 deg");
        shift(&mut s, placements[picked], [10, 0, 0]);
        run(&mut s, "component.create", json!({"name": "Bin", "grounded": false}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let id = s.doc.find_feature("Post box").unwrap().id;
        run(&mut s, "component.move_features", json!({"features": [id], "component": "Bin"}));
        assert_copy_at(&s, &copy, [x, y, z], "the post in a component");
        edit(&mut s, "Post box", json!({"corner": [55, 0, 0]}));
        assert_copy_at(&s, &copy, [x.map(|x| x + 10.0), y, z], "then the post moved");
    }
}

/// A Move that gives no `translate`, `angle` or `matrix` (`from` and `to` are not parameters) was
/// accepted and moved nothing without a word. It is still accepted, and says so.
#[test]
fn a_move_that_gives_no_movement_says_nothing_moved() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "B"}));
    for p in [json!({"bodies": ["B"], "from": [0, 0, 0], "to": [50, 0, 0]}), json!({"bodies": ["B"], "axis": [0, 0, 1]})] {
        let reply = run(&mut s, "solid.move", p.clone());
        let warning = reply["warning"].as_str().unwrap_or_default();
        assert!(warning.contains("nothing moved: the call gives no `translate`, `angle` or `matrix`"), "{p}: {reply}");
    }
    for p in [
        json!({"bodies": ["B"], "translate": [5, 0, 0]}),
        json!({"bodies": ["B"], "translate": [0, 0, 0]}),
        json!({"bodies": ["B"], "angle": "90 deg"}),
        json!({"bodies": ["B"], "matrix": [[1, 0, 0, 2], [0, 1, 0, 0], [0, 0, 1, 0]]}),
        json!({"bodies": ["B"], "copy": true}),
    ] {
        let reply = run(&mut s, "solid.move", p.clone());
        assert!(!reply["warning"].as_str().unwrap_or_default().contains("nothing moved"), "{p}: {reply}");
    }
}
