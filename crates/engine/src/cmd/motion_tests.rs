use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;
use crate::tests::png_size;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn occ(s: &Session, component: &str) -> u64 {
    let c = s.doc.find_component(component).unwrap_or(0);
    s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0)
}

/// The call that deletes item `id` with `delete`: Edit Contact Set deletes with `delete: true`;
/// Delete Motion Study and Delete Exploded View take only the item, and strict refuses any other
/// key (#12155).
fn deletion(delete: &str, key: &str, id: u64) -> Value {
    if delete == "contact.edit" { json!({key: id, "delete": true}) } else { json!({key: id}) }
}

#[test]
fn deleted_motion_item_ids_are_not_reused_after_reopening() {
    for (create, delete, key, params) in [
        ("contact.create", "contact.edit", "set", json!({"occurrences": ["A", "B"]})),
        ("motion.study", "motion.delete", "study", json!({"name": "Travel", "steps": 10})),
        ("explode.create", "explode.delete", "view", json!({"moves": [{"occurrence": "B", "translate": [20, 0, 0]}]})),
    ] {
        let mut s = Session::default();
        for name in ["A", "B"] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
        }
        let first = run(&mut s, create, params.clone())[key].as_u64().unwrap();
        let deleting = deletion(delete, key, first);
        run(&mut s, delete, deleting.clone());
        let doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        *s.doc_mut() = doc;
        let second = run(&mut s, create, params)[key].as_u64().unwrap();
        assert!(second > first, "{create}: deleted item {first} was reused as {second}");
        assert!(s.execute(delete, &deleting).is_err());
    }
}

/// #9738: a default name skips the names in use, after a delete too: contact sets, motion
/// studies, exploded views, and the placements of a component.
#[test]
fn default_names_skip_names_in_use() {
    for (create, delete, key, params, prefix) in [
        ("contact.create", "contact.edit", "set", json!({"occurrences": ["A", "B"]}), "Contact Set"),
        ("motion.study", "motion.delete", "study", json!({"steps": 10}), "Motion Study"),
        ("explode.create", "explode.delete", "view", json!({"moves": [{"occurrence": "B", "translate": [20, 0, 0]}]}), "Exploded View"),
    ] {
        let mut s = Session::default();
        for name in ["A", "B"] {
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": name}));
        }
        let made = |s: &mut Session| {
            let r = run(s, create, params.clone());
            (r[key].as_u64().unwrap(), r["name"].as_str().unwrap().to_string())
        };
        let (first, one) = made(&mut s);
        let (_, two) = made(&mut s);
        assert_eq!([one, two], [format!("{prefix}1"), format!("{prefix}2")]);
        run(&mut s, delete, deletion(delete, key, first));
        assert_eq!(made(&mut s).1, format!("{prefix}1"), "{create}: the free name, not {prefix}2 again");
    }
    // Placements: with the first deleted, a copy takes a name none has.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let arm = occ(&s, "Arm");
    for _ in 0..2 {
        run(&mut s, "occurrence.copy", json!({"occurrence": arm, "translate": [20, 0, 0]}));
    }
    let names = |s: &Session| s.doc.occurrences.iter().map(|o| o.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&s), ["Arm:1", "Arm:2", "Arm:3"]);
    run(&mut s, "selection.delete", json!({"occurrences": ["Arm:1"]}));
    run(&mut s, "occurrence.copy", json!({"occurrence": "Arm:3", "translate": [20, 0, 0]}));
    assert_eq!(names(&s), ["Arm:2", "Arm:3", "Arm:1"]);
}

#[test]
fn ambiguous_motion_item_names_are_refused_without_changing_the_session() {
    for (create, delete, key, kind, params) in [
        ("contact.create", "contact.edit", "set", "contact set", json!({"occurrences": ["A", "B"]})),
        ("motion.study", "motion.delete", "study", "motion study", json!({"steps": 10})),
        ("explode.create", "explode.delete", "view", "exploded view", json!({"moves": [{"occurrence": "B", "translate": [20, 0, 0]}]})),
    ] {
        let mut s = Session::default();
        for name in ["A", "B"] {
            run(&mut s, "component.create", json!({"name": name, "activate": false}));
        }
        let mut params = params;
        params["name"] = json!("Shared");
        let first = run(&mut s, create, params.clone())[key].as_u64().unwrap();
        let second = run(&mut s, create, params)[key].as_u64().unwrap();
        // Old files can already contain duplicate names; opening them must remain possible.
        let mut s = Session::opened(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap(), None);
        run(&mut s, "component.create", json!({"name": "Temporary", "activate": false}));
        run(&mut s, "edit.undo", json!({}));
        assert!(!s.redo.is_empty());
        let mut deleting = deletion(delete, key, first);
        deleting[key] = json!("Shared");
        let (doc, undo, redo) = (s.doc.clone(), s.undo.len(), s.redo.len());
        let error = s.execute(delete, &deleting).expect_err("an ambiguous name must not choose an item");
        assert!(matches!(&error, crate::EngineError::BadParams { .. }), "{error}");
        assert!(
            error.to_string().contains(&format!("ambiguous {kind} `Shared`; matching IDs: {first}, {second}; use a numeric {kind} ID")),
            "{error}"
        );
        assert_eq!(s.doc, doc, "{delete} changed the document");
        assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "{delete} changed undo/redo");
        run(&mut s, delete, deletion(delete, key, second));
        // The remaining name is now unique, and still resolves normally.
        run(&mut s, delete, deleting);
    }
}

#[test]
fn contact_and_exploded_view_ids_cannot_be_shadowed_by_names() {
    for (create, delete, key, params) in [
        ("contact.create", "contact.edit", "set", json!({"occurrences": ["A", "B"]})),
        ("explode.create", "explode.delete", "view", json!({"moves": [{"occurrence": "B", "translate": [20, 0, 0]}]})),
    ] {
        let mut s = Session::default();
        for name in ["A", "B"] {
            run(&mut s, "component.create", json!({"name": name, "activate": false}));
        }
        let mut named = params.clone();
        named["name"] = json!("6");
        let first = run(&mut s, create, named)[key].as_u64().unwrap();
        let second = run(&mut s, create, params)[key].as_u64().unwrap();
        assert_eq!(second, 6);
        let mut deleting = deletion(delete, key, second);
        deleting[key] = json!("6");
        let before = s.doc.clone();
        let error = s.execute(delete, &deleting).unwrap_err();
        assert!(error.to_string().contains(&format!("matching IDs: {first}, {second}")), "{error}");
        assert_eq!(s.doc, before);
        run(&mut s, delete, deletion(delete, key, second));
        // The numeric ID selected the second item, leaving the first numeric name available.
        run(&mut s, delete, deleting);
    }
}

#[test]
fn motion_studies_keep_number_and_text_precedence_when_names_repeat() {
    let mut s = Session::default();
    let first = run(&mut s, "motion.study", json!({"name": "3", "steps": 10}))["study"].as_u64().unwrap();
    let second = run(&mut s, "motion.study", json!({"name": "3", "steps": 20}))["study"].as_u64().unwrap();
    let third = run(&mut s, "motion.study", json!({"name": "Target", "steps": 30}))["study"].as_u64().unwrap();
    assert_eq!(third, 3);
    let error = s.execute("motion.study", &json!({"study": "3", "steps": 40})).unwrap_err();
    assert!(error.to_string().contains("matching IDs: 1, 2"), "{error}");
    assert_eq!(run(&mut s, "motion.study", json!({"study": third, "steps": 40}))["study"], third);
    run(&mut s, "motion.delete", json!({"study": second}));
    assert_eq!(run(&mut s, "motion.study", json!({"study": "3", "steps": 50}))["study"], first);
    run(&mut s, "motion.delete", json!({"study": first}));
    assert_eq!(run(&mut s, "motion.study", json!({"study": "3", "steps": 60}))["study"], third);
}

/// Where B's corner (20, 0, 0) is now.
fn b_x(s: &Session) -> f64 {
    super::world_point(s, occ(s, "B"), Vec3::new(20.0, 0.0, 0.0)).x
}

#[derive(Clone, Copy)]
enum PartAuthoring {
    RootThenTransfer,
    RootThenNestedTransfer,
    InComponent,
}

#[derive(Clone, Copy)]
enum JoinSelection {
    Named,
    Implicit,
    All,
}

/// A boolean authored before a later transfer still reads the bodies in its timeline input,
/// not their final owners. Explicit targets must not turn every occurrence into an input.
fn joined_motion_part(authoring: PartAuthoring, selection: JoinSelection) -> Session {
    let mut s = Session::default();
    if matches!(authoring, PartAuthoring::InComponent) {
        run(&mut s, "component.create", json!({"name":"Rotor","grounded":false}));
    }
    run(&mut s, "solid.box", json!({"length":10,"width":8,"height":6,"body_name":"Part","name":"Base"}));
    run(&mut s, "select.set", json!({"items":[]}));
    let mut p = json!({"length":6,"width":4,"height":4,"corner":[8,2,1],"operation":"join","name":"Boss"});
    match selection {
        JoinSelection::Named => p["targets"] = json!(["Part"]),
        JoinSelection::All => p["targets"] = json!(["*"]),
        JoinSelection::Implicit => {}
    }
    run(&mut s, "solid.box", p);
    if !matches!(authoring, PartAuthoring::InComponent) {
        let parent = if matches!(authoring, PartAuthoring::RootThenNestedTransfer) {
            run(&mut s, "component.create", json!({"name":"Group","activate":false,"grounded":false}));
            "Group"
        } else {
            "root"
        };
        run(&mut s, "component.create", json!({"name":"Rotor","parent":parent,"activate":false,"grounded":false}));
        run(&mut s, "component.move_bodies", json!({"bodies":["Part"],"component":"Rotor"}));
    }
    let driven = if matches!(authoring, PartAuthoring::RootThenNestedTransfer) { "Group" } else { "Rotor" };
    attach_motion_rotor(&mut s, driven, "Turn");
    s
}

fn attach_motion_rotor(s: &mut Session, component: &str, joint: &str) {
    run(s, "component.activate", json!({"component":"root"}));
    run(s, "joint.as_built", json!({"type":"revolute","name":joint,"a":0,"b":component,"at":{"occurrence":0,"point":[0,0,0],"z":[0,0,1]}}));
}

fn unrelated_motion_rotor(s: &mut Session) {
    run(s, "component.activate", json!({"component":"root"}));
    run(s, "component.create", json!({"name":"Unrelated","grounded":false}));
    run(s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[100,100,100],"body_name":"Remote"}));
    attach_motion_rotor(s, "Unrelated", "Other turn");
}

/// Test work and identity, not elapsed time. Every first visit to an angle must preserve the
/// definitions and their warm meshes, even across full turns; returning to a cached pose alone
/// would miss the regression. The world mesh is still in the new physical position.
fn assert_joint_only_moves(s: &mut Session, joint: &str) {
    use std::sync::Arc;
    let definitions = s.model.state();
    let meshes: Vec<_> = definitions.bodies.iter().map(|b| b.mesh()).collect();
    for body in &s.world_state().unwrap().bodies {
        std::hint::black_box(body.mesh());
        std::hint::black_box(body.display_plan());
    }
    let joints = run(s, "joint.list", json!({"quiet":true}));
    let base = joints["joints"].as_array().unwrap().iter().find(|j| j["name"] == joint).unwrap()["values"][0]["value"].as_f64().unwrap();
    for offset in [5., 10., 15., 37., 91., 365., 721., 12418., 12423., 37., 0.] {
        let angle = base + offset;
        let r = run(s, "joint.drive", json!({"joint":joint,"value":angle,"quiet":true}));
        assert_eq!(r["moved"], true, "{r}");
        assert!(r["stopped_by_loop"].is_null() && r["stopped_by_contact"].is_null(), "{r}");
        let joints = run(s, "joint.list", json!({"quiet":true}));
        let actual = joints["joints"].as_array().unwrap().iter().find(|j| j["name"] == joint).unwrap()["values"][0]["value"].as_f64().unwrap();
        assert!((actual - angle).abs() < 1e-8, "{joint} did not reach {angle}: {actual}");
        assert_eq!(s.model.last_recomputed, 0, "{joint} at {angle}: unchanged geometry was evaluated again");
        let current = s.model.state();
        assert!(Arc::ptr_eq(&definitions, &current), "{joint} at {angle}: definition state replaced");
        for (b, mesh) in current.bodies.iter().zip(&meshes) {
            assert!(Arc::ptr_eq(&b.mesh(), mesh), "{}: canonical mesh replaced", b.name);
        }
        let world = s.world_state().unwrap();
        let (_, work) = crate::kernel::profile::capture(|| {
            for b in &world.bodies {
                let local = definitions.body(b.definition_name()).unwrap().mesh();
                let placed = b.mesh();
                assert_eq!(placed.triangles, local.triangles);
                assert_eq!(placed.tri_face, local.tri_face);
                assert_eq!(placed.positions.len(), local.positions.len());
                assert_eq!(placed.normals.len(), local.normals.len());
                for (p, q) in local.positions.iter().zip(&placed.positions) {
                    assert!(crate::doc::apply_point(&b.source_transform, *p).dist(*q) < 1e-8);
                }
                for (n, q) in local.normals.iter().zip(&placed.normals) {
                    assert!(crate::doc::apply_vector(&b.source_transform, *n).dist(*q) < 1e-8);
                }
            }
        });
        assert_eq!(work.tessellate_ms, 0., "{joint} at {angle}: reference tessellation ran");
    }
}

fn assert_motion_matches_full_rebuild(s: &Session) {
    let mut full = crate::doc::Model::default();
    full.no_cache = true;
    full.evaluate(&s.doc);
    assert!(full.results.iter().all(|r| r.error.is_none()), "{:?}", full.results.iter().filter_map(|r| r.error.as_ref()).collect::<Vec<_>>());
    let (cached, fresh) = (s.model.state(), full.state());
    assert_eq!(cached.bodies.len(), fresh.bodies.len());
    for (a, b) in cached.bodies.iter().zip(&fresh.bodies) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.body.face_count(), b.body.face_count(), "{}", a.name);
        let (a_bounds, b_bounds) = (a.mesh().bounds(), b.mesh().bounds());
        assert!(a_bounds.min.dist(b_bounds.min) < 1e-8 && a_bounds.max.dist(b_bounds.max) < 1e-8, "{}", a.name);
        let (a_mass, b_mass) = (crate::kernel::measure(&a.body).unwrap(), crate::kernel::measure(&b.body).unwrap());
        assert!((a_mass.volume - b_mass.volume).abs() < 1e-6, "{}: {} vs {}", a.name, a_mass.volume, b_mass.volume);
    }
}

#[test]
fn joint_pose_named_union_before_transfer_retains_definitions() {
    assert_joint_only_moves(&mut joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named), "Turn");
}

#[test]
fn joint_pose_joined_cylinders_keep_mesh_cells_at_unseen_angles() {
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":8.5,"height":8,"base":[0,32,0],"axis":[0,1,0],"operation":"new","body_name":"Crank"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"radius":2.8,"height":30,"base":[0,36,0],"axis":[0.981627183447664,0,0.1908089953765448],"operation":"join","targets":["Crank"]}),
    );
    run(&mut s, "component.create", json!({"name":"Crank","activate":false,"grounded":false}));
    run(&mut s, "component.move_bodies", json!({"bodies":["Crank"],"component":"Crank"}));
    run(&mut s, "joint.as_built", json!({"type":"revolute","name":"Crank","a":0,"b":"Crank","at":{"occurrence":0,"point":[0,0,0],"z":[0,1,0]}}));
    assert_joint_only_moves(&mut s, "Crank");
}

#[test]
fn joint_pose_named_union_in_its_component_retains_definitions() {
    assert_joint_only_moves(&mut joined_motion_part(PartAuthoring::InComponent, JoinSelection::Named), "Turn");
}

#[test]
fn joint_pose_nested_body_transfer_ignores_ancestor_motion() {
    assert_joint_only_moves(&mut joined_motion_part(PartAuthoring::RootThenNestedTransfer, JoinSelection::Named), "Turn");
}

#[test]
fn joint_pose_second_occurrence_shares_the_definition() {
    let mut s = joined_motion_part(PartAuthoring::InComponent, JoinSelection::Named);
    let second = run(&mut s, "occurrence.copy", json!({"component":"Rotor","translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "joint.as_built", json!({"type":"revolute","name":"Copy turn","a":0,"b":second,"at":{"occurrence":0,"point":[40,0,0],"z":[0,0,1]}}));
    assert_eq!(s.world_state().unwrap().bodies.len(), 2);
    assert_joint_only_moves(&mut s, "Copy turn");
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_implicit_union_in_its_component_retains_definitions() {
    assert_joint_only_moves(&mut joined_motion_part(PartAuthoring::InComponent, JoinSelection::Implicit), "Turn");
}

#[test]
fn joint_pose_unrelated_part_does_not_invalidate_named_union() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    unrelated_motion_rotor(&mut s);
    assert_joint_only_moves(&mut s, "Other turn");
}

#[test]
fn joint_pose_future_body_is_not_an_input_of_an_earlier_wildcard_union() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::All);
    unrelated_motion_rotor(&mut s);
    assert_joint_only_moves(&mut s, "Other turn");
}

#[test]
fn joint_pose_empty_cache_keeps_unchanged_definition_results() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    *s.model.cache.lock().unwrap() = Default::default();
    assert_joint_only_moves(&mut s, "Turn");
}

#[test]
fn joint_pose_explicit_extrude_targets_ignore_unrelated_motion() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":3,"body_name":"Base"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","name":"BossOutline"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[8,2],"p1":[14,6]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"BossOutline","distance":3,"operation":"join","targets":["Base"],"name":"Boss"}));
    unrelated_motion_rotor(&mut s);
    assert_joint_only_moves(&mut s, "Other turn");
}

#[test]
fn joint_pose_combine_ignores_unrelated_motion() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[4,4,9],"body_name":"Boss","operation":"new"}));
    run(&mut s, "solid.combine", json!({"target":"Base","tools":["Boss"],"operation":"join"}));
    unrelated_motion_rotor(&mut s);
    assert_joint_only_moves(&mut s, "Other turn");
}

/// A fixed tool removes the top 5 mm of the target where x=8..12. Sliding the target
/// relative to it changes the removed volume from 100 to 200 mm³. Moving the tool together
/// with the target preserves that volume and must preserve the computed definition too.
fn cross_component_motion_cut(move_tool_with_target: bool, kind: &str) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"MovingTarget","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Target"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    if move_tool_with_target {
        run(&mut s, "component.create", json!({"name":"Tool"}));
    }
    run(&mut s, "solid.box", json!({"length":4,"width":12,"height":6,"corner":[8,-1,5],"operation":"cut","targets":["Target"],"name":"Notch"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    let axis = if kind == "slider" { json!([1, 0, 0]) } else { json!([0, 0, 1]) };
    run(&mut s, "joint.as_built", json!({"type":kind,"name":"Motion","a":0,"b":"MovingTarget","at":{"occurrence":0,"point":[0,0,0],"z":axis}}));
    if move_tool_with_target {
        run(&mut s, "joint.rigid_group", json!({"occurrences":["MovingTarget","Tool"]}));
    }
    s
}

fn motion_target_volume(s: &Session) -> f64 {
    crate::kernel::measure(&s.model.state().body("Target").unwrap().body).unwrap().volume
}

fn motion_combine_cut(kind: &str, together: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name":"MovingTarget","grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Target"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "component.create", json!({"name":"Tool"}));
    run(&mut s, "solid.box", json!({"length":4,"width":12,"height":6,"corner":[8,-1,5],"body_name":"Cutter","operation":"new"}));
    run(&mut s, "component.activate", json!({"component":"root"}));
    run(&mut s, "solid.combine", json!({"target":"Target","tools":["Cutter"],"operation":"cut"}));
    let axis = if kind == "slider" { json!([1, 0, 0]) } else { json!([0, 0, 1]) };
    run(&mut s, "joint.as_built", json!({"type":kind,"name":"Motion","a":0,"b":"MovingTarget","at":{"occurrence":0,"point":[0,0,0],"z":axis}}));
    if together {
        run(&mut s, "joint.rigid_group", json!({"occurrences":["MovingTarget","Tool"]}));
    }
    s
}

#[test]
fn joint_pose_combine_common_motion_keeps_the_target_frame() {
    let mut s = motion_combine_cut("revolute", true);
    assert_joint_only_moves(&mut s, "Motion");
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_combine_relative_motion_rebuilds_the_cut() {
    let mut s = motion_combine_cut("slider", false);
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    run(&mut s, "joint.drive", json!({"joint":"Motion","value":5}));
    let volume = motion_target_volume(&s);
    assert!((volume - 800.).abs() < 1e-6, "Combine must follow relative motion: {volume}");
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_target_body_offset_rebuilds_the_cut() {
    let mut s = cross_component_motion_cut(false, "slider");
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    let mut offset = crate::doc::IDENTITY;
    offset[3][0] = 5.;
    s.doc_mut().body_offsets.insert("Target".into(), offset);
    s.refresh();
    let volume = motion_target_volume(&s);
    assert!((volume - 800.).abs() < 1e-6, "the input body's offset changes the tool frame: {volume}");
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_unrelated_body_offset_keeps_named_union() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    unrelated_motion_rotor(&mut s);
    let before = s.model.state();
    let mut offset = crate::doc::IDENTITY;
    offset[3][0] = 5.;
    s.doc_mut().body_offsets.insert("Remote".into(), offset);
    s.refresh();
    assert_eq!(s.model.last_recomputed, 0);
    assert!(std::sync::Arc::ptr_eq(&before, &s.model.state()));
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_implicit_union_reads_its_target_body_offset() {
    let mut s = joined_motion_part(PartAuthoring::InComponent, JoinSelection::Implicit);
    let volume = |s: &Session| crate::kernel::measure(&s.model.state().body("Part").unwrap().body).unwrap().volume;
    assert!((volume(&s) - 544.).abs() < 1e-6);
    let mut offset = crate::doc::IDENTITY;
    offset[3][0] = 5.;
    s.doc_mut().body_offsets.insert("Part".into(), offset);
    s.refresh();
    assert!((volume(&s) - 480.).abs() < 1e-6, "the join's tool is now entirely inside its target: {}", volume(&s));
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_true_relative_target_motion_rebuilds_the_cut() {
    let mut s = cross_component_motion_cut(false, "slider");
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    run(&mut s, "joint.drive", json!({"joint":"Motion","value":5}));
    let volume = motion_target_volume(&s);
    assert!((volume - 800.).abs() < 1e-6, "relative motion should leave 800 mm³, got {volume}");
    assert!(s.model.last_recomputed > 0, "a target moved relative to its tool");
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_shared_rigid_motion_keeps_the_cut_definition() {
    let mut s = cross_component_motion_cut(true, "slider");
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    let before = s.model.state();
    run(&mut s, "joint.drive", json!({"joint":"Motion","value":5}));
    assert_eq!(s.model.last_recomputed, 0, "relative target/tool placement did not change");
    assert!(std::sync::Arc::ptr_eq(&before, &s.model.state()));
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_shared_rotation_preserves_relative_cut_geometry() {
    let mut s = cross_component_motion_cut(true, "revolute");
    assert_joint_only_moves(&mut s, "Motion");
    assert!((motion_target_volume(&s) - 900.).abs() < 1e-6);
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_primed_ahead_result_does_not_replace_unchanged_geometry() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    let definitions = s.model.state();
    let mesh = definitions.body("Part").unwrap().mesh();
    let commands = [("joint.drive".into(), json!({"joint":"Turn","value":5,"quiet":true}))];
    let evaluated = s.ahead().evaluate(&commands).unwrap();
    *s.model.cache.lock().unwrap() = Default::default();
    s.prime(&evaluated);
    run(&mut s, &commands[0].0, commands[0].1.clone());
    s.unprime();
    assert!(std::sync::Arc::ptr_eq(&definitions, &s.model.state()), "computing ahead must not replace an unchanged definition");
    assert!(std::sync::Arc::ptr_eq(&mesh, &s.model.state().body("Part").unwrap().mesh()));
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_save_and_reopen_keep_definitions_at_new_angles() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    run(&mut s, "joint.drive", json!({"joint":"Turn","value":5}));
    let directory = std::env::temp_dir().join(format!(
        "solidcraft-joint-pose-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    let path = directory.join("part.solidcraft");
    run(&mut s, "file.save", json!({"path":path,"cache":true,"preview":true}));
    let mut opened = Session::default();
    run(&mut opened, "doc.open", json!({"path":path}));
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&directory).unwrap();
    assert_motion_matches_full_rebuild(&opened);
    assert_joint_only_moves(&mut opened, "Turn");
}

#[test]
fn joint_pose_undo_and_redo_match_fresh_geometry() {
    let mut s = joined_motion_part(PartAuthoring::RootThenTransfer, JoinSelection::Named);
    for angle in [5, 10] {
        run(&mut s, "joint.drive", json!({"joint":"Turn","value":angle}));
    }
    run(&mut s, "edit.undo", json!({}));
    let joints = run(&mut s, "joint.list", json!({"quiet":true}));
    assert!((joints["joints"][0]["values"][0]["value"].as_f64().unwrap() - 5.).abs() < 1e-8);
    assert_motion_matches_full_rebuild(&s);
    run(&mut s, "edit.redo", json!({}));
    let joints = run(&mut s, "joint.list", json!({"quiet":true}));
    assert!((joints["joints"][0]["values"][0]["value"].as_f64().unwrap() - 10.).abs() < 1e-8);
    assert_motion_matches_full_rebuild(&s);
}

#[test]
fn joint_pose_geometry_edit_invalidates_the_warm_definition_mesh() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"span","expression":"10 mm"}));
    run(&mut s, "component.create", json!({"name":"Rotor","grounded":false}));
    run(&mut s, "solid.box", json!({"length":"span","width":8,"height":6,"body_name":"Part"}));
    attach_motion_rotor(&mut s, "Rotor", "Turn");
    run(&mut s, "joint.drive", json!({"joint":"Turn","value":5}));
    let before = s.model.state().body("Part").unwrap().mesh();
    run(&mut s, "parameters.change", json!({"name":"span","expression":"12 mm"}));
    let model = s.model.state();
    let body = model.body("Part").unwrap();
    assert!(!std::sync::Arc::ptr_eq(&before, &body.mesh()));
    assert!((crate::kernel::measure(&body.body).unwrap().volume - 576.).abs() < 1e-6);
    assert_motion_matches_full_rebuild(&s);
}

/// Cubes A (grounded, x 0…10) and B (x 20…30) on a slider along x: B's −x face on A's +x face
/// at value 0, B 10 mm away to start.
fn rail() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    assert!((b_x(&s) - 20.0).abs() < 1e-6, "{}", b_x(&s));
    s
}

#[test]
fn contact_sets_stop_a_driven_joint_at_touching() {
    let mut s = rail();
    // No contact: B passes into A.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    assert!((b_x(&s) - 5.0).abs() < 1e-6);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    super::super::joints::solve_counts::take();
    let r = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    let (all, full) = super::super::joints::solve_counts::take();
    assert!(all > 4, "contact must still test intermediate placements");
    assert_eq!(full, 1, "contact trials must not repeat DOF analysis");
    assert!(r["stopped_by_contact"].is_object(), "{r}");
    // Stopped where the faces touch (to the search's resolution, 15 mm / 2^14).
    assert!((b_x(&s) - 10.0).abs() < 2e-3, "{}", b_x(&s));
    assert!(b_x(&s) >= 10.0 - 2e-3, "a touch, not a pass");
    assert_eq!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().map(Vec::len), Some(0));
    // Away is free; contact off lets it through again.
    let r = run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 3}));
    assert!(r["stopped_by_contact"].is_null() && (b_x(&s) - 13.0).abs() < 1e-6, "{r}");
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    assert!((b_x(&s) - 5.0).abs() < 1e-6);
    // Suppressed sets don't count; Enable All Contact puts every occurrence in one.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "contact.enable_sets", json!({}));
    run(&mut s, "contact.edit", json!({"set": "Contact Set1", "suppressed": true}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    assert!((b_x(&s) - 5.0).abs() < 1e-6);
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 10}));
    run(&mut s, "contact.enable_all", json!({}));
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": -5}));
    assert!((b_x(&s) - 10.0).abs() < 2e-3);
    assert!(s.execute("contact.create", &json!({"occurrences": ["A"]})).is_err());
}

/// A base plate and a lid plate (both 40 × 40 × 3) hinged along their shared edge, driven
/// past flat by `angle` degrees.
fn hinged_plates(angle: f64) -> Session {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({"length": 40.0, "width": 40.0, "height": 3.0, "corner": [-20.0, -40.0, 0.0], "operation": "new", "body_name": "BasePlate"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 40.0, "width": 40.0, "height": 3.0, "corner": [-20.0, 0.0, 0.0], "operation": "new", "body_name": "LidPlate"}),
    );
    run(&mut s, "component.create", json!({"name": "Base", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["BasePlate"], "component": "Base"}));
    run(&mut s, "component.create", json!({"name": "Lid", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["LidPlate"], "component": "Lid"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "flip": true, "limits": [[0.0, 270.0]],
        "a": {"occurrence": "Base", "point": [0.0, 0.0, 3.0], "z": [1.0, 0.0, 0.0]},
        "b": {"occurrence": "Lid", "point": [0.0, 0.0, 3.0], "z": [1.0, 0.0, 0.0]}}),
    );
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": angle, "quiet": true}));
    run(&mut s, "contact.create", json!({"occurrences": ["Base:1", "Lid:1"]}));
    s
}

/// Regression (#3323): past the angles where a corner lies inside the other plate, no vertex,
/// mid-edge or triangle centre of either plate is inside it, and `contact.check` reported no
/// collision while `inspect.interference` found the overlap. The faces crossing is the
/// collision; the check must see it.
#[test]
fn contact_check_finds_plates_crossing_face_to_face() {
    // Flat against the base: touching is not crossing.
    let mut s = hinged_plates(180.0);
    assert_eq!(run(&mut s, "contact.check", json!({}))["collisions"].as_array().map(Vec::len), Some(0), "flat");
    for angle in [210.0, 240.0, 270.0] {
        let mut s = hinged_plates(angle);
        let collisions = run(&mut s, "contact.check", json!({}))["collisions"].clone();
        let c = collisions.as_array().unwrap();
        assert_eq!(c.len(), 1, "{angle}°: {c:?}");
        assert_eq!(c[0]["a"], "Base:1");
        assert_eq!(c[0]["b"], "Lid:1");
        assert!(c[0]["depth_mm"].as_f64().unwrap() > 0.5, "{angle}°: {c:?}");
    }
}

/// #29845: a body in a contact set the check can't look at (here a mesh body, a scanned tetrahedron
/// pushed into a box) used to be left out with no word, so the check said "no collision". It is
/// still not checked, but the reply names it and says why.
#[test]
fn contact_check_names_the_bodies_it_could_not_check() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Block"}));
    let dir = std::env::temp_dir().join(format!("solidcraft-contact-unchecked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Scan.stl");
    let corners = [[2, 2, 2], [12, 2, 2], [2, 12, 2], [2, 2, 12]];
    let mut stl = String::from("solid t\n");
    for [a, b, c] in [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]] {
        stl += "facet normal 0 0 0\nouter loop\n";
        for i in [a, b, c] {
            let [x, y, z] = corners[i];
            stl += &format!("vertex {x} {y} {z}\n");
        }
        stl += "endloop\nendfacet\n";
    }
    std::fs::write(&path, stl + "endsolid t\n").unwrap();
    run(&mut s, "file.insert_mesh", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_dir_all(&dir);
    let scan = s.model.state().bodies.iter().find(|b| b.body.is_mesh()).map(|b| b.name.clone()).expect("the mesh body");
    run(&mut s, "component.create", json!({"name": "Solid", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Block"], "component": "Solid"}));
    run(&mut s, "component.create", json!({"name": "Scanned", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": [scan], "component": "Scanned"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Solid:1", "Scanned:1"]}));
    let r = run(&mut s, "contact.check", json!({}));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(0), "{r}");
    let unchecked = r["unchecked"].as_array().unwrap_or_else(|| panic!("the mesh body is named: {r}"));
    assert_eq!(unchecked.len(), 1, "{r}");
    assert_eq!((&unchecked[0]["occurrence"], &unchecked[0]["body"]), (&json!("Scanned:1"), &json!(scan)), "{r}");
    assert!(unchecked[0]["reason"].as_str().is_some_and(|w| w.contains("mesh body")), "{r}");
    assert_eq!(unchecked[0]["code"], "mesh", "{r}");
    // A set whose bodies are all checked says nothing more.
    let mut s = hinged_plates(240.0);
    let r = run(&mut s, "contact.check", json!({}));
    assert!(r.get("unchecked").is_none(), "{r}");
}

/// #29845: the check tests at most 200000 sample points (and edges) of a body against another.
/// A pair whose bodies have more, where no collision turned up among the points tested, is not
/// known to be clear, so the reply names the body cut short instead of saying nothing. Here the
/// cap is set to 10 for the test: a block and a sphere in two parts, the sphere's box reaching
/// 0.5 into the block's (so the pair is tested) but the sphere clear of it (its centre is
/// (12, 12, 5), 2√2 > 2.5 from the block's nearest edge). With the cap, both are named as partly
/// checked and no collision is claimed; without it, the pair is checked whole and nothing is
/// named. Pushed into the block, a collision is still found with the cap.
#[test]
fn contact_check_names_a_body_it_only_partly_checked() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Solid", "parent": "root", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Ball", "parent": "root", "grounded": false}));
    run(&mut s, "solid.sphere", json!({"radius": 2.5, "center": [12, 12, 5], "body_name": "Sphere"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "contact.create", json!({"occurrences": ["Solid:1", "Ball:1"]}));
    let r = run(&mut s, "contact.check", json!({}));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(0), "{r}");
    assert!(r.get("unchecked").is_none(), "checked whole: {r}");
    super::SAMPLE_CAP_FOR_TESTS.with(|c| c.set(Some(10)));
    let r = run(&mut s, "contact.check", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Ball:1", "translate": [-3, -3, 0]}));
    let pushed = run(&mut s, "contact.check", json!({}));
    super::SAMPLE_CAP_FOR_TESTS.with(|c| c.set(None));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(0), "{r}");
    let unchecked = r["unchecked"].as_array().unwrap_or_else(|| panic!("the bodies cut short are named: {r}"));
    let named: Vec<(&str, &str)> = unchecked.iter().map(|u| (u["occurrence"].as_str().unwrap_or(""), u["body"].as_str().unwrap_or(""))).collect();
    assert_eq!(named, [("Solid:1", "Block"), ("Ball:1", "Sphere")], "{r}");
    assert!(unchecked.iter().all(|u| u["reason"].as_str().is_some_and(|w| w.starts_with("only part of it was checked"))), "{r}");
    assert!(unchecked.iter().all(|u| u["code"] == "partly"), "{r}");
    assert_eq!(pushed["collisions"].as_array().map(Vec::len), Some(1), "pushed in, the collision is found with the cap too: {pushed}");
}

/// #29845: Enable All Contact checks the bodies of every component against each other. A body
/// made in the root is in no component, so it was left out with no word: here a block in the root
/// that a part's block passes through read "no collision". It is still not checked, but the reply
/// names it (no occurrence, code `not_in_component`). A contact set that names its occurrences
/// leaves the root body out by definition and says nothing about it.
#[test]
fn contact_all_names_a_body_in_no_component() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new", "body_name": "Loose"}));
    run(&mut s, "component.create", json!({"name": "Part", "parent": "root", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 5, 5], "operation": "new", "body_name": "Inside"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Other", "parent": "root", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new", "body_name": "Apart"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "contact.enable_all", json!({}));
    let r = run(&mut s, "contact.check", json!({}));
    assert_eq!(r["collisions"].as_array().map(Vec::len), Some(0), "the parts are apart: {r}");
    let unchecked = r["unchecked"].as_array().unwrap_or_else(|| panic!("the root body is named: {r}"));
    assert_eq!(unchecked.len(), 1, "{r}");
    assert_eq!(
        (&unchecked[0]["occurrence"], &unchecked[0]["body"], &unchecked[0]["code"]),
        (&json!(""), &json!("Loose"), &json!("not_in_component")),
        "{r}"
    );
    // A set naming its occurrences: the root body is not a member, and nothing is said of it.
    run(&mut s, "contact.disable_all", json!({}));
    run(&mut s, "contact.create", json!({"occurrences": ["Part:1", "Other:1"]}));
    let r = run(&mut s, "contact.check", json!({}));
    assert!(r.get("unchecked").is_none(), "{r}");
}

#[test]
fn contact_uses_preserved_body_placements_after_component_reassignment() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Transferred"}));
    let component = run(&mut s, "component.create", json!({"name": "Carrier", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Transferred"], "component": component["component"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let probe = run(&mut s, "component.create", json!({"name": "Probe"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [5, 0, 0]}));
    run(&mut s, "contact.create", json!({"occurrences": [component["occurrence"], probe["occurrence"]]}));
    let collisions = run(&mut s, "contact.check", json!({}));
    assert_eq!(collisions["collisions"].as_array().map(Vec::len), Some(1), "body stayed at x=0: {collisions}");
    run(&mut s, "occurrence.move", json!({"occurrence": probe["occurrence"], "translate": [100, 0, 0]}));
    let collisions = run(&mut s, "contact.check", json!({}));
    assert_eq!(collisions["collisions"].as_array().map(Vec::len), Some(0), "probe moved away: {collisions}");
}

#[test]
fn automatic_explode_centres_follow_reassigned_bodies() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Transferred"}));
    let component = run(&mut s, "component.create", json!({"name": "Carrier", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "translate": [100, 0, 0]}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Transferred"], "component": component["component"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Neighbour"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0]}));
    let exploded = run(&mut s, "explode.create", json!({"scale": 1}));
    let moves = exploded["moves"].as_array().unwrap();
    let carrier = moves.iter().find(|m| m["occurrence"] == component["occurrence"]).unwrap();
    assert!((carrier["translate"][0].as_f64().unwrap() + 10.0).abs() < 1e-6, "{exploded}");
}

#[test]
fn motion_study_plays_and_exports() {
    let mut s = rail();
    let r = run(&mut s, "motion.study", json!({"name": "Push", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 10], [100, -5]]}]}));
    assert_eq!(r["keys"], 1);
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50}));
    assert!((b_x(&s) - 12.5).abs() < 1e-6, "{}", b_x(&s));
    // With contact, the end of the study stops at touching.
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    let r = run(&mut s, "motion.play", json!({"study": "Push", "step": 100}));
    assert!(r["stopped_by_contact"].is_object() && (b_x(&s) - 10.0).abs() < 2e-3, "{r}");
    // Export: positions per sample; the design keeps its joint value.
    run(&mut s, "motion.play", json!({"study": "Push", "step": 0}));
    let before = s.doc.clone();
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 5}));
    assert_eq!(*s.doc, *before);
    let rows = e["samples"].as_array().cloned().unwrap_or_default();
    assert_eq!(rows.len(), 5);
    let bx = |row: &Value| {
        let p = row["positions"].as_array().and_then(|a| a.iter().find(|p| p["occurrence"] == "B:1")).cloned().unwrap_or_default();
        p["pose"]["origin"][0].as_f64().unwrap_or(f64::NAN)
    };
    // The B occurrence's origin moves by the slider value (it starts at 0 offset with value 0 at 10 mm… so 10 → −5).
    assert!((bx(&rows[1]) - bx(&rows[0]) + 3.75).abs() < 1e-6, "{e}");
    assert!(rows[4]["stopped_by_contact"].is_object());
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-motion-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("push.csv");
    run(&mut s, "motion.export", json!({"study": "Push", "samples": 3, "path": csv.to_string_lossy()}));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with("step,occurrence,x,y,z") && text.lines().count() == 1 + 3 * 2, "{text}");
    // For an agent (#205) the export lands only inside its folders.
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        run(&mut s, "motion.export", json!({"study": "Push", "samples": 2, "path": root.join("in.json").to_string_lossy()}));
        let e = s.execute("motion.export", &json!({"study": "Push", "samples": 2, "path": dir.join("out.json").to_string_lossy()})).unwrap_err();
        assert!(e.to_string().contains("outside the folders this agent may use"), "{e}");
    });
    assert!(root.join("in.json").exists() && !dir.join("out.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(s.execute("motion.study", &json!({"keys": [{"joint": "Rail", "index": 3, "points": [[0, 1]]}]})).is_err());
    run(&mut s, "motion.delete", json!({"study": "Push"}));
    assert_eq!(run(&mut s, "motion.list", json!({}))["studies"].as_array().map(Vec::len), Some(0));
}

/// `motion.play` with `preview` only shows a step, as a joint drag shows its frames: the design and
/// its history stay as they are, the step's moves are the drag preview over the world the first
/// previewed step began on, and they are the moves a play without `preview` applies, which ends
/// the preview.
#[test]
fn motion_play_preview_shows_a_step_without_changing_the_design() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 10], [100, -5]]}]}));
    let design = s.doc.clone();
    let undo = s.undo.len();
    let b = occ(&s, "B");
    let r = run(&mut s, "motion.play", json!({"study": "Push", "step": 50, "preview": true}));
    assert!(r["moved"] == true && r["positions"].as_array().is_some_and(Vec::is_empty), "{r}");
    assert!(std::sync::Arc::ptr_eq(&s.doc, &design) && s.undo.len() == undo, "a preview changes neither the design nor its history");
    assert!(s.play_preview.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(&p.design, &design)));
    let shown = s.drag_moves().get(&b).copied().expect("B is shown moved");
    // A later step is shown over the same world, with the same design.
    let world = s.play_preview.as_ref().map(|p| p.world.clone()).unwrap();
    run(&mut s, "motion.play", json!({"study": "Push", "step": 20, "preview": true}));
    assert!(std::sync::Arc::ptr_eq(&s.doc, &design) && s.undo.len() == undo);
    assert!(s.play_preview.as_ref().is_some_and(|p| std::sync::Arc::ptr_eq(&p.world, &world)), "the steps share the world they began on");
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50, "preview": true}));
    // The step shown is the step a play applies; applying it ends the preview.
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50}));
    let applied = s.doc.occurrences.iter().find(|o| o.id == b).map(|o| o.transform).unwrap();
    assert!(shown.iter().flatten().zip(applied.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9), "{shown:?} vs {applied:?}");
    assert!((b_x(&s) - 12.5).abs() < 1e-6, "{}", b_x(&s));
    assert!(s.play_preview.is_none() && s.drag_moves().is_empty() && s.undo.len() == undo + 1, "applying a step ends the preview");
}

/// A part an exploded view shows apart keeps the view's shift in a previewed step, as it does in
/// an applied one (#25873): B shown 50 mm up is previewed 50 mm up where the step puts it, not
/// back on the rail, so applying the step moves nothing that was shown.
#[test]
fn motion_play_preview_keeps_an_exploded_views_shift() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 10], [100, -5]]}]}));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    let b = occ(&s, "B");
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50, "preview": true}));
    let shown = s.drag_moves().get(&b).copied().expect("B is shown moved");
    let design = s.doc.occurrences.iter().find(|o| o.id == b).map(|o| o.transform).unwrap();
    assert!((shown[3][2] - design[3][2] - 50.0).abs() < 1e-9, "shown 50 mm over the design: {shown:?} vs {design:?}");
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50}));
    let applied = s.pending_moves.get(&b).copied().expect("the applied step keeps B shown apart");
    assert!(shown.iter().flatten().zip(applied.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-9), "{shown:?} vs {applied:?}");
}

/// A study keying a suppressed joint moves nothing there, and leaves the joint as it was: its
/// value and the expression it follows. Playing it stored the keyed value, so the part jumped to
/// it when the joint was unsuppressed, as a drive of a suppressed joint once did (#9742).
#[test]
fn a_study_leaves_a_suppressed_joint_as_it_was() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "10 mm"}));
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": ["gap"], "name": "Rail"}));
    assert!((b_x(&s) - 20.0).abs() < 1e-6, "{}", b_x(&s));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 30]]}]}));
    run(&mut s, "joint.edit", json!({"joint": "Rail", "suppressed": true}));
    let rail =
        |s: &Session| s.doc.assembly.joints.iter().find(|j| j.name == "Rail").map(|j| (j.values.clone(), j.exprs.value(0).map(|e| e.to_string())));
    let before = rail(&s);
    let r = run(&mut s, "motion.play", json!({"study": "Push", "step": 10, "quiet": true}));
    assert_eq!(r["moved"], false, "{r}");
    assert_eq!(r["unmoved"][0]["reason"], "Rail is suppressed", "{r}");
    assert_eq!(rail(&s), before, "playing the study changed the suppressed joint");
    // Sweeping it, which drives it the same way, is refused with the reason.
    for (cmd, p) in [("joint.sweep", json!({"joint": "Rail", "from": 10, "to": 30, "apply": true})), ("joint.find_limits", json!({"joint": "Rail"}))]
    {
        let e = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(e.contains("Rail is suppressed"), "{cmd}: {e}");
    }
    run(&mut s, "joint.edit", json!({"joint": "Rail", "suppressed": false}));
    assert!((b_x(&s) - 20.0).abs() < 1e-6, "unsuppressed, B jumped to {}", b_x(&s));
    // Unsuppressed, the study moves it.
    run(&mut s, "motion.play", json!({"study": "Push", "step": 10}));
    assert!((b_x(&s) - 40.0).abs() < 1e-6, "{}", b_x(&s));
}

/// A part kept at the mirror image of a moving part follows it through a study wherever the study
/// is sampled, as it does when the study is played. B slides 20 mm along x, and its mirror image
/// across XZ slides with it: exported, traced, plotted and previewed, it used to stay put.
#[test]
fn a_mirror_image_follows_its_part_through_a_study_everywhere() {
    let mut s = rail();
    let r = run(&mut s, "component.mirror", json!({"components": ["B"], "plane": "XZ"}));
    let mirror = r["mirrored"][0]["occurrence"].as_u64().unwrap();
    let name = s.doc.occurrences.iter().find(|o| o.id == mirror).map(|o| o.name.clone()).unwrap();
    // A corner of the image: B's (25, 5, 5) reflected.
    let at = super::world_point(&s, mirror, Vec3::new(25.0, 5.0, 5.0));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 30]]}]}));
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6, "{what}: {got}, want {want}");

    let exported = run(&mut s, "motion.export", json!({"study": "Push"}));
    let x = |k: usize, n: &str| {
        exported["samples"][k]["positions"].as_array().and_then(|p| p.iter().find(|q| q["occurrence"] == n)).map(|q| q["pose"]["origin"][0].clone())
    };
    let (b0, b1) = (x(0, "B:1").and_then(|v| v.as_f64()).unwrap(), x(10, "B:1").and_then(|v| v.as_f64()).unwrap());
    let (m0, m1) = (x(0, &name).and_then(|v| v.as_f64()).unwrap(), x(10, &name).and_then(|v| v.as_f64()).unwrap());
    near(b1 - b0, 20.0, "exported B");
    near(m1 - m0, 20.0, "exported mirror image");

    let point = json!([at.x, at.y, at.z]);
    let traced = run(&mut s, "motion.trace", json!({"occurrence": mirror, "point": point, "study": "Push"}));
    let last = traced["points"].as_array().and_then(|p| p.last()).cloned().unwrap();
    near(last[0].as_f64().unwrap(), at.x + 20.0, "traced");
    let plotted = run(&mut s, "motion.plot", json!({"study": "Push", "occurrence": mirror, "point": point}));
    near(plotted["point"]["position"][10][0].as_f64().unwrap(), at.x + 20.0, "plotted");

    run(&mut s, "motion.play", json!({"study": "Push", "step": 10, "preview": true}));
    assert!(s.drag_moves().contains_key(&mirror), "the preview shows the image moved");
    run(&mut s, "motion.play", json!({"study": "Push", "step": 10}));
    near(super::world_point(&s, mirror, Vec3::new(25.0, 5.0, 5.0)).x, at.x + 20.0, "played");
}

/// A placement's name in a motion CSV is one field, whatever it holds (#12728). A comma is kept in
/// quotes, where it used to become a space; a quote or a line break no longer splits the row; and a
/// name that a spreadsheet would run as a formula opens as text.
#[test]
fn a_motion_csv_keeps_each_placement_name_in_its_field() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 10], [100, -5]]}]}));
    run(&mut s, "component.rename", json!({"component": "B", "name": "=B, \"x\"\ny"}));
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-motion-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("names.csv");
    run(&mut s, "motion.export", json!({"study": "Push", "samples": 2, "path": csv.to_string_lossy()}));
    let text = std::fs::read_to_string(&csv).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(text.contains(",A:1,") && text.contains(",\"'=B, \"\"x\"\"\ny:1\","), "{text}");
    // A header, a row for each placement at each of the two samples, and the line break in each of B's rows.
    assert_eq!(text.matches('\n').count(), 1 + 2 * 2 + 2, "{text}");
}

/// Regression (#9741): `motion.study` takes degrees for angle keys, so `motion.list` must give
/// the keys back in those same units — feeding a listed study straight back to `motion.study`
/// must not turn a 90° key into 1.57°.
#[test]
fn motion_list_round_trips_key_units_through_motion_study() {
    let hinge_deg = |s: &mut Session| {
        run(s, "joint.list", json!({}))["joints"]
            .as_array()
            .and_then(|a| a.iter().find(|j| j["name"] == "Hinge").cloned())
            .and_then(|j| j["values"][0]["value"].as_f64())
            .unwrap_or(f64::NAN)
    };
    let mut s = hinged_plates(0.0);
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    run(&mut s, "motion.play", json!({"study": "Turn", "step": 10}));
    assert!((hinge_deg(&mut s) - 90.0).abs() < 1e-6, "playing step 10 gave {}°", hinge_deg(&mut s));
    let listed = run(&mut s, "motion.list", json!({}));
    let key = &listed["studies"][0]["keys"][0];
    assert_eq!(key["joint_name"], "Hinge");
    assert_eq!(key["unit"], "deg");
    assert!((key["points"][1][1].as_f64().unwrap_or(f64::NAN) - 90.0).abs() < 1e-6, "{listed}");
    // The listed keys go back to `motion.study` unchanged and the study still plays 90°.
    let keys = listed["studies"][0]["keys"].clone();
    run(&mut s, "motion.study", json!({"study": "Turn", "keys": keys}));
    run(&mut s, "motion.play", json!({"study": "Turn", "step": 0}));
    run(&mut s, "motion.play", json!({"study": "Turn", "step": 10}));
    assert!((hinge_deg(&mut s) - 90.0).abs() < 1e-6, "the round-tripped study played {}°", hinge_deg(&mut s));
}

#[test]
fn automatic_explode_preview_matches_saved_views_at_each_scale() {
    let mut s = rail();
    run(&mut s, "explode.create", json!({"name": "__preview", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": "__preview"}));
    let doc = s.doc.clone();
    let pending = s.pending_moves.clone();
    let undo = s.undo.len();
    let preview = s.prepare_automatic_explode().unwrap();
    for scale in [0.0, 0.125, 1.0, 2.0] {
        let mut copy = s.scratch();
        let saved = run(&mut copy, "explode.create", json!({"scale": scale}));
        run(&mut copy, "explode.show", json!({"view": saved["view"]}));
        assert_eq!(preview.placements(scale).unwrap(), copy.pending_moves, "scale {scale}");
    }
    assert!(std::sync::Arc::ptr_eq(&s.doc, &doc));
    assert_eq!(s.pending_moves, pending);
    assert_eq!(s.undo.len(), undo);
}

#[test]
fn automatic_explode_separates_nested_siblings_and_previews_the_saved_moves() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame"}));
    for (name, x) in [("Left", 0), ("Right", 40)] {
        run(&mut s, "component.create", json!({"name": name, "parent": "Frame"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let frame = occ(&s, "Frame");
    run(&mut s, "occurrence.ground", json!({"occurrence": frame, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": frame, "space": "world", "axis": [0, 0, 1], "angle": "90 deg"}));
    let before = s.doc.occurrences.clone();
    let preview = s.prepare_automatic_explode().unwrap();
    for scale in [0.0, 0.5, 1.0, 2.0] {
        let saved = run(&mut s, "explode.create", json!({"scale": scale}));
        let moves = saved["moves"].as_array().unwrap();
        assert_eq!(moves.len(), 2, "{saved}");
        for (name, y) in [("Left", -20.0 * scale), ("Right", 20.0 * scale)] {
            let item = moves.iter().find(|item| item["occurrence"] == occ(&s, name)).unwrap();
            let t = &item["translate"];
            assert!(t[0].as_f64().unwrap().abs() < 1e-6, "{item}");
            assert!((t[1].as_f64().unwrap() - y).abs() < 1e-6, "{item}");
            assert!(t[2].as_f64().unwrap().abs() < 1e-6, "{item}");
        }
        run(&mut s, "explode.show", json!({"view": saved["view"]}));
        assert_eq!(preview.placements(scale).unwrap(), s.pending_moves);
        assert_eq!(s.doc.occurrences, before);
        run(&mut s, "explode.show", json!({"view": null}));
    }
}

/// A STEP round trip places both parts below the imported assembly's single wrapper.
#[test]
fn automatic_explode_separates_parts_in_an_imported_step_assembly() {
    let dir = out_dir("explode-step-assembly");
    let path = dir.join("demo-assembly.step").to_string_lossy().into_owned();
    let mut source = Session::default();
    for (name, x) in [("Left", 0), ("Right", 40)] {
        run(&mut source, "component.activate", json!({"component": "root"}));
        run(&mut source, "component.create", json!({"name": name}));
        run(&mut source, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut source, "component.activate", json!({"component": "root"}));
    run(&mut source, "file.export_step", json!({"path": path}));

    let mut s = Session::default();
    let imported = run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(imported["subcomponents"], 2, "{imported}");
    assert_eq!(s.doc.occurrences.iter().filter(|o| o.parent == 0).count(), 1);
    assert_eq!(s.doc.occurrences.len(), 3);
    let before = s.doc.occurrences.clone();
    let spec = crate::cmd::find_command("explode.create").unwrap();
    for component in [imported["component"].clone(), json!("root")] {
        run(&mut s, "component.activate", json!({"component": component}));
        assert!(spec.info(&s).enabled);
        let preview = s.prepare_automatic_explode().unwrap();
        let saved = run(&mut s, "explode.create", json!({}));
        let moves = saved["moves"].as_array().unwrap();
        assert_eq!(moves.len(), 2, "{saved}");
        // The box centres are at x = 5 and 45 mm, with mean x = 25 mm.
        for (name, x) in [("Left", -20.0), ("Right", 20.0)] {
            let item = moves.iter().find(|item| item["occurrence"] == occ(&s, name)).unwrap();
            let t = &item["translate"];
            assert!((t[0].as_f64().unwrap() - x).abs() < 1e-6, "{item}");
            assert!(t[1].as_f64().unwrap().abs() < 1e-6 && t[2].as_f64().unwrap().abs() < 1e-6, "{item}");
        }
        run(&mut s, "explode.show", json!({"view": saved["view"]}));
        assert_eq!(preview.placements(1.0).unwrap(), s.pending_moves);
        assert_eq!(s.doc.occurrences, before);
        run(&mut s, "explode.show", json!({"view": null}));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn exploded_views_show_without_changing_the_design() {
    let mut s = rail();
    let before = s.doc.occurrences.clone();
    let r = run(&mut s, "explode.create", json!({"name": "Apart", "scale": 1}));
    assert_eq!(r["moves"].as_array().map(Vec::len), Some(2), "{r}");
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    // Centres at x 5 and 25 → middle 15: each moves 10 mm further out.
    let bb = |s: &mut Session, b: &str| run(s, "inspect.measure", json!({"bodies": [b]}))["bodies"][0]["bbox"]["min"][0].as_f64().unwrap_or(f64::NAN);
    let names: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
    assert!((bb(&mut s, &names[0]) + 10.0).abs() < 1e-6, "{names:?}");
    assert!((bb(&mut s, &names[1]) - 30.0).abs() < 1e-6);
    assert_eq!(s.doc.occurrences, before, "shown only");
    // The design's placements are not the view's: the properties report where the design
    // places B, and Capture Position has nothing of the view's to keep (it stays shown).
    let b_id = occ(&s, "B");
    let centre =
        |s: &mut Session| run(s, "occurrence.properties", json!({"occurrence": b_id}))["total"]["center_of_mass"][0].as_f64().unwrap_or(f64::NAN);
    run(&mut s, "explode.show", json!({"view": null}));
    let placed = centre(&mut s);
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    assert!((centre(&mut s) - placed).abs() < 1e-9, "{} shown, {placed} placed", centre(&mut s));
    assert_eq!(run(&mut s, "component.capture_position", json!({}))["captured"], 0);
    assert_eq!(s.doc.occurrences, before, "the exploded view is never captured");
    assert!((bb(&mut s, &names[1]) - 30.0).abs() < 1e-6, "still shown");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(bb(&mut s, &names[0]).abs() < 1e-6);
    run(&mut s, "explode.create", json!({"name": "Hand", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": "Hand"}));
    assert!(
        (run(&mut s, "inspect.measure", json!({"bodies": [names[1]]}))["bodies"][0]["bbox"]["min"][2].as_f64().unwrap_or(0.0) - 50.0).abs() < 1e-6
    );
    let list = run(&mut s, "explode.list", json!({}));
    assert_eq!(list["views"].as_array().map(Vec::len), Some(2));
    // The list says which view is shown, so a view switch can mark it (#26898).
    assert_eq!(list["shown"], list["views"][1]["id"], "{list}");
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    let list = run(&mut s, "explode.list", json!({}));
    assert_eq!(list["shown"], list["views"][0]["id"], "{list}");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(run(&mut s, "explode.list", json!({}))["shown"].is_null());
    run(&mut s, "explode.show", json!({"view": "Hand"}));
    run(&mut s, "explode.delete", json!({"view": "Hand"}));
    assert!(run(&mut s, "explode.list", json!({}))["shown"].is_null(), "a deleted view is not shown");
}

/// Two 20 mm boxes, A at x 0..20 and B at x 20..40, with the exploded view "Spread" shown: A at
/// x -10..10, B at x 30..50.
fn spread_pair() -> Session {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "activate": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0, 0], "body_name": format!("{name}1")}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Spread"}));
    run(&mut s, "explode.show", json!({"view": "Spread"}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: the view shows B at x 30");
    s
}

fn min_x(s: &mut Session, body: &str) -> f64 {
    run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0]["bbox"]["min"][0].as_f64().unwrap_or(f64::NAN)
}

/// The design's own placement of occurrence `id` (its translation in x and y), not where it is shown.
fn design_xy(s: &Session, id: u64) -> (f64, f64) {
    s.doc.occurrences.iter().find(|o| o.id == id).map_or((f64::NAN, f64::NAN), |o| (o.transform[3][0], o.transform[3][1]))
}

fn occurrence_name(s: &Session, component: &str) -> String {
    let id = occ(s, component);
    s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_default()
}

/// Runs `command` and expects the exploded view's refusal naming occurrence `of`, with the
/// design and what is shown left as they were.
fn refused_as_exploded(s: &mut Session, command: &str, params: Value, of: &str) {
    let (doc, pending) = (s.doc.to_json(), s.pending_moves.clone());
    let error = s.execute(command, &params).err().map(|e| e.to_string()).unwrap_or_default();
    let want = format!("`{}` is shown in the exploded view `Spread`: show it assembled (explode.show with no view) first", occurrence_name(s, of));
    assert!(error.contains(&want), "{command} {params}: {error}");
    assert_eq!(s.doc.to_json(), doc, "{command}: the design is unchanged");
    assert_eq!(s.pending_moves, pending, "{command}: still shown as it was");
}

/// A sketch on a face of a part an exploded view shows apart is refused, as Pattern and Mirror
/// refuse such a part: the view's placement is never written into the design, so hiding the view,
/// saving and reopening all have B back at x 20, and the same face can be sketched on then
/// (#31065).
#[test]
fn a_sketch_on_a_face_an_exploded_view_moves_is_refused_and_moves_nothing() {
    let mut s = spread_pair();
    for plane in [json!({"face": [50, 10, 10]}), json!({"face": [50, 10, 10], "fixed": true})] {
        refused_as_exploded(&mut s, "sketch.create", json!({"plane": plane}), "B");
    }
    refused_as_exploded(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}, "activate_part": true}), "B");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(min_x(&mut s, "A1").abs() < 1e-6);
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "B back with A: {}", min_x(&mut s, "B1"));
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [40, 10, 10]}}))["sketch"].as_u64().unwrap_or(0);
    run(&mut s, "sketch.finish", json!({}));
    let origin = s.model.state().sketch(sketch).map(|r| r.plane.origin.x).unwrap_or(f64::NAN);
    assert!((origin - 40.0).abs() < 1e-6, "on B's outer face once assembled: {origin}");
    let path = std::env::temp_dir().join(format!("explode-sketch-{}.solidcraft", std::process::id()));
    run(&mut s, "file.save", json!({"path": path}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path}));
    let _ = std::fs::remove_file(&path);
    assert!((min_x(&mut reopened, "B1") - 20.0).abs() < 1e-6, "saved with B in place: {}", min_x(&mut reopened, "B1"));
}

/// The component the sketch would be made in counts too: with A active, which the view moves, a
/// face of B or of a part the view leaves alone is refused; with the root active, a face of a part
/// the view leaves alone is taken as without a view (#31065).
#[test]
fn a_face_pick_with_an_exploded_author_is_refused() {
    let mut s = spread_pair();
    run(&mut s, "component.activate", json!({"component": "A"}));
    refused_as_exploded(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}), "B");

    let mut s = spread_pair();
    run(&mut s, "explode.create", json!({"name": "Only A", "moves": [{"occurrence": "A", "translate": [-10, 0, 0]}]}));
    run(&mut s, "explode.show", json!({"view": "Only A"}));
    run(&mut s, "component.activate", json!({"component": "A"}));
    let (doc, pending) = (s.doc.to_json(), s.pending_moves.clone());
    let error = s.execute("sketch.create", &json!({"plane": {"face": [40, 10, 10]}})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains(&format!("`{}` is shown in the exploded view `Only A`", occurrence_name(&s, "A"))), "{error}");
    assert_eq!((s.doc.to_json(), &s.pending_moves), (doc, &pending));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let before = s.doc.occurrences.clone();
    run(&mut s, "sketch.create", json!({"plane": {"face": [40, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.occurrences, before, "a face the view leaves alone is taken, nothing captured");
}

/// An Offset Plane on B's face, with B shown apart, is refused, with a `through` point and with
/// an offset (#31065). The refusal goes by the base face: a `through` point on B with the base on
/// a part the view leaves alone is not refused.
#[test]
fn an_offset_plane_on_an_exploded_part_is_refused() {
    let mut s = spread_pair();
    refused_as_exploded(
        &mut s,
        "construct.plane.offset",
        json!({"base": {"face": [50, 10, 10]}, "through": {"vertex": [30, 0, 0]}, "name": "Through"}),
        "B",
    );
    refused_as_exploded(&mut s, "construct.plane.offset", json!({"base": {"face": [50, 10, 10]}, "offset": 2, "name": "Off"}), "B");
    // The refusal goes by the base face: with the base on A, which "Only B" leaves alone, a
    // `through` point on B as shown is taken (and resolved where the design has the parts).
    let mut s = spread_pair();
    run(&mut s, "explode.create", json!({"name": "Only B", "moves": [{"occurrence": "B", "translate": [10, 0, 0]}]}));
    run(&mut s, "explode.show", json!({"view": "Only B"}));
    let before = s.doc.occurrences.clone();
    run(&mut s, "construct.plane.offset", json!({"base": {"face": [10, 10, 20]}, "through": {"vertex": [30, 0, 0]}, "name": "Through B"}));
    assert_eq!(s.doc.occurrences, before);
}

/// The other commands that attach to a picked face, each on B's face with "Spread" shown: each is
/// refused and leaves the design as it was (#31065).
#[test]
fn other_face_picks_on_an_exploded_part_are_refused() {
    let mut s = spread_pair();
    let sketch = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap_or(0);
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [5, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [-40, 0, 0], "body_name": "R"}));
    run(&mut s, "explode.show", json!({"view": "Spread"}));
    let face = json!({"face": [50, 10, 10]});
    refused_as_exploded(&mut s, "sketch.redefine", json!({"sketch": sketch, "plane": face}), "B");
    refused_as_exploded(
        &mut s,
        "construct.plane.at_angle",
        json!({"base": face, "axis": {"origin": [40, 0, 20], "dir": [0, 1, 0]}, "angle": 30, "name": "Turned"}),
        "B",
    );
    refused_as_exploded(&mut s, "solid.mirror", json!({"bodies": ["R"], "plane": face}), "B");
    run(&mut s, "component.activate", json!({"component": "B"}));
    refused_as_exploded(&mut s, "solid.extrude", json!({"face": [50, 10, 10], "distance": 5, "operation": "new"}), "B");

    // Frame End Cap on the open end of a member in a component the view moves.
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "F", "activate": true}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Line"}));
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [300, 0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let tube = json!({"kind": "rect_tube", "width": 40, "height": 40, "wall": 3});
    run(&mut s, "frame.member", json!({"sketch": "Line", "profile": tube, "body_name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "G", "activate": true}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 100, 0], "body_name": "G1"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Up", "moves": [{"occurrence": "F", "translate": [0, 0, 100]}]}));
    run(&mut s, "explode.show", json!({"view": "Up"}));
    let end = s.model.state().body("Rail").and_then(|b| {
        (0..b.body.face_count()).find(|i| b.body.planar_face(*i).is_some_and(|pl| pl.normal().x > 0.999 && (pl.origin.x - 300.0).abs() < 1e-6))
    });
    let doc = s.doc.to_json();
    let error = s
        .execute("frame.end_cap", &json!({"faces": [{"face": [300, 18.5, 100], "body": "Rail", "index": end}], "thickness": 6}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(error.contains(&format!("`{}` is shown in the exploded view `Up`", occurrence_name(&s, "F"))), "{error}");
    assert_eq!(s.doc.to_json(), doc);
}

/// A view brought back by Undo (show Spread, an edit, show assembled, Undo) is shown again as the
/// view, `Session::exploded` included: a sketch on B's face is refused, the backstop (`capture_positions`, with B active) writes nothing, and B is back
/// at x 20 once assembled (#31065).
#[test]
fn a_sketch_on_a_view_brought_back_by_undo_is_refused() {
    let mut s = spread_pair_back_by_undo();
    assert_eq!(s.exploded, s.pending_moves, "Undo gives the view back as shown");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.pending_moves.is_empty() && s.exploded.is_empty(), "Redo shows it assembled again");
    run(&mut s, "edit.undo", json!({}));
    assert!(!s.exploded.is_empty() && s.exploded == s.pending_moves, "and Undo the view again");
    refused_as_exploded(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}), "B");

    run(&mut s, "component.activate", json!({"component": "B"}));
    let (doc, pending) = (s.doc.to_json(), s.pending_moves.clone());
    let xy = solidcraft_doc::PlaneRef::Origin { name: "XY".into() };
    let error = crate::cmd::sketch::face::capture_positions(&mut s, &xy).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("is shown in the exploded view `Spread`"), "{error}");
    assert_eq!((s.doc.to_json(), &s.pending_moves), (doc, &pending), "nothing written");
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "B back with A: {}", min_x(&mut s, "B1"));
}

/// The spread pair with Spread shown, then an edit, the design shown assembled, and Undo: Undo
/// gives the shown view back as it was, `Session::exploded` included.
fn spread_pair_back_by_undo() -> Session {
    let mut s = spread_pair();
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 40, 0], "body_name": "Extra"}));
    run(&mut s, "explode.show", json!({"view": null}));
    run(&mut s, "edit.undo", json!({}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: Undo shows Spread again");
    s
}

/// A checkpoint taken with a view shown gives the view back as the view when restored: a sketch
/// on B's face is refused, and B is at x 20 once assembled (#31065).
#[test]
fn a_checkpoint_restored_gives_a_shown_view_back_as_the_view() {
    let mut s = spread_pair();
    let checkpoint = run(&mut s, "edit.checkpoint", json!({}))["checkpoint"].clone();
    run(&mut s, "explode.show", json!({"view": null}));
    run(&mut s, "edit.restore_checkpoint", json!({"checkpoint": checkpoint}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: the checkpoint shows Spread again");
    refused_as_exploded(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}), "B");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "B back with A: {}", min_x(&mut s, "B1"));
}

/// Cancel of Assemble mode begun with a view shown gives the view back as the view: a sketch on
/// B's face is refused, and B is at x 20 once assembled (#31065).
#[test]
fn assemble_cancel_gives_a_shown_view_back_as_the_view() {
    let mut s = spread_pair();
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "explode.show", json!({"view": null}));
    run(&mut s, "assemble.cancel", json!({}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: Cancel shows Spread again");
    refused_as_exploded(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}), "B");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "B back with A: {}", min_x(&mut s, "B1"));
}

/// A redefine whose trial solve moves a part the shown view moves keeps the view's record of it:
/// A's box made 5 mm longer pushes B along the rail, B stays shown 50 mm up, and a sketch on B's
/// face is still refused (#31065).
#[test]
fn a_redefine_that_moves_a_shown_part_keeps_it_shown_only() {
    let mut s = rail();
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    let first = s.doc.features.first().map(|f| f.id).unwrap_or(0);
    run(
        &mut s,
        "timeline.redefine",
        json!({"feature": first, "command": "solid.box", "params": {"length": 15, "width": 10, "height": 10, "corner": [0, 0, 0]}}),
    );
    let b = occ(&s, "B");
    let shown = s.pending_moves.get(&b).copied().unwrap_or_default();
    assert!((shown[3][0] - 5.0).abs() < 1e-6 && (shown[3][2] - 50.0).abs() < 1e-6, "premise: B pushed 5 mm and still shown up: {shown:?}");
    let (doc, pending) = (s.doc.to_json(), s.pending_moves.clone());
    let error = s.execute("sketch.create", &json!({"plane": {"face": [30, 5, 60]}})).err().map(|e| e.to_string()).unwrap_or_default();
    // Which view the message names is found by exact equality with the view's placement, which
    // the solve's rounding may miss; the refusal itself does not depend on it.
    assert!(error.contains("is shown in") && error.contains("show it assembled (explode.show with no view) first"), "{error}");
    assert_eq!((s.doc.to_json(), &s.pending_moves), (doc, &pending));
}

/// Revert Position takes a shown view away with the moves: a move of the user's own made after it,
/// exactly onto the view's placement of B, is the user's, so a sketch on B is made and the move
/// captured (#31065).
#[test]
fn a_move_after_revert_position_onto_a_views_placement_is_ones_own() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    let views_placement = s.pending_moves.get(&b).copied();
    run(&mut s, "component.revert_position", json!({}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "premise: Revert Position shows B in place");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [10, 0, 0], "capture": false}));
    assert_eq!(s.pending_moves.get(&b).copied(), views_placement, "premise: the move lands exactly on the view's placement");
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(!s.moved_uncaptured(), "the move is captured with the sketch");
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "B where the user moved it: {}", min_x(&mut s, "B1"));
}

/// With a view shown, a move of B that is captured, then one that is not, is the user's: the
/// second lands where the view alone would show B, and a sketch on B's face is made and captures
/// it. The move is captured with the move itself or by Capture Position afterwards (#31065).
#[test]
fn a_move_after_a_captured_one_with_a_view_shown_is_ones_own() {
    for capture_position in [false, true] {
        let mut s = spread_pair();
        let b = occ(&s, "B");
        run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [5, 0, 0], "capture": !capture_position}));
        if capture_position {
            run(&mut s, "component.capture_position", json!({}));
        }
        run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [5, 0, 0], "capture": false}));
        assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: B moved 10 in all, at x 30: {}", min_x(&mut s, "B1"));
        run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}));
        run(&mut s, "sketch.finish", json!({}));
        assert!(!s.moved_uncaptured(), "the move is captured with the sketch");
        run(&mut s, "explode.show", json!({"view": null}));
        assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "B where the user moved it: {}", min_x(&mut s, "B1"));
    }
}

/// With a view shown, moves of B not captured that end exactly where the view shows B are the
/// user's: the last one replaces the view's placement, so a sketch on B's face is made and
/// captures it (#31065).
#[test]
fn moves_not_captured_onto_a_views_placement_are_ones_own() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    let views_placement = s.pending_moves.get(&b).copied();
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 5, 0], "capture": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [10, -5, 0], "capture": false}));
    assert_eq!(s.pending_moves.get(&b).copied(), views_placement, "premise: B ends exactly on the view's placement");
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(design_xy(&s, b), (10.0, 0.0), "the design has B where the user moved it");
    assert!(!s.moved_uncaptured(), "the move is captured with the sketch");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "B where the user moved it: {}", min_x(&mut s, "B1"));
}

/// With a view shown, an Align of B not captured is the user's move, also once a model refresh
/// replays it from where the design has B and so puts it exactly where the view shows B: a sketch
/// on B's face is made and captures the align (#31065).
#[test]
fn an_align_not_captured_onto_a_views_placement_is_ones_own() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.align", json!({"occurrence": b, "from": [40, 0, 0], "to": [50, 0, 0], "capture": false}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 100, 0], "body_name": "Refresh"}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: the refresh replays the align from the design: {}", min_x(&mut s, "B1"));
    let design_x = |s: &Session| s.doc.occurrences.iter().find(|o| o.id == b).map_or(f64::NAN, |o| o.transform[3][0]);
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert!((design_x(&s) - 10.0).abs() < 1e-6, "the align is captured: {}", design_x(&s));
    assert!(!s.moved_uncaptured(), "nothing left uncaptured");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((design_x(&s) - 10.0).abs() < 1e-6 && (min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "B where the align put it: {}", min_x(&mut s, "B1"));
}

/// With the view showing B at x 30, an align not captured that leaves B where it is keeps the
/// placement the view's: Capture Position then leaves B at x 20 once assembled (#31065).
#[test]
fn an_align_not_captured_that_leaves_a_shown_part_in_place_keeps_the_views_placement() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.align", json!({"occurrence": b, "from": [40, 0, 0], "to": [40, 0, 0], "capture": false}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "premise: B stays where the view shows it: {}", min_x(&mut s, "B1"));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "the view's placement is not captured: {}", min_x(&mut s, "B1"));
}

/// With the view showing B at x 30, a captured align that leaves B where it is writes nothing of
/// the view's into the design: B is at x 20 once assembled (#31065).
#[test]
fn a_captured_align_that_leaves_a_shown_part_in_place_keeps_the_design() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.align", json!({"occurrence": b, "from": [40, 0, 0], "to": [40, 0, 0], "capture": true}));
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "the view still shows B at x 30: {}", min_x(&mut s, "B1"));
    run(&mut s, "explode.show", json!({"view": null}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "the view's placement is not captured: {}", min_x(&mut s, "B1"));
}

/// Aligns B, shown by the view at x 30, onto a turned plane through a point of B: in exact
/// numbers B is already on it, and the move left is the rounding of the plane's normal.
fn flush_align_onto_a_turned_plane(capture: bool) -> Session {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    let reply = run(
        &mut s,
        "occurrence.align",
        json!({"occurrence": b, "from": [40.1, 10.3, 7.7], "to_plane": {"origin": [41.4, 6.4, 7.7], "normal": [3, 1, 2]}, "capture": capture}),
    );
    let moved = &reply["world_transform"];
    let row = |r: usize| (0..4).map(|c| moved[r][c].as_f64().unwrap_or(f64::NAN)).collect::<Vec<_>>();
    assert!(row(3)[..3] != [0.0, 0.0, 0.0] && row(3)[..3].iter().all(|v| v.abs() < 1e-9), "premise: only rounding is left: {moved}");
    s
}

/// With the view showing B, a flush align not captured whose move is only rounding keeps the
/// placement the view's: Capture Position then leaves B at x 20 once assembled (#31065).
#[test]
fn a_flush_align_not_captured_with_a_rounding_residue_keeps_the_views_placement() {
    let mut s = flush_align_onto_a_turned_plane(false);
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "explode.show", json!({"view": null}));
    let b = occ(&s, "B");
    let design = s.doc.occurrences.iter().find(|o| o.id == b).map_or([f64::NAN; 4], |o| o.transform[3]);
    assert!(design[..3] == [0.0, 0.0, 0.0], "the design keeps B: {design:?}");
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-9, "B at x 20: {}", min_x(&mut s, "B1"));
}

/// With the view showing B, a captured flush align whose move is only rounding writes nothing of
/// the view's into the design: B is at x 20 once assembled (#31065).
#[test]
fn a_captured_flush_align_with_a_rounding_residue_keeps_the_design() {
    let mut s = flush_align_onto_a_turned_plane(true);
    run(&mut s, "explode.show", json!({"view": null}));
    let b = occ(&s, "B");
    let design = s.doc.occurrences.iter().find(|o| o.id == b).map_or([f64::NAN; 4], |o| o.transform[3]);
    assert!(design[..3] == [0.0, 0.0, 0.0], "the design keeps B: {design:?}");
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-9, "B at x 20: {}", min_x(&mut s, "B1"));
}

/// With no view shown and nothing pending, aligns B from a plane at the origin facing +z onto
/// one whose normal leans 5e-6 rad off -z: a real turn of 5e-6 rad, which is applied. The turn
/// B gets, as the largest change in its rotation entries.
fn a_small_turn_align(capture: bool) -> f64 {
    let mut s = spread_pair();
    run(&mut s, "explode.show", json!({"view": null}));
    let b = occ(&s, "B");
    assert!(!s.pending_moves.contains_key(&b), "premise: nothing pending for B");
    let planes = json!({"from_plane": {"origin": [0, 0, 0], "normal": [0, 0, 1]}, "to_plane": {"origin": [0, 0, 0], "normal": [-0.000005, 0, -1]}});
    run(&mut s, "occurrence.align", json!({"occurrence": b, "from_plane": planes["from_plane"], "to_plane": planes["to_plane"], "capture": capture}));
    let placed = if capture { s.doc.occurrences.iter().find(|o| o.id == b).map(|o| o.transform) } else { s.pending_moves.get(&b).copied() };
    placed.map_or(f64::NAN, |m| {
        (0..3).flat_map(|r| (0..3).map(move |c| (r, c))).map(|(r, c)| (m[r][c] - crate::doc::IDENTITY[r][c]).abs()).fold(0.0, f64::max)
    })
}

/// A real turn of 5e-6 rad (0.005 mm at 1000 mm from the axis) not captured is a pending move:
/// it is below the tolerance a placement's axes are checked with, not rounding.
#[test]
fn a_small_real_turn_not_captured_is_applied() {
    let turn = a_small_turn_align(false);
    assert!((4e-6..6e-6).contains(&turn), "B is turned by 5e-6 rad: {turn}");
}

/// The same turn captured is written into the design.
#[test]
fn a_small_real_turn_captured_is_applied() {
    let turn = a_small_turn_align(true);
    assert!((4e-6..6e-6).contains(&turn), "B is turned by 5e-6 rad: {turn}");
}

/// With A active and shown apart, a sketch on a face of B (which the view leaves alone) with
/// `activate_part` is made in B: A is not where the sketch is made, so it is not refused, and
/// nothing is captured (#31065).
#[test]
fn a_sketch_that_activates_an_unmoved_part_is_made_with_a_shown_part_active() {
    let mut s = spread_pair();
    run(&mut s, "explode.create", json!({"name": "Only A", "moves": [{"occurrence": "A", "translate": [-10, 0, 0]}]}));
    run(&mut s, "explode.show", json!({"view": "Only A"}));
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [40, 10, 10]}, "activate_part": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(min_x(&mut s, "A1").abs() < 1e-6, "A not captured: {}", min_x(&mut s, "A1"));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6, "B in place: {}", min_x(&mut s, "B1"));
}

/// After Undo has given the view back, a move of the user's own and then Capture Position
/// captures that move only: the view's placements stay display only, so the design has A where
/// it was and B moved by y 5 (#31065).
#[test]
fn capture_position_after_undo_gives_a_view_back_keeps_only_ones_own_move() {
    let mut s = spread_pair_back_by_undo();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 5, 0], "capture": false}));
    let error = s.execute("sketch.create", &json!({"plane": {"face": [-10, 10, 10]}})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("show it assembled (explode.show with no view) first"), "{error}");
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!((design_xy(&s, occ(&s, "A")), design_xy(&s, b)), ((0.0, 0.0), (0.0, 5.0)), "the design has B's own move only");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(min_x(&mut s, "A1").abs() < 1e-6, "the view's placement of A is not captured: {}", min_x(&mut s, "A1"));
    let min = run(&mut s, "inspect.measure", json!({"bodies": ["B1"]}))["bodies"][0]["bbox"]["min"].clone();
    let (x, y) = (min[0].as_f64().unwrap_or(f64::NAN), min[1].as_f64().unwrap_or(f64::NAN));
    assert!((x - 20.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6, "B's own move is captured, nothing of the view's: x {x}, y {y}");
}

/// After Undo has given the view back, a move of B's own starts where the design has B, as with
/// the view shown by `explode.show`: a sketch on B's face then captures that move alone (#31065).
#[test]
fn a_move_after_undo_gives_a_view_back_starts_where_the_design_has_the_part() {
    let mut s = spread_pair_back_by_undo();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 5, 0], "capture": false}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [40, 15, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(design_xy(&s, b), (0.0, 5.0), "the design has B's own move, nothing of the view's");
    run(&mut s, "explode.show", json!({"view": null}));
    let min = run(&mut s, "inspect.measure", json!({"bodies": ["B1"]}))["bodies"][0]["bbox"]["min"].clone();
    let (x, y) = (min[0].as_f64().unwrap_or(f64::NAN), min[1].as_f64().unwrap_or(f64::NAN));
    assert!((x - 20.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6, "B's own move is captured, nothing of the view's: x {x}, y {y}");
}

/// With no view shown, a move of the user's own that puts B exactly where a stored view would is
/// the user's move: a sketch on B's face is made and the move captured (#31065).
#[test]
fn a_move_that_matches_a_hidden_views_placement_is_ones_own() {
    let mut s = spread_pair();
    run(&mut s, "explode.show", json!({"view": null}));
    let b = occ(&s, "B");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [10, 0, 0], "capture": false}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [50, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(!s.moved_uncaptured(), "the move is captured with the sketch");
    assert!((min_x(&mut s, "B1") - 30.0).abs() < 1e-6, "B where the user moved it: {}", min_x(&mut s, "B1"));
}

/// A move of B's own that is not captured yet is still captured with the attachment, as without
/// a view: a move made while the view is shown replaces the view's placement of B, so B is no
/// longer where the view alone shows it (B is at y 5, x 20..40) (#31065).
#[test]
fn a_face_attachment_still_captures_a_parts_own_move() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 5, 0], "capture": false}));
    run(&mut s, "sketch.create", json!({"plane": {"face": [40, 15, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "explode.show", json!({"view": null}));
    let min = run(&mut s, "inspect.measure", json!({"bodies": ["B1"]}))["bodies"][0]["bbox"]["min"].clone();
    let (x, y) = (min[0].as_f64().unwrap_or(f64::NAN), min[1].as_f64().unwrap_or(f64::NAN));
    assert!((x - 20.0).abs() < 1e-6 && (y - 5.0).abs() < 1e-6, "B's own move is captured, nothing of the view's: x {x}, y {y}");
    assert!(!s.moved_uncaptured());
}

/// With a move of the user's own beside the shown view, the refusal asks to show the design
/// assembled, which keeps that move: the sketch is then made and the move is still pending
/// (#31065).
#[test]
fn the_exploded_refusal_with_a_move_of_ones_own_asks_to_show_it_assembled() {
    let mut s = spread_pair();
    let b = occ(&s, "B");
    run(&mut s, "occurrence.move", json!({"occurrence": b, "translate": [0, 5, 0], "capture": false}));
    let moved = s.pending_moves.get(&b).copied();
    let error = s.execute("sketch.create", &json!({"plane": {"face": [-10, 10, 10]}})).err().map(|e| e.to_string()).unwrap_or_default();
    let want = format!("`{}` is shown in the exploded view `Spread`: show it assembled (explode.show with no view) first", occurrence_name(&s, "A"));
    assert!(error.contains(&want), "{error}");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(moved.is_some() && s.pending_moves.get(&b).copied() == moved && s.uncaptured_moves().contains_key(&b), "B's own move is kept");
    run(&mut s, "sketch.create", json!({"plane": {"face": [0, 10, 10]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.pending_moves.get(&b).copied(), moved, "B's own move is still pending");
}

/// A part an exploded view lists with no move stands where the design has it: the middle one of
/// three parts in a line, which an automatic view leaves in place. A sketch on it is made as
/// without a view and changes no placement (#31065).
#[test]
fn a_sketch_on_a_part_an_exploded_view_leaves_in_place_is_made() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20), ("C", 40)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "activate": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [x, 0, 0], "body_name": format!("{name}1")}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Auto"}));
    run(&mut s, "explode.show", json!({"view": "Auto"}));
    assert!((min_x(&mut s, "B1") - 20.0).abs() < 1e-6 && min_x(&mut s, "A1") < -1.0, "premise: B stays, A moves out");
    let before = s.doc.occurrences.clone();
    let sketch = run(&mut s, "sketch.create", json!({"plane": {"face": [30, 10, 20]}}))["sketch"].as_u64().unwrap_or(0);
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.occurrences, before, "no placement changes");
    let z = s.model.state().sketch(sketch).map(|r| r.plane.origin.z).unwrap_or(f64::NAN);
    assert!((z - 20.0).abs() < 1e-6, "on B's top face: {z}");
}

/// The same with three 25.4 mm cubes: the automatic view places the middle one at the parts'
/// mean, which carries a rounding residue of about 1e-14 mm. It still stands where the design
/// has it, so the sketch is made, and the residue is not written into the design (#31065).
#[test]
fn a_part_an_exploded_view_leaves_in_place_with_a_rounding_residue_is_taken() {
    let mut s = Session::default();
    for (name, x) in [("A", 0.0), ("B", 25.4), ("C", 50.8)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "activate": true}));
        run(&mut s, "solid.box", json!({"length": 25.4, "width": 25.4, "height": 25.4, "corner": [x, 0, 0], "body_name": format!("{name}1")}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "explode.create", json!({"name": "Auto"}));
    run(&mut s, "explode.show", json!({"view": "Auto"}));
    let before = s.doc.occurrences.clone();
    run(&mut s, "sketch.create", json!({"plane": {"face": [38.1, 12.7, 25.4]}}));
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(s.doc.occurrences, before, "no placement changes, not even by the residue");
    assert!(super::shows_exploded_view(&s), "the view is still shown");
}

/// An exploded view of every one of 100,000 placements is shown, and each refresh keeps its moves
/// of the placements still in the design from one look through it: a look through the design for
/// each move took 10 s of every refresh.
#[test]
fn a_shown_exploded_view_of_every_placement_is_checked_against_the_design_once() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "B"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let b = occ(&s, "B");
    let d = s.doc_mut();
    let seed = d.occurrences.iter().find(|o| o.id == b).unwrap().clone();
    let mut id = d.next_id;
    while d.occurrences.len() < 100_000 {
        let mut o = seed.clone();
        (o.id, o.name) = (id, format!("B:{id}"));
        d.occurrences.push(o);
        id += 1;
    }
    d.next_id = id;
    let view = s.doc_mut().allocate_id().unwrap();
    let moves = s.doc.occurrences.iter().map(|o| (o.id, Vec3::new(0.0, 0.0, 10.0))).collect();
    s.doc_mut().assembly.exploded.push(solidcraft_doc::motion::ExplodedView { id: view, name: "Apart".into(), moves });
    run(&mut s, "explode.show", json!({"view": view}));
    assert_eq!((s.pending_moves.len(), s.exploded.len()), (100_000, 100_000));
    // A placement leaves the design: the next refresh drops its move and keeps the others.
    let gone = s.doc_mut().occurrences.pop().unwrap().id;
    let started = std::time::Instant::now();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "1 mm"}));
    let took = started.elapsed();
    assert!(!s.pending_moves.contains_key(&gone) && !s.exploded.contains_key(&gone));
    assert_eq!((s.pending_moves.len(), s.exploded.len()), (99_999, 99_999));
    assert!(took < std::time::Duration::from_secs(3), "the refresh took {took:?}");
}

/// An exploded view's move is a world translation: a part inside a component turned 90° about z
/// moves the way the view gives, not along the turned component's own x (#13939).
#[test]
fn an_exploded_part_inside_a_turned_component_moves_the_way_given() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 10, "center": [30, 10, 5], "body_name": "Rail"}));
    run(&mut s, "component.create", json!({"name": "Pin", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 30, "center": [30, 10, 25], "body_name": "Peg"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let frame = occ(&s, "Frame");
    run(&mut s, "occurrence.ground", json!({"occurrence": frame, "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": frame, "space": "world", "axis": [0, 0, 1], "angle": "90 deg", "origin": [0, 0, 0]}));
    let centre = |s: &mut Session| {
        let bbox = run(s, "inspect.measure", json!({"bodies": ["Peg"]}))["bodies"][0]["bbox"].clone();
        let mid = |k: usize| (bbox["min"][k].as_f64().unwrap_or(f64::NAN) + bbox["max"][k].as_f64().unwrap_or(f64::NAN)) / 2.0;
        Vec3::new(mid(0), mid(1), mid(2))
    };
    let placed = centre(&mut s);
    assert!(placed.dist(Vec3::new(-10.0, 30.0, 25.0)) < 1e-6, "turned with the frame: {placed:?}");

    let pin = occ(&s, "Pin");
    let r = run(&mut s, "explode.create", json!({"name": "Out", "moves": [{"occurrence": pin, "translate": [80, 0, 0]}]}));
    assert_eq!(r["moves"][0]["translate"], json!([80.0, 0.0, 0.0]), "the view keeps the world move it was given");
    run(&mut s, "explode.show", json!({"view": "Out"}));
    let shown = centre(&mut s);
    assert!(shown.dist(placed + Vec3::new(80.0, 0.0, 0.0)) < 1e-6, "80 mm along world x: {placed:?} -> {shown:?}");
    run(&mut s, "explode.show", json!({"view": null}));
    assert!(centre(&mut s).dist(placed) < 1e-6, "assembled again");
}

/// #9142: on a part of plain bodies (the sample plate) Exploded View opened its dialog and failed
/// on OK ("an exploded view needs two or more occurrences"). It is greyed out instead, saying why,
/// until the design has two components to pull apart.
#[test]
fn exploded_view_is_greyed_out_until_there_are_two_components() {
    let spec = crate::cmd::find_command("explode.create").unwrap();
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    let info = spec.info(&s);
    assert!(!info.enabled, "a part of plain bodies has nothing to explode");
    assert_eq!(info.disabled_reason.as_deref(), Some(super::EXPLODE_NEEDS_COMPONENTS));
    let e = s.execute("explode.create", &json!({"scale": 1.62})).unwrap_err();
    assert!(e.to_string().contains("two or more of them"), "{e}");
    assert!(s.doc.assembly.exploded.is_empty(), "nothing was added: {e}");
    // One component is still nothing to pull apart.
    run(&mut s, "component.from_bodies", json!({"bodies": ["Plate"]}));
    assert_eq!(s.doc.occurrences.len(), 1);
    assert!(!spec.info(&s).enabled);
    // A second one brings it back, and the automatic view separates the two.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Lid"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    assert!(spec.info(&s).enabled, "{:?}", spec.info(&s).disabled_reason);
    let r = run(&mut s, "explode.create", json!({"scale": 1.62}));
    assert_eq!(r["moves"].as_array().map(Vec::len), Some(2), "{r}");
}

/// Pictures drawn by the CPU rasterizer (the engine has no GPU): real views of the scene.
fn cpu(scene: &solidcraft_viewport::Scene, cam: &solidcraft_viewport::Camera, w: u32, h: u32) -> Result<crate::capture::Picture, String> {
    Ok(crate::capture::Picture { rgba: solidcraft_viewport::render(scene, cam, w as usize, h as usize).rgba, renderer: "cpu" })
}

/// A folder of its own for one test's files.
fn out_dir(test: &str) -> std::path::PathBuf {
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-anim-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A GIF's logical screen size and the number of its frames (image descriptors).
fn gif_frames(gif: &[u8]) -> (usize, usize, usize) {
    let u16_at = |i: usize| usize::from(u16::from_le_bytes([gif[i], gif[i + 1]]));
    assert_eq!(&gif[..6], b"GIF89a");
    let mut at = 13 + if gif[10] & 0x80 != 0 { 3 << ((gif[10] & 7) + 1) } else { 0 };
    let mut frames = 0;
    // Each block: a size byte and that many bytes, up to a 0.
    let skip_blocks = |mut at: usize| {
        while gif[at] != 0 {
            at += usize::from(gif[at]) + 1;
        }
        at + 1
    };
    loop {
        match gif[at] {
            0x3B => return (u16_at(6), u16_at(8), frames),
            0x21 => at = skip_blocks(at + 2),
            0x2C => {
                frames += 1;
                at = skip_blocks(at + 11);
            }
            b => panic!("unexpected GIF block {b:#x}"),
        }
    }
}

#[test]
fn an_animation_has_the_frames_and_the_size_asked_for() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("size");
    let before = s.doc.clone();
    let gif = dir.join("push.gif");
    let p = json!({"study": "Push", "path": gif.to_string_lossy(), "samples": 6, "width": 64, "height": 40, "fps": 25});
    let r = super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
    assert_eq!(
        (r["format"].as_str(), r["frames"].as_u64(), r["width"].as_u64(), r["height"].as_u64()),
        (Some("gif"), Some(6), Some(64), Some(40)),
        "{r}"
    );
    assert_eq!(r["fps"], 25.0, "{r}");
    let bytes = std::fs::read(&gif).unwrap();
    assert_eq!(r["bytes"].as_u64(), Some(bytes.len() as u64));
    assert_eq!(gif_frames(&bytes), (64, 40, 6));
    // 24 and 30 aren't a whole number of hundredths a frame: they play at 24 and 30, not 25 and 33.
    for fps in [24.0, 30.0] {
        let p = json!({"study": "Push", "path": gif.to_string_lossy(), "samples": 6, "width": 16, "height": 16, "fps": fps});
        let r = super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
        assert_eq!(r["fps"], fps, "{r}");
    }
    // Without samples: the study's steps + 1.
    let r =
        super::animation::export_with(&s, &json!({"study": "Push", "path": gif.to_string_lossy(), "width": 32, "height": 32}), Some(&cpu)).unwrap();
    assert_eq!(gif_frames(&std::fs::read(&gif).unwrap()), (32, 32, 11), "{r}");
    // A folder of PNG frames, made where missing; a joint driven instead of a study.
    let frames = dir.join("frames").join("rail");
    let p = json!({"joint": "Rail", "from": 10, "to": 0, "path": frames.to_string_lossy(), "samples": 3, "width": 48, "height": 30});
    let r = super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
    assert_eq!((r["format"].as_str(), r["frames"].as_u64()), (Some("png"), Some(3)), "{r}");
    let mut names: Vec<String> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert_eq!(names, ["frame-0001.png", "frame-0002.png", "frame-0003.png"]);
    assert!(names.iter().all(|n| png_size(&std::fs::read(frames.join(n)).unwrap()) == (48, 30)));
    // A shorter export into the same folder leaves no frames of a longer one behind, past a gap
    // too; other files stay.
    std::fs::write(frames.join("notes.txt"), "mine").unwrap();
    std::fs::write(frames.join("frame-0005.png"), "older").unwrap();
    super::animation::export_with(&s, &json!({"joint": "Rail", "from": 10, "to": 0, "path": frames.to_string_lossy(), "samples": 2}), Some(&cpu))
        .unwrap();
    let mut names: Vec<String> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert_eq!(names, ["frame-0001.png", "frame-0002.png", "notes.txt"]);
    assert_eq!(*s.doc, *before, "the design is not changed");
    // Through the registry, with the renderer the host installed.
    crate::capture::install_test_renderer();
    let r = run(&mut s, "motion.export_animation", json!({"study": "Push", "path": gif.to_string_lossy(), "samples": 2, "width": 16, "height": 16}));
    assert_eq!(r["frames"], 2, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_two_frame_drive_gives_two_different_frames() {
    let s = rail();
    let dir = out_dir("two");
    let frames = |name: &str, to: f64| {
        let folder = dir.join(name);
        let p = json!({"joint": "Rail", "from": 10, "to": to, "path": folder.to_string_lossy(), "samples": 2, "width": 120, "height": 80});
        super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
        (std::fs::read(folder.join("frame-0001.png")).unwrap(), std::fs::read(folder.join("frame-0002.png")).unwrap())
    };
    let (a, b) = frames("moved", -5.0);
    assert_ne!(a, b, "B moved 15 mm between the frames");
    // Held still, the two frames are the same picture: the difference is the motion.
    let (c, d) = frames("still", 10.0);
    assert_eq!(c, d);
    assert_eq!(a, c, "both start at 10 mm");
    // Without the ground grid and the axes, the same pose is another picture.
    let bare = dir.join("bare");
    let p = json!({"joint": "Rail", "from": 10, "to": 10, "path": bare.to_string_lossy(), "samples": 2, "width": 120, "height": 80, "grid": false, "axes": false});
    super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
    assert_ne!(std::fs::read(bare.join("frame-0001.png")).unwrap(), c);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_animation_is_drawn_from_the_camera_given() {
    let mut s = rail();
    let dir = out_dir("camera");
    // A renderer is 'static (hosts install it for the process): it shares what it saw.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = {
        let seen = seen.clone();
        move |scene: &solidcraft_viewport::Scene, cam: &solidcraft_viewport::Camera, w: u32, h: u32| {
            seen.lock().unwrap().push(*cam);
            cpu(scene, cam, w, h)
        }
    };
    let path = dir.join("cam.gif");
    let base = json!({"joint": "Rail", "from": 10, "to": 0, "path": path.to_string_lossy(), "samples": 3, "width": 40, "height": 30});
    let with = |camera: Value| {
        let mut p = base.clone();
        p["camera"] = camera;
        p
    };
    // ui.camera's reply, every field.
    let reply = json!({"target": [1.0, 2.0, 3.0], "yaw": 0.5, "pitch": -0.25, "roll": 0.1, "distance": 300.0, "fov": 0.6, "up": "y"});
    super::animation::export_with(&s, &with(reply.clone()), Some(&record)).unwrap();
    let cams = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(cams.len(), 3);
    assert!(cams.iter().all(|c| json!(c) == reply), "{cams:?}");
    // Fields left out keep the default view: view.apply's camera.
    run(&mut s, "view.apply", json!({"camera": {"target": [0, 0, 0], "yaw": 1, "pitch": 0.2, "distance": 80}}));
    super::animation::export_with(&s, &with(json!({"yaw": 2.0})), Some(&record)).unwrap();
    let cams = std::mem::take(&mut *seen.lock().unwrap());
    assert!(cams.iter().all(|c| c.yaw == 2.0 && c.pitch == 0.2 && c.distance == 80.0), "{cams:?}");
    // Without one: view.apply's camera as it is; and another camera draws another picture.
    super::animation::export_with(&s, &base, Some(&record)).unwrap();
    assert!(seen.lock().unwrap().iter().all(|c| Some(*c) == s.camera));
    let pictures = |camera: Value| {
        let folder = dir.join(format!("p{}", camera["yaw"]));
        let mut p = with(camera);
        p["path"] = json!(folder.to_string_lossy());
        super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
        std::fs::read(folder.join("frame-0001.png")).unwrap()
    };
    assert_ne!(pictures(json!({"yaw": 0.3})), pictures(json!({"yaw": 1.3})));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_exploded_view_animates_apart_and_back_without_moving_the_design() {
    let mut s = rail();
    run(&mut s, "explode.create", json!({"name": "Apart", "scale": 1}));
    // Another view shown: the animation starts from the assembled placement all the same.
    run(&mut s, "explode.create", json!({"name": "Up", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.show", json!({"view": "Up"}));
    s.mark_saved();
    let (doc, pending, undo) = (s.doc.clone(), s.pending_moves.clone(), s.undo.len());
    // Each frame: the lowest x and z of each body drawn, rounded to a micrometre.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let record = {
        let seen = seen.clone();
        move |scene: &solidcraft_viewport::Scene, cam: &solidcraft_viewport::Camera, w: u32, h: u32| {
            let mut lows: Vec<[i64; 2]> =
                scene.meshes.iter().map(|m| m.mesh.bounds().min).map(|v| [(v.x * 1e3).round() as i64, (v.z * 1e3).round() as i64]).collect();
            lows.sort();
            seen.lock().unwrap().push((lows, *cam));
            cpu(scene, cam, w, h)
        }
    };
    let dir = out_dir("explode");
    let gif = dir.join("apart.gif");
    let frames = |p: Value| {
        let mut p = p;
        p["path"] = json!(gif.to_string_lossy());
        p["width"] = json!(24);
        p["height"] = json!(16);
        let r = super::animation::export_with(&s, &p, Some(&record)).unwrap();
        let seen = std::mem::take(&mut *seen.lock().unwrap());
        assert_eq!(r["frames"].as_u64(), Some(seen.len() as u64), "{r}");
        assert_eq!(gif_frames(&std::fs::read(&gif).unwrap()), (24, 16, seen.len()));
        seen
    };
    let lows = |seen: &[(Vec<[i64; 2]>, solidcraft_viewport::Camera)]| seen.iter().map(|(l, _)| l.clone()).collect::<Vec<_>>();
    // A at x 0, B at x 20: each moves 10 mm out, at a steady pace.
    let at = |x: i64| vec![[x * 1000, 0], [(20 - x) * 1000, 0]];
    let apart = frames(json!({"view": "Apart", "samples": 3}));
    assert_eq!(lows(&apart), [at(0), at(-5), at(-10)]);
    // Back together too: exploded at the middle frame, assembled at both ends.
    let round = frames(json!({"view": "Apart", "back": true, "samples": 5}));
    assert_eq!(lows(&round), [at(0), at(-5), at(-10), at(-5), at(0)]);
    // One camera for the whole clip, framing the parts assembled and exploded alike.
    assert!(round.iter().all(|(_, c)| *c == round[0].1));
    let mut framed = solidcraft_viewport::Camera::default();
    framed.fit(&solidcraft_render::view_bounds(&solidcraft_geom::Aabb3 { min: Vec3::new(-10.0, 0.0, 0.0), max: Vec3::new(40.0, 10.0, 10.0) }));
    assert!(round[0].1.target.dist(framed.target) < 1e-9 && (round[0].1.distance - framed.distance).abs() < 1e-9, "{:?}", round[0].1);
    // Without samples: 41 frames, or 81 with back (the middle one exploded).
    assert_eq!(frames(json!({"view": "Apart"})).len(), 41);
    let long = frames(json!({"view": "Up", "back": true}));
    assert_eq!(long.len(), 81);
    assert_eq!(long[40].0, [[0, 0], [20_000, 50_000]], "B up at the middle");
    assert_eq!((long[0].0.clone(), long[80].0.clone()), (vec![[0, 0], [20_000, 0]], vec![[0, 0], [20_000, 0]]));
    // The design keeps its placements, the view shown, its history and its saved state.
    assert_eq!((&*s.doc, &s.pending_moves, s.undo.len()), (&*doc, &pending, undo));
    // Through the registry too.
    crate::capture::install_test_renderer();
    let r = run(
        &mut s,
        "motion.export_animation",
        json!({"view": "Apart", "back": true, "path": gif.to_string_lossy(), "samples": 3, "width": 16, "height": 16}),
    );
    assert_eq!(r["frames"], 3, "{r}");
    assert_eq!((&*s.doc, &s.pending_moves, s.undo.len(), s.is_dirty()), (&*doc, &pending, undo, false));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hostile_animation_params_are_refused() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    run(&mut s, "explode.create", json!({"name": "Apart", "scale": 1}));
    let dir = out_dir("hostile");
    let gif = dir.join("x.gif").to_string_lossy().to_string();
    let base = json!({"study": "Push", "path": gif, "samples": 2, "width": 16, "height": 16});
    let refused = |change: Value| {
        let mut p = base.clone();
        if let (Some(p), Some(change)) = (p.as_object_mut(), change.as_object()) {
            for (k, v) in change {
                if v.is_null() {
                    p.remove(k);
                } else {
                    p.insert(k.clone(), v.clone());
                }
            }
        }
        super::animation::export_with(&s, &p, Some(&cpu)).err().map(|e| e.to_string())
    };
    for change in [
        json!({"samples": 0}),
        json!({"samples": 1}),
        json!({"samples": 1e9}),
        json!({"samples": "many"}),
        json!({"samples": 1001}),
        json!({"width": 1e9}),
        json!({"width": -16}),
        json!({"height": 3}),
        json!({"height": f64::MAX}),
        json!({"fps": 0}),
        json!({"fps": 1e9}),
        json!({"path": ""}),
        json!({"path": null}),
        json!({"path": "one.png"}),
        json!({"path": "a\u{0}b.gif"}),
        json!({"path": "x".repeat(5000)}),
        json!({"camera": "iso"}),
        json!({"camera": {"distance": -1}}),
        json!({"camera": {"distance": 1e300}}),
        json!({"camera": {"pitch": 4}}),
        json!({"camera": {"fov": 9}}),
        json!({"camera": {"target": [1, 2]}}),
        json!({"camera": {"fit": true}}),
        json!({"grid": "no"}),
        json!({"axes": 1}),
        json!({"study": null}),
        json!({"study": "Nope"}),
        json!({"study": null, "joint": "Rail"}),
        json!({"back": true}),
        json!({"view": "Apart"}),
        json!({"study": null, "view": "Nope"}),
        json!({"study": null, "view": [1]}),
        json!({"study": null, "view": "Apart", "back": "yes"}),
        json!({"study": null, "view": "Apart", "joint": "Rail", "from": 0, "to": 1}),
        // 4096 × 4096 frames: a GIF holds 64 of them.
        json!({"width": 4096, "height": 4096, "samples": 65}),
    ] {
        assert!(refused(change.clone()).is_some(), "{change} was accepted");
    }
    let e = refused(json!({"width": 4096, "height": 4096, "samples": 65})).unwrap();
    assert!(e.contains("2…64 for 4096 × 4096"), "{e}");
    assert!(super::animation::export_with(&s, &base, None).unwrap_err().to_string().contains("no renderer"));
    assert!(!std::path::Path::new(&gif).exists(), "nothing refused was written");
    // An agent's export lands only inside its folders.
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        let e = refused(json!({"path": dir.join("out").to_string_lossy()})).unwrap();
        assert!(e.contains("outside the folders this agent may use"), "{e}");
        assert!(refused(json!({"path": root.join("in.gif").to_string_lossy()})).is_none());
    });
    assert!(root.join("in.gif").exists() && !dir.join("out").exists());
    // A design file's exploded view moving parts by no number, too far, or parts gone: those
    // moves are left out, here and in explode.show.
    let b = occ(&s, "B");
    let moves = vec![
        (b, Vec3::new(f64::NAN, 0.0, 0.0)),
        (b, Vec3::new(0.0, f64::INFINITY, 0.0)),
        (b, Vec3::new(1e300, 0.0, 0.0)),
        (999, Vec3::new(1.0, 0.0, 0.0)),
    ];
    s.doc_mut().assembly.exploded.push(solidcraft_doc::motion::ExplodedView { id: 900, name: "Bad".into(), moves });
    let p = json!({"view": "Bad", "path": gif, "samples": 2, "width": 16, "height": 16});
    super::animation::export_with(&s, &p, Some(&cpu)).unwrap();
    run(&mut s, "explode.show", json!({"view": "Bad"}));
    assert!(s.pending_moves.is_empty(), "{:?}", s.pending_moves);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_animation_reuses_sequence_with_slot_motions_for_study_and_explode() {
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    run(&mut s, "explode.create", json!({"name": "Apart", "scale": 1}));
    let dir = out_dir("seq_reuse");
    let gif = dir.join("seq.gif");

    #[derive(Default)]
    struct Log {
        begins: usize,
        slots: Vec<u32>,
        frames: Vec<Vec<crate::capture::SlotMotion>>,
    }
    struct MockSeq {
        log: Arc<Mutex<Log>>,
        w: u32,
        h: u32,
    }
    impl crate::capture::Sequence for MockSeq {
        fn render(&mut self, _cam: &solidcraft_viewport::Camera, motions: &[crate::capture::SlotMotion]) -> Result<crate::capture::Picture, String> {
            self.log.lock().unwrap().frames.push(motions.to_vec());
            Ok(crate::capture::Picture { rgba: vec![200; (self.w * self.h * 4) as usize], renderer: "gpu" })
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let sr: Box<crate::capture::SequenceRenderer> = Box::new({
        let log = Arc::clone(&log);
        move |scene, w, h| {
            let mut g = log.lock().unwrap();
            g.begins += 1;
            g.slots = scene.meshes.iter().map(|m| m.motion_slot).collect();
            Ok(Some(Box::new(MockSeq { log: Arc::clone(&log), w, h })))
        }
    });

    // Study playback: 1 sequence begin, 3 frames; B slides -10 mm along X.
    super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    {
        let mut g = log.lock().unwrap();
        assert_eq!(g.begins, 1);
        assert!(g.slots.iter().all(|&slot| slot > 0), "both occurrences get slots: {:?}", g.slots);
        assert_eq!(g.frames.len(), 3);
        assert!(g.frames[0].is_empty(), "frame 0 is unmoved");
        let last_dx: Vec<f32> = g.frames[2].iter().map(|(_, m)| m[0][3]).collect();
        assert!(last_dx.iter().any(|&dx| (dx + 10.0).abs() < 1e-3), "B moved -10 mm: {last_dx:?}");
        g.begins = 0;
        g.frames.clear();
    }

    // Exploded view: 1 sequence begin, 3 frames; A and B move apart and back together.
    super::animation::export_with_sequence(
        &s,
        &json!({"view": "Apart", "back": true, "path": gif.to_string_lossy(), "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    {
        let g = log.lock().unwrap();
        assert_eq!(g.begins, 1);
        assert_eq!(g.frames.len(), 3);
        assert!(g.frames[0].is_empty());
        assert_eq!(g.frames[1].len(), 2, "both A and B move at the middle exploded frame");
        assert!(g.frames[2].is_empty(), "assembled again at the end");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_animation_falls_back_on_sequence_setup_or_frame_error() {
    use std::collections::BTreeSet;
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("seq_fallback");

    let fallback_calls = Arc::new(Mutex::new(0usize));
    let counted_cpu = {
        let calls = Arc::clone(&fallback_calls);
        move |scene: &solidcraft_viewport::Scene, cam: &solidcraft_viewport::Camera, w: u32, h: u32| {
            *calls.lock().unwrap() += 1;
            cpu(scene, cam, w, h)
        }
    };
    let assert_visible_pngs = |folder: &std::path::Path, count: usize| -> Vec<Vec<u8>> {
        let mut out = Vec::with_capacity(count);
        for k in 1..=count {
            let bytes = std::fs::read(folder.join(format!("frame-{k:04}.png"))).unwrap();
            let img = image::load_from_memory(&bytes).unwrap().to_rgba8();
            assert_eq!(img.dimensions(), (32, 32));
            let raw = img.into_raw();
            let (pixels, _) = raw.as_chunks::<4>();
            assert!(pixels.iter().all(|px| px[3] > 0), "frame {k} must be opaque");
            let colors: BTreeSet<[u8; 4]> = pixels.iter().copied().collect();
            assert!(colors.len() > 2, "frame {k} should show rendered geometry, got {} colors", colors.len());
            out.push(raw);
        }
        assert_ne!(out[0], out[out.len() - 1], "motion should advance across fallback frames");
        out
    };

    // 1) Sequence creation error (device lost) falls back to CPU renderer for all frames.
    let setup_dir = dir.join("setup_device_lost");
    let fail_setup = |_scene: &solidcraft_viewport::Scene,
                      _w: u32,
                      _h: u32|
     -> std::result::Result<Option<Box<dyn crate::capture::Sequence>>, String> { Err("GPU device lost".into()) };
    let r = super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": setup_dir.to_string_lossy(), "samples": 3, "width": 32, "height": 32}),
        Some(&counted_cpu),
        Some(&fail_setup),
    )
    .unwrap();
    assert_eq!(r["frames"], 3, "{r}");
    assert_eq!(*fallback_calls.lock().unwrap(), 3);
    assert_visible_pngs(&setup_dir, 3);

    // 2) A sequence that rejects a fully transparent readback drops the sequence and renders visible CPU frames.
    *fallback_calls.lock().unwrap() = 0;
    let transparent_dir = dir.join("transparent_frame");
    struct TransparentFrameSeq;
    impl crate::capture::Sequence for TransparentFrameSeq {
        fn render(
            &mut self,
            _cam: &solidcraft_viewport::Camera,
            _motions: &[crate::capture::SlotMotion],
        ) -> std::result::Result<crate::capture::Picture, String> {
            Err("GPU picture was fully transparent".into())
        }
    }
    let fail_transparent = |_scene: &solidcraft_viewport::Scene,
                            _w: u32,
                            _h: u32|
     -> std::result::Result<Option<Box<dyn crate::capture::Sequence>>, String> { Ok(Some(Box::new(TransparentFrameSeq))) };
    let r_trans = super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": transparent_dir.to_string_lossy(), "samples": 3, "width": 32, "height": 32}),
        Some(&counted_cpu),
        Some(&fail_transparent),
    )
    .unwrap();
    assert_eq!(r_trans["frames"], 3, "{r_trans}");
    assert_eq!(*fallback_calls.lock().unwrap(), 3);
    assert_visible_pngs(&transparent_dir, 3);

    // 3) Mid-export DeviceLost on frame 1 drops the sequence and renders remaining frames visibly via fallback.
    *fallback_calls.lock().unwrap() = 0;
    let mid_dir = dir.join("mid_device_lost");
    struct FailSecondFrame(usize);
    impl crate::capture::Sequence for FailSecondFrame {
        fn render(
            &mut self,
            cam: &solidcraft_viewport::Camera,
            motions: &[crate::capture::SlotMotion],
        ) -> std::result::Result<crate::capture::Picture, String> {
            let _ = (cam, motions);
            self.0 += 1;
            if self.0 >= 2 {
                Err("GPU device lost".into())
            } else {
                // Non-zero-alpha sentinel pixel mixed with opaque shades for frame 0; frames 1+ fall back to CPU.
                let mut rgba = vec![120u8; 32 * 32 * 4];
                rgba[0] = 200;
                rgba[4] = 80;
                Ok(crate::capture::Picture { rgba, renderer: "gpu" })
            }
        }
    }
    let fail_mid = |_scene: &solidcraft_viewport::Scene,
                    _w: u32,
                    _h: u32|
     -> std::result::Result<Option<Box<dyn crate::capture::Sequence>>, String> { Ok(Some(Box::new(FailSecondFrame(0)))) };
    let r2 = super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": mid_dir.to_string_lossy(), "samples": 3, "width": 32, "height": 32}),
        Some(&counted_cpu),
        Some(&fail_mid),
    )
    .unwrap();
    assert_eq!(r2["frames"], 3, "{r2}");
    assert_eq!(*fallback_calls.lock().unwrap(), 2, "frame 0 used sequence, frames 1 and 2 fell back");
    let mid_frames = assert_visible_pngs(&mid_dir, 3);
    assert_ne!(mid_frames[1], mid_frames[2], "fallback frames 1 and 2 should advance motion");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn png_dir_sequence_only_section_preserves_existing_frames() {
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    s.section.push(crate::SectionPlane { id: 1, origin: Vec3::new(0.0, 0.0, 5.0), normal: Vec3::Z });
    let dir = out_dir("png_preserve");
    std::fs::create_dir_all(&dir).unwrap();
    let existing = dir.join("frame-0001.png");
    std::fs::write(&existing, b"keep-me").unwrap();

    struct NoopSeq;
    impl crate::capture::Sequence for NoopSeq {
        fn render(
            &mut self,
            _cam: &solidcraft_viewport::Camera,
            _motions: &[crate::capture::SlotMotion],
        ) -> std::result::Result<crate::capture::Picture, String> {
            Ok(crate::capture::Picture { rgba: vec![200u8; 16 * 16 * 4], renderer: "gpu" })
        }
    }
    let seq_only = |_scene: &solidcraft_viewport::Scene,
                    _w: u32,
                    _h: u32|
     -> std::result::Result<Option<Box<dyn crate::capture::Sequence>>, String> { Ok(Some(Box::new(NoopSeq))) };
    let err = super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": dir.to_string_lossy(), "samples": 2, "width": 16, "height": 16}),
        None,
        Some(&seq_only),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("no renderer is installed"), "{err}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep-me");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_animation_streams_gif_in_two_passes_above_palette_budget() {
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("gif_stream");
    let gif = dir.join("stream.gif");

    #[derive(Default)]
    struct Log {
        begins: usize,
        frames: Vec<Vec<crate::capture::SlotMotion>>,
    }
    struct MockSeq {
        log: Arc<Mutex<Log>>,
        w: u32,
        h: u32,
    }
    impl crate::capture::Sequence for MockSeq {
        fn render(&mut self, _cam: &solidcraft_viewport::Camera, motions: &[crate::capture::SlotMotion]) -> Result<crate::capture::Picture, String> {
            let mut g = self.log.lock().unwrap();
            let shade = (180 + (g.frames.len() * 7) % 60) as u8;
            g.frames.push(motions.to_vec());
            Ok(crate::capture::Picture { rgba: vec![shade; (self.w * self.h * 4) as usize], renderer: "gpu" })
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let sr: Box<crate::capture::SequenceRenderer> = Box::new({
        let log = Arc::clone(&log);
        move |_scene, w, h| {
            log.lock().unwrap().begins += 1;
            Ok(Some(Box::new(MockSeq { log: Arc::clone(&log), w, h })))
        }
    });

    // 5 frames of 16x16 = 1280 pixels > 768 budget: Pass 1 samples 3 frames (0, 2, 4), Pass 2 writes all 5.
    let reply = super::animation::export_with_budget(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "samples": 5, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
        16 * 16 * 3,
    )
    .unwrap();
    assert_eq!(reply["frames"], 5, "{reply}");
    assert_eq!(gif_frames(&std::fs::read(&gif).unwrap()), (16, 16, 5));
    let g = log.lock().unwrap();
    assert_eq!(g.begins, 1, "one GPU sequence reused across both passes");
    assert_eq!(g.frames.len(), 3 + 5, "3 sampled frames in Pass 1 + 5 encoded frames in Pass 2");
    assert!(g.frames[0].is_empty() && g.frames[3].is_empty());
    drop(g);

    // Even when the budget holds fewer than 2 full frames, strided sampling preserves later hues (frame 1 blue).
    let red_to_blue = |_scene: &solidcraft_viewport::Scene, _cam: &solidcraft_viewport::Camera, w: u32, h: u32| {
        static CALL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let idx = CALL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Calls: Pass 1 frame 0 (red), Pass 1 frame 1 (blue), Pass 2 frame 0 (red), Pass 2 frame 1 (blue).
        let px = if idx.is_multiple_of(2) { [230u8, 20, 20, 255] } else { [20u8, 20, 230, 255] };
        Ok(crate::capture::Picture { rgba: px.repeat(w as usize * h as usize), renderer: "cpu" })
    };
    let tight_gif = dir.join("tight.gif");
    let tight_reply = super::animation::export_with_budget(
        &s,
        &json!({"study": "Push", "path": tight_gif.to_string_lossy(), "samples": 2, "width": 16, "height": 16}),
        Some(&red_to_blue),
        None,
        16 * 16,
    )
    .unwrap();
    assert_eq!(tight_reply["frames"], 2);
    let bytes = std::fs::read(&tight_gif).unwrap();
    assert_eq!(gif_frames(&bytes), (16, 16, 2));
    assert_ne!(bytes[10] & 0x80, 0, "expected global color table");
    let gct_len = 3 << ((bytes[10] & 7) + 1);
    let has_blue = bytes[13..13 + gct_len].as_chunks::<3>().0.iter().any(|c| c[2] > 180 && c[0] < 60);
    assert!(has_blue, "expected blue in global palette under tight budget");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The section's `hatch` reaches every frame (#30192): with it off the cut faces are drawn plain
/// (`plain_cap`), as the viewport and a picture draw them, in each format, with the GIF palette in
/// one pass or two, for a study, an exploded view and a camera-only orbit, and for a slice; with it
/// on they are hatched. A section keeps the export off the GPU sequence path (its cuts are not
/// moved by the motion slots), so every frame is drawn from its own scene.
#[test]
fn export_animation_draws_cuts_plain_when_the_section_hatch_is_off() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    run(&mut s, "explode.create", json!({"name": "Apart", "scale": 1}));
    let dir = out_dir("section_hatch");
    // Each scene drawn: its cut count and whether its cut faces are plain.
    let seen: Arc<Mutex<Vec<(usize, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let rec: Box<crate::capture::Renderer> = Box::new({
        let seen = Arc::clone(&seen);
        move |scene, cam, w, h| {
            seen.lock().unwrap().push((scene.clip.len(), scene.plain_cap));
            cpu(scene, cam, w, h)
        }
    });
    let begins = Arc::new(AtomicUsize::new(0));
    let seq: Box<crate::capture::SequenceRenderer> = Box::new({
        let begins = Arc::clone(&begins);
        move |_scene, _w, _h| {
            begins.fetch_add(1, Ordering::Relaxed);
            Ok(None)
        }
    });
    for hatch in [false, true] {
        for slice in [None, Some(2.0)] {
            let mut section = json!({"plane": "XZ", "at": 5, "hatch": hatch});
            if let Some(t) = slice {
                section["slice"] = json!(t);
            }
            run(&mut s, "inspect.section", section);
            let cuts = if slice.is_some() { 2 } else { 1 };
            let exports = [
                ("png", json!({"study": "Push", "path": dir.join("frames").to_string_lossy()})),
                ("gif", json!({"study": "Push", "path": dir.join("push.gif").to_string_lossy()})),
                ("apng", json!({"study": "Push", "path": dir.join("push.apng").to_string_lossy()})),
                ("explode", json!({"view": "Apart", "back": true, "path": dir.join("apart.gif").to_string_lossy()})),
                (
                    "orbit",
                    json!({"camera_keys": [{"at": 0.0, "yaw": 0.0}, {"at": 1.0, "yaw": 1.0}], "path": dir.join("orbit.gif").to_string_lossy()}),
                ),
            ];
            for (what, mut p) in exports {
                p.as_object_mut().unwrap().extend(json!({"samples": 3, "width": 16, "height": 16}).as_object().unwrap().clone());
                // The second budget holds one frame of three, so a GIF takes two passes.
                for budget in [u64::MAX, 16 * 16] {
                    let at = format!("{what}, budget {budget}, hatch {hatch}, slice {slice:?}");
                    super::animation::export_with_budget(&s, &p, Some(&*rec), Some(&*seq), budget).unwrap();
                    let drawn = std::mem::take(&mut *seen.lock().unwrap());
                    assert!(!drawn.is_empty(), "{at}: nothing drawn");
                    assert!(drawn.iter().all(|&(c, plain)| c == cuts && plain == !hatch), "{at}: (cuts, plain) per frame {drawn:?}");
                    assert_eq!(begins.swap(0, Ordering::Relaxed), 0, "{at}: a section draws frame by frame");
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
#[test]
fn export_animation_camera_keys_orbit_easing_and_grid_sequence_guard() {
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("cam_keys");
    let gif = dir.join("orbit.gif");

    let cams: Arc<Mutex<Vec<solidcraft_viewport::Camera>>> = Arc::new(Mutex::new(Vec::new()));
    let cam_rec: Box<crate::capture::Renderer> = Box::new({
        let cams = Arc::clone(&cams);
        move |scene, cam, w, h| {
            cams.lock().unwrap().push(*cam);
            cpu(scene, cam, w, h)
        }
    });

    // Camera-only 360-degree turntable orbit without wrapping yaw modulo 2*PI.
    let tau = std::f64::consts::TAU;
    let r = super::animation::export_with(
        &s,
        &json!({
            "path": gif.to_string_lossy(),
            "camera_keys": [{"at": 0.0, "yaw": 0.0}, {"at": 1.0, "yaw": tau}],
            "samples": 5,
            "width": 16,
            "height": 16
        }),
        Some(&*cam_rec),
    )
    .unwrap();
    assert_eq!(r["frames"], 5);
    {
        let mut recorded = cams.lock().unwrap();
        let yaws: Vec<f64> = recorded.iter().map(|c| c.yaw).collect();
        assert_eq!(yaws.len(), 5);
        for (i, y) in yaws.iter().enumerate() {
            let expected = tau * i as f64 / 4.0;
            assert!((y - expected).abs() < 1e-9, "frame {i}: got {y}, want {expected}");
        }
        recorded.clear();
    }

    // Camera-only default sample count is 61.
    let r_def = super::animation::export_with(
        &s,
        &json!({
            "path": gif.to_string_lossy(),
            "camera_keys": [{"at": 0.0, "yaw": 0.0}, {"at": 1.0, "yaw": 1.0}],
            "width": 16,
            "height": 16
        }),
        Some(&*cam_rec),
    )
    .unwrap();
    assert_eq!(r_def["frames"], 61);
    cams.lock().unwrap().clear();

    // Study + camera_keys with step and ease_in_out segments.
    super::animation::export_with(
        &s,
        &json!({
            "study": "Push",
            "path": gif.to_string_lossy(),
            "camera_keys": [
                {"at": 0.0, "yaw": 0.0, "easing": "step"},
                {"at": 0.5, "yaw": 2.0, "easing": "ease_in_out"},
                {"at": 1.0, "yaw": 4.0}
            ],
            "samples": 5,
            "width": 16,
            "height": 16
        }),
        Some(&*cam_rec),
    )
    .unwrap();
    {
        let recorded = cams.lock().unwrap();
        let yaws: Vec<f64> = recorded.iter().map(|c| c.yaw).collect();
        assert!((yaws[0] - 0.0).abs() < 1e-9);
        assert!((yaws[1] - 0.0).abs() < 1e-9, "step segment holds key 0 until at=0.5: {yaws:?}");
        assert!((yaws[2] - 2.0).abs() < 1e-9);
        assert!((yaws[3] - 3.0).abs() < 1e-9, "ease_in_out(0.5) == 0.5: {yaws:?}");
        assert!((yaws[4] - 4.0).abs() < 1e-9);
    }

    // Sequence reuse is skipped when guides.grid == true + camera_keys, and active when grid == false.
    let seq_begins = Arc::new(Mutex::new(0usize));
    struct DummySeq {
        w: u32,
        h: u32,
    }
    impl crate::capture::Sequence for DummySeq {
        fn render(&mut self, _cam: &solidcraft_viewport::Camera, _motions: &[crate::capture::SlotMotion]) -> Result<crate::capture::Picture, String> {
            Ok(crate::capture::Picture { rgba: vec![200; (self.w * self.h * 4) as usize], renderer: "gpu" })
        }
    }
    let sr: Box<crate::capture::SequenceRenderer> = Box::new({
        let seq_begins = Arc::clone(&seq_begins);
        move |_scene, w, h| {
            *seq_begins.lock().unwrap() += 1;
            Ok(Some(Box::new(DummySeq { w, h })))
        }
    });
    let ck = json!([{"at": 0.0, "yaw": 0.0}, {"at": 1.0, "yaw": 1.0}]);
    super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "camera_keys": ck, "grid": true, "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    assert_eq!(*seq_begins.lock().unwrap(), 0, "grid + camera_keys must skip sequence reuse");

    super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "camera_keys": ck, "grid": false, "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    assert_eq!(*seq_begins.lock().unwrap(), 1, "!grid + camera_keys reuses GPU sequence");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_animation_camera_keys_exact_time_axes_zoom_and_sequence_upfront() {
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("cam_keys_edge");
    let gif = dir.join("edge.gif");

    // 1. Exact key timestamp hit + interior ease_out keeps k0.cam.up strictly before end key.
    let cams: Arc<Mutex<Vec<solidcraft_viewport::Camera>>> = Arc::new(Mutex::new(Vec::new()));
    let cam_rec: Box<crate::capture::Renderer> = Box::new({
        let cams = Arc::clone(&cams);
        move |scene, cam, w, h| {
            cams.lock().unwrap().push(*cam);
            cpu(scene, cam, w, h)
        }
    });
    super::animation::export_with(
        &s,
        &json!({
            "path": gif.to_string_lossy(),
            "camera_keys": [
                {"at": 0.0, "yaw": 0.0, "up": "z", "easing": "ease_out"},
                {"at": 0.5, "yaw": 1.0, "up": "y"},
                {"at": 1.0, "yaw": 2.0, "up": "z"}
            ],
            "samples": 5,
            "width": 16,
            "height": 16
        }),
        Some(&*cam_rec),
    )
    .unwrap();
    {
        let recorded = cams.lock().unwrap();
        assert_eq!(recorded.len(), 5);
        assert_eq!(recorded[1].up, solidcraft_viewport::UpAxis::Z);
        assert!((recorded[2].yaw - 1.0).abs() < 1e-9);
        assert_eq!(recorded[2].up, solidcraft_viewport::UpAxis::Y);
        assert_eq!(recorded[4].up, solidcraft_viewport::UpAxis::Z);
    }

    // 2. axes: true + zooming camera_keys (distance changes) skips sequence reuse, whereas axes: false reuses it.
    let seq_begins = Arc::new(Mutex::new(0usize));
    struct DummySeq {
        w: u32,
        h: u32,
    }
    impl crate::capture::Sequence for DummySeq {
        fn render(&mut self, _cam: &solidcraft_viewport::Camera, _motions: &[crate::capture::SlotMotion]) -> Result<crate::capture::Picture, String> {
            Ok(crate::capture::Picture { rgba: vec![200; (self.w * self.h * 4) as usize], renderer: "gpu" })
        }
    }
    let sr: Box<crate::capture::SequenceRenderer> = Box::new({
        let seq_begins = Arc::clone(&seq_begins);
        move |_scene, w, h| {
            *seq_begins.lock().unwrap() += 1;
            Ok(Some(Box::new(DummySeq { w, h })))
        }
    });
    let zoom_ck = json!([{"at": 0.0, "distance": 100.0}, {"at": 1.0, "distance": 200.0}]);
    super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "camera_keys": zoom_ck, "grid": false, "axes": true, "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    assert_eq!(*seq_begins.lock().unwrap(), 0, "axes + zoom must skip sequence reuse");

    super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": gif.to_string_lossy(), "camera_keys": zoom_ck, "grid": false, "axes": false, "samples": 3, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
    )
    .unwrap();
    assert_eq!(*seq_begins.lock().unwrap(), 1, "!grid && !axes reuses sequence even when zooming");

    // 3. Sequence-only (renderer = None) + grid: true + camera_keys fails upfront and preserves existing PNGs.
    let png_dir = dir.join("pngs");
    std::fs::create_dir_all(&png_dir).unwrap();
    let keep = png_dir.join("frame-0001.png");
    std::fs::write(&keep, b"existing").unwrap();
    let err = super::animation::export_with_sequence(
        &s,
        &json!({"study": "Push", "path": png_dir.to_string_lossy(), "camera_keys": zoom_ck, "grid": true, "samples": 3, "width": 16, "height": 16}),
        None,
        Some(&*sr),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no renderer"), "expected no renderer error, got: {err}");
    assert_eq!(std::fs::read(&keep).unwrap(), b"existing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn export_animation_supports_backgrounds_and_apng_streaming() {
    use std::sync::{Arc, Mutex};
    let mut s = rail();
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 10], [10, 0]]}]}));
    let dir = out_dir("bg_apng");
    let apng_path = dir.join("push.apng");

    // 1. Dark theme palette populates scene background with Palette::DARK.
    let seen_bg: Arc<Mutex<Option<solidcraft_viewport::Rgb>>> = Arc::new(Mutex::new(None));
    let bg_rec: Box<crate::capture::Renderer> = Box::new({
        let seen_bg = Arc::clone(&seen_bg);
        move |scene, cam, w, h| {
            *seen_bg.lock().unwrap() = scene.background.map(|(top, _)| top);
            cpu(scene, cam, w, h)
        }
    });
    let r = super::animation::export_with(
        &s,
        &json!({"study": "Push", "path": apng_path.to_string_lossy(), "background": "dark", "samples": 3, "width": 16, "height": 16, "fps": 25}),
        Some(&*bg_rec),
    )
    .unwrap();
    assert_eq!(r["format"], "apng");
    assert_eq!(r["frames"], 3);
    assert_eq!(r["fps"], 25.0);
    assert_eq!(*seen_bg.lock().unwrap(), Some(crate::view::Palette::DARK.background.0));
    let bytes = std::fs::read(&apng_path).unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");

    // 2. Gradient + middle colour passes through to Scene.
    let seen_mid: Arc<Mutex<Option<solidcraft_viewport::Rgb>>> = Arc::new(Mutex::new(None));
    let grad_rec: Box<crate::capture::Renderer> = Box::new({
        let seen_mid = Arc::clone(&seen_mid);
        move |scene, cam, w, h| {
            *seen_mid.lock().unwrap() = scene.background_middle;
            cpu(scene, cam, w, h)
        }
    });
    super::animation::export_with(
        &s,
        &json!({
            "study": "Push",
            "path": apng_path.to_string_lossy(),
            "background": {"top": [10, 20, 30], "bottom": [40, 50, 60], "middle": [25, 35, 45]},
            "samples": 2,
            "width": 16,
            "height": 16
        }),
        Some(&*grad_rec),
    )
    .unwrap();
    assert_eq!(*seen_mid.lock().unwrap(), Some(solidcraft_viewport::Rgb(25, 35, 45)));

    // 3. Transparent APNG produces alpha 0 corners in decoded frames; transparent GIF is refused.
    let gif_path = dir.join("nope.gif");
    let err = super::animation::export_with(
        &s,
        &json!({"study": "Push", "path": gif_path.to_string_lossy(), "background": "transparent", "samples": 2, "width": 16, "height": 16}),
        Some(&cpu),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("transparent background"), "{err}");

    super::animation::export_with(
        &s,
        &json!({"study": "Push", "path": apng_path.to_string_lossy(), "background": "transparent", "grid": false, "axes": false, "samples": 2, "width": 32, "height": 32}),
        Some(&cpu),
    )
    .unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(std::fs::read(&apng_path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    assert_eq!(reader.info().animation_control().unwrap().num_frames, 2);
    let mut frame0 = vec![0u8; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut frame0).unwrap();
    assert_eq!(frame0[3], 0, "corner pixel should be transparent");
    assert!(frame0.as_chunks::<4>().0.iter().any(|px| px[3] > 200), "model pixels should be opaque");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A grounded Base plate, an Arm turning on it about Z (joint `Pivot`) and a Head fixed to the
/// arm. The Arm's slot sketch projects the arm's own edge and its axis, the Head's bore sketch
/// an edge of the arm (they move together). With `in_context`, the slot sketch also projects an
/// edge of the Base, across the joint.
fn pivot(in_context: bool) -> Session {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Base"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 10, "corner": [-20, -20, 0], "body_name": "Plate"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[0, -20, 10]], "distance": 1}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Arm"}));
    run(&mut s, "solid.box", json!({"length": 50, "width": 8, "height": 5, "corner": [-4, -4, 10], "body_name": "Bar"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 15], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Slot"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [20, 4, 15], "body": "Bar"}, "origin"]}));
    if in_context {
        run(&mut s, "sketch.project", json!({"refs": [{"edge": [0, 20, 10], "body": "Plate"}]}));
    }
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, -2], "p1": [30, 2]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": -2, "operation": "cut", "name": "SlotCut"}));
    run(&mut s, "solid.chamfer", json!({"edges": [[10, -4, 15]], "distance": 0.5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Head"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 12, "height": 6, "corner": [36, -6, 15], "body_name": "Cap"}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 21], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Bore"}));
    run(&mut s, "sketch.project", json!({"refs": [{"edge": [40, 4, 15], "body": "Bar"}]}));
    run(&mut s, "sketch.circle.center", json!({"center": [41, 0], "radius": 2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Bore", "distance": -4, "operation": "cut", "name": "BoreCut"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (base, arm, head) = (occ(&s, "Base"), occ(&s, "Arm"), occ(&s, "Head"));
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "a": {"occurrence": base, "point": [0, 0, 10]}, "b": {"occurrence": arm, "point": [0, 0, 10]}, "flip": true, "name": "Pivot"}),
    );
    run(&mut s, "joint.rigid_group", json!({"occurrences": [arm, head]}));
    s
}

/// Every body of `model` and `full` the same: names, faces and where their meshes lie.
fn same_bodies(model: &solidcraft_doc::ModelState, full: &solidcraft_doc::ModelState) {
    assert_eq!(model.bodies.len(), full.bodies.len());
    for (a, b) in model.bodies.iter().zip(&full.bodies) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.body.face_count(), b.body.face_count(), "{}", a.name);
        let (m, n) = (a.mesh().bounds(), b.mesh().bounds());
        assert!(m.min.dist(n.min) < 1e-9 && m.max.dist(n.max) < 1e-9, "{}: {m:?} vs {n:?}", a.name);
    }
}

/// The model `s` shows, evaluated again from nothing.
fn rebuilt(s: &Session) -> std::sync::Arc<solidcraft_doc::ModelState> {
    let mut full = solidcraft_doc::Model::default();
    full.no_cache = true;
    full.evaluate(&s.doc);
    full.state()
}

/// Driving a joint only moves parts: a part that projects its own geometry, or that of a part
/// moving with it, is not evaluated again (#1989's motion on a finished assembly evaluated the
/// whole timeline on every drive, and every new pose missed the cache).
#[test]
fn driving_a_joint_moves_parts_without_evaluating_them() {
    let mut s = pivot(false);
    let model = s.model.state();
    let head = occ(&s, "Head");
    let tip = |s: &Session| super::world_point(s, head, Vec3::new(46.0, 0.0, 15.0));
    let before = tip(&s);
    for (step, angle) in ["30 deg", "75 deg", "-40 deg", "75 deg"].into_iter().enumerate() {
        let r = run(&mut s, "joint.drive", json!({"joint": "Pivot", "value": angle}));
        assert_eq!(r["moved"], true, "{r}");
        assert_eq!((s.model.last_recomputed, s.model.last_restored), (0, 0), "step {step}: nothing evaluated, nothing taken from the cache");
        assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()), "the parts' bodies are the ones they were");
    }
    // The head went round with the arm: 75° about Z through the origin.
    let (sin, cos) = 75f64.to_radians().det_sin_cos();
    let want = Vec3::new(before.x * cos - before.y * sin, before.x * sin + before.y * cos, before.z);
    assert!(tip(&s).dist(want) < 1e-6, "{:?} vs {want:?}", tip(&s));
    same_bodies(&s.model.state(), &rebuilt(&s));
}

/// A sketch that projects another part's edge is in-context design: it is evaluated again when
/// that part moves relative to it (and gives what a full rebuild gives), not when the two move
/// together.
#[test]
fn an_in_context_sketch_follows_only_the_parts_it_reads() {
    let mut s = pivot(true);
    let slot = s.doc.find_feature("Slot").map(|f| f.id).unwrap();
    let projected = |s: &Session| s.model.state().sketch(slot).map(|k| k.sketch.clone()).unwrap();
    let first = projected(&s);
    run(&mut s, "joint.drive", json!({"joint": "Pivot", "value": "30 deg"}));
    assert!(s.model.last_recomputed > 0, "the slot sketch reads the base, which turned relative to it");
    assert_ne!(projected(&s).links, first.links, "the base's edge is where the arm now sees it");
    same_bodies(&s.model.state(), &rebuilt(&s));
    // The whole assembly moved as one (both occurrences by the same turn and shift): nothing the
    // sketch reads moved relative to it.
    let model = s.model.state();
    let turn = solidcraft_doc::rigid(Vec3::new(5.0, -3.0, 2.0), Vec3::new(1.0, 2.0, 0.0), Vec3::new(0.3, 0.2, 1.0), 0.7);
    for o in &mut s.doc_mut().occurrences {
        o.transform = solidcraft_doc::mat_mul(&turn, &o.transform);
    }
    s.refresh();
    assert_eq!(s.model.last_recomputed, 0);
    assert!(std::sync::Arc::ptr_eq(&model, &s.model.state()));
    same_bodies(&s.model.state(), &rebuilt(&s));
}

/// `deepest` as it was before its triangles were indexed: every sample point and edge tested
/// against every triangle of the other mesh. The reference the indexed one must equal.
fn deepest_scanning(a: &solidcraft_geom::Mesh, b: &solidcraft_geom::Mesh, tol: f64) -> f64 {
    let tb = super::tris(b);
    let bx = b.bounds();
    let mut pts: Vec<Vec3> = a.positions.clone();
    let mut edges: Vec<(Vec3, Vec3)> = Vec::new();
    for [p, q, r] in super::tris(a) {
        pts.extend([(p + q) * 0.5, (q + r) * 0.5, (r + p) * 0.5, (p + q + r) * (1.0 / 3.0)]);
        edges.extend([(p, q), (q, r), (r, p)]);
    }
    let outside = |p: Vec3| {
        p.x < bx.min.x - tol || p.x > bx.max.x + tol || p.y < bx.min.y - tol || p.y > bx.max.y + tol || p.z < bx.min.z - tol || p.z > bx.max.z + tol
    };
    let nearest = |p: Vec3| tb.iter().map(|[a, b, c]| super::closest(p, *a, *b, *c).dist(p)).fold(f64::MAX, f64::min);
    let mut best = 0.0f64;
    for p in pts.into_iter().take(200_000) {
        if outside(p) {
            continue;
        }
        let d = nearest(p);
        if d > tol.max(best) && super::inside(p, &tb) {
            best = d;
        }
    }
    for (p, q) in edges.into_iter().take(200_000) {
        if p.x.max(q.x) < bx.min.x - tol
            || p.x.min(q.x) > bx.max.x + tol
            || p.y.max(q.y) < bx.min.y - tol
            || p.y.min(q.y) > bx.max.y + tol
            || p.z.max(q.z) < bx.min.z - tol
            || p.z.min(q.z) > bx.max.z + tol
        {
            continue;
        }
        let d = q - p;
        let len2 = d.dot(d);
        if len2 <= 0.0 {
            continue;
        }
        let mut hits: Vec<f64> =
            tb.iter().filter_map(|t| super::contact_sweep::segment_hits_triangle(p, q, t)).map(|h| (h - p).dot(d) / len2).collect();
        if hits.len() < 2 {
            continue;
        }
        hits.sort_by(|x, y| x.total_cmp(y));
        hits.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
        let mut deepest = 0.0f64;
        for pair in hits.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let m = p + d * ((pair[0] + pair[1]) * 0.5);
            let deep = nearest(m);
            if deep > tol.max(deepest) && super::inside(m, &tb) {
                deepest = deep;
            }
        }
        best = best.max(deepest);
    }
    best
}

/// A fixed-seed generator for the meshes below (splitmix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [lo, hi).
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
    fn point(&mut self, centre: Vec3, r: f64) -> Vec3 {
        centre + Vec3::new(self.range(-r, r), self.range(-r, r), self.range(-r, r))
    }
}

fn mesh_of(positions: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> solidcraft_geom::Mesh {
    solidcraft_geom::Mesh { positions, triangles, ..Default::default() }
}

/// A closed lumpy sphere: `n` segments round, `n / 2` rings, each vertex's radius jittered.
fn blob(rng: &mut Rng, centre: Vec3, r: f64, n: usize) -> solidcraft_geom::Mesh {
    let rings = (n / 2).max(2);
    let mut positions = vec![centre + Vec3::new(0.0, 0.0, r), centre - Vec3::new(0.0, 0.0, r)];
    for i in 1..rings {
        let phi = std::f64::consts::PI * i as f64 / rings as f64;
        for j in 0..n {
            let th = std::f64::consts::TAU * j as f64 / n as f64;
            let rr = r * rng.range(0.8, 1.2);
            positions.push(centre + Vec3::new(rr * phi.det_sin() * th.det_cos(), rr * phi.det_sin() * th.det_sin(), rr * phi.det_cos()));
        }
    }
    let at = |i: usize, j: usize| (2 + (i - 1) * n + j % n) as u32;
    let mut triangles = Vec::new();
    for j in 0..n {
        triangles.push([0, at(1, j), at(1, j + 1)]);
        triangles.push([1, at(rings - 1, j + 1), at(rings - 1, j)]);
        for i in 1..rings - 1 {
            triangles.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
            triangles.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
        }
    }
    mesh_of(positions, triangles)
}

/// A closed axis-aligned box (faces square to the axes), its sides split `n` ways.
fn boxed(lo: Vec3, hi: Vec3, n: usize) -> solidcraft_geom::Mesh {
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    // Each face as (fixed axis, its value, whether it faces +).
    for (axis, side) in [(0, false), (0, true), (1, false), (1, true), (2, false), (2, true)] {
        let base = positions.len() as u32;
        for i in 0..=n {
            for j in 0..=n {
                let (s, t) = (i as f64 / n as f64, j as f64 / n as f64);
                let v = if side { 1.0 } else { 0.0 };
                let c = match axis {
                    0 => [v, s, t],
                    1 => [t, v, s],
                    _ => [s, t, v],
                };
                positions.push(Vec3::new(lerp(lo.x, hi.x, c[0]), lerp(lo.y, hi.y, c[1]), lerp(lo.z, hi.z, c[2])));
            }
        }
        let at = |i: usize, j: usize| base + (i * (n + 1) + j) as u32;
        for i in 0..n {
            for j in 0..n {
                let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
                if side {
                    triangles.extend([[a, b, c], [a, c, d]]);
                } else {
                    triangles.extend([[a, c, b], [a, d, c]]);
                }
            }
        }
    }
    mesh_of(positions, triangles)
}

/// Loose triangles near `centre`: ordinary ones, slivers, repeated and collinear vertices, and
/// ones lying all but along the parity ray or along an axis.
fn soup(rng: &mut Rng, centre: Vec3, r: f64, n: usize) -> solidcraft_geom::Mesh {
    let mut positions = Vec::new();
    for k in 0..n {
        let a = rng.point(centre, r);
        let [b, c] = match k % 6 {
            0 | 1 => [rng.point(centre, r), rng.point(centre, r)],
            // A sliver: c a hair off the line ab.
            2 => {
                let b = rng.point(centre, r);
                [b, (a + b) * 0.5 + Vec3::new(1.0, -1.0, 0.5) * (r * 1e-9 * rng.range(0.0, 1.0))]
            }
            // Repeated or collinear vertices.
            3 => {
                let b = rng.point(centre, r);
                if rng.next().is_multiple_of(2) { [b, b] } else { [b, a + (b - a) * 2.0] }
            }
            // All but along the parity ray.
            4 => {
                let tilt = Vec3::new(1.0, -0.5, 0.3) * (r * rng.range(0.0, 1e-6));
                let across = super::RAY.cross(Vec3::new(1.0, 0.0, 0.0));
                [a + super::RAY * (r * rng.range(0.1, 1.0)) + tilt, a + across * (r * rng.range(0.1, 1.0))]
            }
            // Square to an axis.
            _ => [a + Vec3::new(r * rng.range(0.1, 1.0), 0.0, 0.0), a + Vec3::new(0.0, r * rng.range(0.1, 1.0), 0.0)],
        };
        positions.extend([a, b, c]);
    }
    let triangles = (0..n as u32).map(|k| [3 * k, 3 * k + 1, 3 * k + 2]).collect();
    mesh_of(positions, triangles)
}

/// Each query of the index answers as a scan of every triangle would: the nearest distance
/// (bit for bit), ray parity and the multiset of segment hits.
fn assert_queries_match(rng: &mut Rng, m: &solidcraft_geom::Mesh, label: &str) {
    let tb = super::tris(m);
    let surface = super::Surface::new(tb.clone());
    let bx = m.bounds();
    let (centre, r) = (bx.center(), bx.diagonal().max(1e-12));
    for k in 0..60 {
        // Points near the surface as well as anywhere around it.
        let p = match (k % 3, tb.get(rng.next() as usize % tb.len().max(1))) {
            (0, Some([a, b, c])) => {
                (*a + *b + *c) * (1.0 / 3.0) + Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0)) * (r * 1e-3)
            }
            _ => rng.point(centre, r * 0.7),
        };
        let scan = tb.iter().map(|[a, b, c]| super::closest(p, *a, *b, *c).dist(p)).fold(f64::MAX, f64::min);
        assert_eq!(surface.distance(p, f64::NEG_INFINITY).to_bits(), scan.to_bits(), "{label}: distance from {p:?}");
        let cut = rng.range(0.0, r);
        let early = surface.distance(p, cut);
        assert!(if scan > cut { early.to_bits() == scan.to_bits() } else { early <= cut }, "{label}: distance from {p:?} beyond {cut}");
        assert_eq!(surface.inside(p), super::inside(p, &tb), "{label}: inside {p:?}");
        let q = if k % 2 == 0 { rng.point(centre, r * 0.7) } else { p + super::RAY * rng.range(-r, r) + Vec3::new(1e-9, 0.0, 0.0) * r };
        let mut want: Vec<[u64; 3]> = tb
            .iter()
            .filter_map(|t| super::contact_sweep::segment_hits_triangle(p, q, t))
            .map(|h| [h.x.to_bits(), h.y.to_bits(), h.z.to_bits()])
            .collect();
        let mut got: Vec<[u64; 3]> = surface.segment_hits(p, q).into_iter().map(|h| [h.x.to_bits(), h.y.to_bits(), h.z.to_bits()]).collect();
        want.sort_unstable();
        got.sort_unstable();
        assert_eq!(got, want, "{label}: hits of {p:?}→{q:?}");
    }
}

/// The overlap check's deepest point, with the other mesh's triangles indexed, is the scan's to
/// the bit, on fixed-seed random meshes: lumpy closed spheres, boxes and loose triangles
/// (slivers, repeated vertices, triangles along the parity ray), from a thousandth of a
/// millimetre to a metre, passing into each other or apart.
#[test]
fn the_overlap_depth_with_an_index_is_the_scan_of_every_triangle() {
    let mut rng = Rng(0x5eed_1445_0001);
    let mut deep = 0;
    for case in 0..120 {
        let scale = 10f64.det_powf(rng.range(-3.0, 3.0));
        let centre = rng.point(Vec3::ZERO, 100.0 * scale);
        let make = |rng: &mut Rng, c: Vec3| match rng.next() % 4 {
            0 | 1 => {
                let n = 6 + rng.next() as usize % 20;
                let r = scale * rng.range(0.5, 2.0);
                blob(rng, c, r, n)
            }
            2 => {
                let half = Vec3::new(rng.range(0.3, 2.0), rng.range(0.3, 2.0), rng.range(0.3, 2.0)) * scale;
                boxed(c - half, c + half, 1 + rng.next() as usize % 4)
            }
            _ => {
                let n = 30 + rng.next() as usize % 60;
                soup(rng, c, scale, n)
            }
        };
        let a = make(&mut rng, centre);
        let near = rng.point(centre, 1.5 * scale);
        let b = make(&mut rng, near);
        for tol in [1e-4 * scale.max(1.0), 0.0, 1e-2 * scale] {
            let (want, got) = (deepest_scanning(&a, &b, tol), super::deepest(&a, &b, tol).0);
            assert_eq!(got.to_bits(), want.to_bits(), "case {case}, tol {tol}: {got} vs {want}");
            deep += usize::from(want > tol);
        }
        assert_queries_match(&mut rng, &b, &format!("case {case}"));
    }
    assert!(deep > 60, "the cases reach into each other often enough to test the depth: {deep}");
}

/// The slow case (#14450): an arm whose r3 pin sits inside a post's r5 pin, its plate meeting
/// the post's stop block as it turns. The arm's bodies turned about the pin, through the angles
/// where the plate meets the block's corners, give the depth the scan gives, bit for bit.
#[test]
fn the_overlap_depth_of_pins_in_each_other_is_the_scan_of_every_triangle() {
    let mut s = Session::default();
    for (name, corner, size, radius) in [("Post", [40.0, 10.0, 0.0], [10.0, 10.0, 20.0], 5), ("Arm", [10.0, -2.0, 0.0], [50.0, 4.0, 20.0], 3)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name, "grounded": false}));
        run(&mut s, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "axis": [0, 0, 1], "radius": radius, "height": 20, "operation": "new"}));
    }
    let (post, arm) = (occ(&s, "Post"), occ(&s, "Arm"));
    let mesh = |b: &solidcraft_kernel::Body| b.mesh(&solidcraft_kernel::MeshTolerance::chord((b.size() * 1e-3).max(1e-3))).unwrap();
    let bodies = super::placed(&s);
    let of = |o: u64| bodies.iter().filter(|(path, _)| path.contains(&o)).map(|(_, b)| (mesh(b), b.size())).collect::<Vec<_>>();
    let (posts, arms) = (of(post), of(arm));
    assert!(posts.len() == 2 && arms.len() == 2, "two bodies a part");
    let mut overlapping = 0;
    for deg in [0.0f64, 5.0, 10.92, 11.5, 20.0, 45.0, 180.0, 300.0, 332.6] {
        let (sin, cos) = deg.to_radians().det_sin_cos();
        for (ma, sa) in &arms {
            let mut turned = ma.clone();
            for p in &mut turned.positions {
                *p = Vec3::new(p.x * cos - p.y * sin, p.x * sin + p.y * cos, p.z);
            }
            for (mb, sb) in &posts {
                let tol = 1e-4 * sa.max(*sb).max(1.0);
                for (x, y) in [(&turned, mb), (mb, &turned)] {
                    let (want, got) = (deepest_scanning(x, y, tol), super::deepest(x, y, tol).0);
                    assert_eq!(got.to_bits(), want.to_bits(), "{deg}°: {got} vs {want}");
                    overlapping += usize::from(want > tol);
                }
            }
        }
    }
    // The pins are in each other at every angle (seen at least one way round), and the plate
    // meets the block at some.
    assert!(overlapping > 9, "{overlapping}");
}

#[test]
fn occurrence_centres_use_exact_body_bounds() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Plate"}));
    run(&mut s, "component.from_bodies", json!({"bodies": ["Plate"]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Lid"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0]}));
    let c = super::centres(&s);
    assert_eq!(c.len(), 2);
    assert!((c[0].1.x - 5.0).abs() < 1e-4);
    assert!((c[1].1.x - 35.0).abs() < 1e-4);
}

#[test]
fn motion_play_records_pending_joint_bases_across_steps_contact_and_errors() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": [10], "name": "Rail"}));
    assert!((b_x(&s) - 20.0).abs() < 1e-6);
    assert!(s.pending_joint_bases.is_empty());
    let jid = s.doc.assembly.joints[0].id;
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 10], [100, -5]]}]}));
    // Multi-step play keeps earliest baseline [10.0].
    run(&mut s, "motion.play", json!({"study": "Push", "step": 25}));
    run(&mut s, "motion.play", json!({"study": "Push", "step": 50}));
    assert!((s.doc.assembly.joints[0].values[0] - 2.5).abs() < 1e-6);
    assert!((b_x(&s) - 12.5).abs() < 1e-6);
    assert_eq!(s.pending_joint_bases.get(&jid), Some(&(vec![10.0], Vec::new())));

    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![10.0]));
    assert!((s.doc.assembly.joints[0].captured.as_ref().unwrap()[0] - 2.5).abs() < 1e-6);

    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": true}));
    assert!((s.doc.assembly.joints[0].values[0] - 10.0).abs() < 1e-6);
    assert!((b_x(&s) - 20.0).abs() < 1e-6);
    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": false}));
    assert!((s.doc.assembly.joints[0].values[0] - 2.5).abs() < 1e-6);

    let idx = s.doc.feature_index(cp_id).unwrap();
    run(&mut s, "timeline.rollback", json!({"position": idx}));
    assert!((s.doc.assembly.joints[0].values[0] - 10.0).abs() < 1e-6);
    run(&mut s, "timeline.roll_to", json!({}));
    assert!((s.doc.assembly.joints[0].values[0] - 2.5).abs() < 1e-6);

    run(&mut s, "timeline.delete", json!({"feature": cp_id}));
    assert_eq!(s.doc.assembly.joints[0].base_values, None);
    assert!((s.doc.assembly.joints[0].values[0] - 10.0).abs() < 1e-6);
    assert!((b_x(&s) - 20.0).abs() < 1e-6);

    // With contact_enabled: true, motion.play stops at contact and capture_position -> suppress restores 10.0.
    run(&mut s, "contact.create", json!({"occurrences": ["A", "B"]}));
    let played = run(&mut s, "motion.play", json!({"study": "Push", "step": 100}));
    assert!(played["stopped_by_contact"].is_object(), "{played}");
    assert!((b_x(&s) - 10.0).abs() < 2e-3, "{}", b_x(&s));
    let cp_contact = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![10.0]));
    run(&mut s, "timeline.suppress", json!({"feature": cp_contact, "suppressed": true}));
    assert!((s.doc.assembly.joints[0].values[0] - 10.0).abs() < 1e-6);
    assert!((b_x(&s) - 20.0).abs() < 1e-6);
    run(&mut s, "timeline.delete", json!({"feature": cp_contact}));

    // Contact-at-start no-op leaves pending_joint_bases empty, and failing motion.play leaves it unchanged.
    run(&mut s, "joint.drive", json!({"joint": "Rail", "value": 0}));
    run(&mut s, "component.capture_position", json!({}));
    assert!(s.pending_joint_bases.is_empty());
    let noop = run(&mut s, "motion.play", json!({"study": "Push", "step": 100}));
    assert!(noop["stopped_by_contact"].is_object(), "{noop}");
    assert!(s.pending_joint_bases.is_empty());
    assert!(s.execute("motion.play", &json!({"study": "Missing", "step": 10})).is_err());
    assert!(s.pending_joint_bases.is_empty());
}

#[test]
fn motion_play_cylindrical_keying_one_dof_preserves_other_dof_expr() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "dist0", "expression": "5 mm"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "cylindrical", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": [0, "dist0"], "name": "Cyl"}),
    );
    run(&mut s, "motion.study", json!({"name": "Spin", "steps": 100, "keys": [{"joint": "Cyl", "index": 0, "points": [[0, 0], [100, 90]]}]}));
    run(&mut s, "motion.play", json!({"study": "Spin", "step": 50}));
    assert!((s.doc.assembly.joints[0].values[0] - 45.0_f64.to_radians()).abs() < 1e-6);
    assert!((s.doc.assembly.joints[0].values[1] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));

    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![0.0, 5.0]));
    assert_eq!(s.doc.assembly.joints[0].base_exprs, vec![None, Some("dist0".to_string())]);

    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": true}));
    assert!(s.doc.assembly.joints[0].values[0].abs() < 1e-9);
    assert!((s.doc.assembly.joints[0].values[1] - 5.0).abs() < 1e-9);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));

    run(&mut s, "parameters.change", json!({"name": "dist0", "expression": "12 mm"}));
    assert!((s.doc.assembly.joints[0].values[1] - 12.0).abs() < 1e-9);
    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": false}));
    assert!((s.doc.assembly.joints[0].values[0] - 45.0_f64.to_radians()).abs() < 1e-6);
    run(&mut s, "timeline.delete", json!({"feature": cp_id}));
    assert!(s.doc.assembly.joints[0].values[0].abs() < 1e-9);
    assert!((s.doc.assembly.joints[0].values[1] - 12.0).abs() < 1e-9);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(1), Some("dist0"));
}

#[test]
fn motion_play_clears_keyed_dof_expr_and_restores_across_capture_position() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": ["gap"], "name": "Rail"}));
    run(&mut s, "motion.study", json!({"name": "Slide", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 5], [100, 25]]}]}));
    run(&mut s, "motion.play", json!({"study": "Slide", "step": 50}));
    assert!((s.doc.assembly.joints[0].values[0] - 15.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);
    assert!((b_x(&s) - 25.0).abs() < 1e-6);

    let cp_id = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_values, Some(vec![5.0]));
    assert_eq!(s.doc.assembly.joints[0].base_exprs, vec![Some("gap".to_string())]);

    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": true}));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
    assert!((b_x(&s) - 15.0).abs() < 1e-6);

    let idx = s.doc.feature_index(cp_id).unwrap();
    run(&mut s, "timeline.suppress", json!({"feature": cp_id, "suppressed": false}));
    run(&mut s, "timeline.rollback", json!({"position": idx}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
    run(&mut s, "timeline.roll_to", json!({}));
    run(&mut s, "timeline.delete", json!({"feature": cp_id}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);

    // Same-value step 0 still clears j.exprs and records base_exprs = [Some("gap")].
    run(&mut s, "motion.play", json!({"study": "Slide", "step": 0}));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);
    let cp_same = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();
    assert_eq!(s.doc.assembly.joints[0].base_exprs, vec![Some("gap".to_string())]);
    run(&mut s, "timeline.suppress", json!({"feature": cp_same, "suppressed": true}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
}

#[test]
fn motion_play_same_value_after_cp1_creates_cp2_and_prevents_expr_resurrection() {
    let mut s = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    let a = occ(&s, "A");
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "5 mm"}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "values": ["gap"], "name": "Rail"}));
    run(&mut s, "motion.study", json!({"name": "Slide", "steps": 100, "keys": [{"joint": "Rail", "points": [[0, 5], [100, 25]]}]}));
    let _cp_prev = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();

    // Playing step 0 (same numeric value 5.0) clears "gap"; capture_position {} must create CP_cleared.
    run(&mut s, "motion.play", json!({"study": "Slide", "step": 0}));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);
    let cp_cleared = run(&mut s, "component.capture_position", json!({}))["feature"].as_u64().unwrap();

    // Changing "gap" must NOT resurrect "gap" onto Rail.
    run(&mut s, "parameters.change", json!({"name": "gap", "expression": "20 mm"}));
    assert!((s.doc.assembly.joints[0].values[0] - 5.0).abs() < 1e-6);
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), None);

    // Suppressing CP_cleared restores "gap" (20 mm).
    run(&mut s, "timeline.suppress", json!({"feature": cp_cleared, "suppressed": true}));
    assert_eq!(s.doc.assembly.joints[0].exprs.value(0), Some("gap"));
    assert!((s.doc.assembly.joints[0].values[0] - 20.0).abs() < 1e-6);
}

fn slider_and_hinge_with_params() -> Session {
    let mut s = rail();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Door"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 20, "height": 10, "corner": [0, 30, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "joint.create",
        json!({
            "type": "revolute",
            "name": "Hinge",
            "flip": true,
            "a": {"occurrence": "A", "point": [0, 30, 0], "z": [0, 0, 1]},
            "b": {"occurrence": "Door", "point": [0, 30, 0], "z": [0, 0, 1]}
        }),
    );
    run(&mut s, "parameters.add", json!({"name": "stroke", "expression": "20 mm"}));
    run(&mut s, "parameters.add", json!({"name": "sweep", "expression": "60 deg"}));
    s
}

#[test]
fn motion_study_key_expressions_follow_parameters_and_configurations() {
    let mut s = slider_and_hinge_with_params();
    let hinge_deg = |s: &mut Session| {
        run(s, "joint.list", json!({}))["joints"]
            .as_array()
            .and_then(|a| a.iter().find(|j| j["name"] == "Hinge").cloned())
            .and_then(|j| j["values"][0]["value"].as_f64())
            .unwrap_or(f64::NAN)
    };
    // Out-of-order points must stay aligned with their sorted expressions.
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Travel",
            "steps": 10,
            "keys": [
                {"joint": "Rail", "points": [[10, "stroke"], [0, 0], [5, "stroke / 2"]]},
                {"joint": "Hinge", "points": [[0, 0], [10, "sweep"]]}
            ]
        }),
    );
    let listed = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["keys"][0]["expressions"], json!([null, "stroke / 2", "stroke"]), "{listed}");
    assert_eq!(listed["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [5.0, 10.0], [10.0, 20.0]]), "{listed}");
    assert_eq!(listed["studies"][0]["keys"][1]["expressions"], json!([null, "sweep"]), "{listed}");
    let hinge_listed = |l: &Value| l["studies"][0]["keys"][1]["points"][1][1].as_f64().unwrap_or(f64::NAN);
    assert!((hinge_listed(&listed) - 60.0).abs() < 1e-9, "{listed}");

    // Changing parameters updates list, play, export, plot, interference and trace.
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "40 mm"}));
    run(&mut s, "parameters.change", json!({"name": "sweep", "expression": "90 deg"}));
    let listed = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [5.0, 20.0], [10.0, 40.0]]), "{listed}");
    assert!((hinge_listed(&listed) - 90.0).abs() < 1e-9, "{listed}");

    run(&mut s, "motion.play", json!({"study": "Travel", "step": 5}));
    assert!((b_x(&s) - 30.0).abs() < 1e-6, "step 5 expected 30, got {}", b_x(&s));
    assert!((hinge_deg(&mut s) - 45.0).abs() < 1e-6);

    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s) - 50.0).abs() < 1e-6, "step 10 expected 50, got {}", b_x(&s));
    assert!((hinge_deg(&mut s) - 90.0).abs() < 1e-6);

    let exported = run(&mut s, "motion.export", json!({"study": "Travel", "samples": 3}));
    let bx_last = exported["samples"][2]["positions"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["occurrence"] == "B:1"))
        .and_then(|p| p["pose"]["origin"][0].as_f64())
        .unwrap_or(f64::NAN);
    let bx_first = exported["samples"][0]["positions"]
        .as_array()
        .and_then(|a| a.iter().find(|p| p["occurrence"] == "B:1"))
        .and_then(|p| p["pose"]["origin"][0].as_f64())
        .unwrap_or(f64::NAN);
    assert!((bx_last - bx_first - 40.0).abs() < 1e-6, "{exported}");

    let plotted = run(&mut s, "motion.plot", json!({"study": "Travel", "samples": 3}));
    let rail_vals = &plotted["joints"][0]["value"];
    assert!((rail_vals[2].as_f64().unwrap_or(f64::NAN) - 40.0).abs() < 1e-6, "{plotted}");
    let hinge_vals = &plotted["joints"][1]["value"];
    assert!((hinge_vals[2].as_f64().unwrap_or(f64::NAN) - 90.0).abs() < 1e-6, "{plotted}");

    let start_x = b_x(&s);
    let traced = run(&mut s, "motion.trace", json!({"occurrence": "B", "point": [start_x, 0, 0], "study": "Travel", "samples": 3}));
    let pts = traced["points"].as_array().unwrap();
    assert!((pts[2][0].as_f64().unwrap() - pts[0][0].as_f64().unwrap() - 40.0).abs() < 1e-6, "{traced}");

    // Add a stop block at x 45..55 to check `motion.interference` sees the updated stroke.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Stop"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [45, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let inter_long = run(&mut s, "motion.interference", json!({"study": "Travel", "occurrences": ["B", "Stop"], "samples": 5}));
    assert_eq!(inter_long["clear"], false, "{inter_long}");

    // Configuration rows switch parameter values and the study follows immediately.
    run(&mut s, "config.configure", json!({"params": ["stroke", "sweep"]}));
    run(&mut s, "config.row", json!({"name": "Short", "values": {"param:stroke": "12 mm", "param:sweep": "30 deg"}}));
    run(&mut s, "config.row", json!({"name": "Long", "values": {"param:stroke": "50 mm", "param:sweep": "120 deg"}}));
    run(&mut s, "config.activate", json!({"row": "Short"}));
    let listed_short = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed_short["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [5.0, 6.0], [10.0, 12.0]]), "{listed_short}");
    assert!((hinge_listed(&listed_short) - 30.0).abs() < 1e-9, "{listed_short}");
    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s) - 22.0).abs() < 1e-6);
    assert!((hinge_deg(&mut s) - 30.0).abs() < 1e-6);
    let inter_short = run(&mut s, "motion.interference", json!({"study": "Travel", "occurrences": ["B", "Stop"], "samples": 5}));
    assert_eq!(inter_short["clear"], true, "{inter_short}");

    run(&mut s, "config.activate", json!({"row": "Long"}));
    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s) - 60.0).abs() < 1e-6);
    assert!((hinge_deg(&mut s) - 120.0).abs() < 1e-6);
}

#[test]
fn motion_study_plain_values_omit_exprs_and_editing_drops_exprs() {
    let mut s = slider_and_hinge_with_params();
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Plain",
            "steps": 10,
            "keys": [
                {"joint": "Rail", "points": [[0, 0], [10, "10 mm"]]},
                {"joint": "Hinge", "points": [[0, 0], [10, "45 deg"]]}
            ]
        }),
    );
    assert!(s.doc.assembly.studies[0].keys.iter().all(|k| !k.has_exprs()));
    let listed = run(&mut s, "motion.list", json!({}));
    assert!(listed["studies"][0]["keys"][0].get("expressions").is_none(), "{listed}");
    assert!(listed["studies"][0]["keys"][1].get("expressions").is_none(), "{listed}");

    // Make it parametric, then overwrite with a plain number: expression must drop.
    run(&mut s, "motion.study", json!({"study": "Plain", "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    assert!(s.doc.assembly.studies[0].keys[0].has_exprs());
    run(&mut s, "motion.study", json!({"study": "Plain", "keys": [{"joint": "Rail", "points": [[0, 0], [10, 15]]}]}));
    assert!(!s.doc.assembly.studies[0].keys[0].has_exprs());
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "50 mm"}));
    run(&mut s, "motion.play", json!({"study": "Plain", "step": 10}));
    assert!((b_x(&s) - 25.0).abs() < 1e-6);
}

#[test]
fn motion_study_parameter_rename_users_and_delete_protection() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "motion.study", json!({"name": "Travel", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    let users = run(&mut s, "parameters.users", json!({"name": "stroke"}));
    assert!(
        users["users"]
            .as_array()
            .is_some_and(|a| a.iter().any(|u| u["type"] == "joint" && u["input"].as_str().is_some_and(|i| i.contains("motion study Travel")))),
        "{users}"
    );
    let err = s.execute("parameters.delete", &json!({"name": "stroke"})).unwrap_err().to_string();
    assert!(err.contains("motion study Travel"), "{err}");

    run(&mut s, "parameters.rename", json!({"name": "stroke", "new_name": "travel_dist"}));
    let listed = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["keys"][0]["expressions"], json!([null, "travel_dist"]), "{listed}");
    run(&mut s, "parameters.change", json!({"name": "travel_dist", "expression": "35 mm"}));
    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s) - 45.0).abs() < 1e-6);
}

#[test]
fn motion_study_broken_expression_errors_on_eval_and_reports_in_list() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "motion.study", json!({"name": "Travel", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "30 deg", "unit": "deg"}));

    for (cmd, p) in [
        ("motion.play", json!({"study": "Travel", "step": 10})),
        ("motion.export", json!({"study": "Travel", "samples": 2})),
        ("motion.plot", json!({"study": "Travel", "samples": 3})),
        ("motion.interference", json!({"study": "Travel", "samples": 2})),
        ("motion.trace", json!({"occurrence": "B", "point": [20, 0, 0], "study": "Travel", "samples": 2})),
    ] {
        let err = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(err.contains("Travel") && err.contains("Rail") && err.contains("stroke"), "{cmd}: {err}");
    }

    let listed = run(&mut s, "motion.list", json!({}));
    assert!(listed["studies"][0]["errors"].as_array().is_some_and(|e| !e.is_empty()), "{listed}");
    assert_eq!(listed["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [10.0, 20.0]]), "{listed}");

    // Fixing the unit restores normal evaluation.
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "16 mm", "unit": "mm"}));
    let listed = run(&mut s, "motion.list", json!({}));
    assert!(listed["studies"][0].get("errors").is_none(), "{listed}");
    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s) - 26.0).abs() < 1e-6);
}

#[test]
fn associative_trace_follows_parametric_study_and_warns_when_broken() {
    let mut s = hinged_plates(0.0);
    run(&mut s, "parameters.add", json!({"name": "sweep", "expression": "60 deg"}));
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 6, "keys": [{"joint": "Hinge", "points": [[0, 0], [6, "sweep"]]}]}));
    let kept = run(&mut s, "motion.trace.keep", json!({"occurrence": "Lid", "point": [0, 30, 3], "study": "Turn", "samples": 7}));
    let sketch_id = kept["sketch"].as_u64().unwrap();
    let end_point = |s: &Session| s.doc.sketch(sketch_id).unwrap().wires[0].fit.last().copied().unwrap();
    let before = end_point(&s);
    run(&mut s, "parameters.change", json!({"name": "sweep", "expression": "120 deg"}));
    let after = end_point(&s);
    assert!(before.dist(after) > 10.0, "expected trace endpoint to move: {before:?} -> {after:?}");
    assert!(s.model.result(sketch_id).and_then(|r| r.warning.as_ref()).is_none());

    run(&mut s, "parameters.change", json!({"name": "sweep", "expression": "10 mm", "unit": "mm"}));
    let warn = s.model.result(sketch_id).and_then(|r| r.warning.clone()).unwrap_or_default();
    assert!(warn.contains("Motion Trace:") && warn.contains("last successful"), "{warn}");
    assert_eq!(end_point(&s), after, "last successful curve must be retained");

    run(&mut s, "parameters.change", json!({"name": "sweep", "expression": "90 deg", "unit": "deg"}));
    assert!(s.model.result(sketch_id).and_then(|r| r.warning.as_ref()).is_none());
}

/// What a kept trace reads is gathered along the joints from its part, a pass for each link of a
/// chain: whether a joint's end is grounded is looked up, not searched for through the design on
/// every pass. A trace at the end of a chain of 3,000 hinges took 19 s for each refresh.
/// The time is the thread's CPU time: beside 80 busy processes the gathering's wall-clock time
/// passed the bound in 3 runs of 3, with the work unchanged.
#[test]
fn a_trace_at_the_end_of_a_long_chain_gathers_its_joints_in_a_fraction_of_a_second() {
    let mut s = Session::default();
    run(
        &mut s,
        "solid.box",
        json!({"length": 40.0, "width": 40.0, "height": 3.0, "corner": [-20.0, -40.0, 0.0], "operation": "new", "body_name": "BasePlate"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"length": 40.0, "width": 40.0, "height": 3.0, "corner": [-20.0, 0.0, 0.0], "operation": "new", "body_name": "LidPlate"}),
    );
    run(&mut s, "component.create", json!({"name": "Base", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["BasePlate"], "component": "Base"}));
    run(&mut s, "component.create", json!({"name": "Lid", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["LidPlate"], "component": "Lid"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "flip": true,
        "a": {"occurrence": "Base", "point": [0.0, 0.0, 3.0], "z": [1.0, 0.0, 0.0]},
        "b": {"occurrence": "Lid", "point": [0.0, 0.0, 3.0], "z": [1.0, 0.0, 0.0]}}),
    );
    let hinge = s.doc.assembly.joints[0].clone();
    let lid = s.doc.occurrences.iter().find(|o| o.id == hinge.b.occurrence).unwrap().clone();
    // 3,000 more lids, each hinged to the one before; the joints are listed from the base out, so
    // gathering from the far end takes one link a pass.
    let d = s.doc_mut();
    let mut next = d.next_id;
    let mut prev = lid.id;
    for _ in 0..3000 {
        let mut o = lid.clone();
        (o.id, o.name) = (next, format!("Lid:{next}"));
        let mut j = hinge.clone();
        (j.id, j.name) = (next + 1, format!("Hinge{}", next + 1));
        (j.a.occurrence, j.b.occurrence) = (prev, o.id);
        d.occurrences.push(o);
        d.assembly.joints.push(j);
        prev = next;
        next += 2;
    }
    d.next_id = next;
    let last = s.doc.assembly.joints.last().unwrap().id;
    let trace = solidcraft_doc::motion::MotionTrace {
        sketch: 0,
        wire: String::new(),
        occurrence: vec![prev],
        point: solidcraft_doc::joints::JointOrigin::new(prev, hinge.b.snap.clone()),
        motion: solidcraft_doc::motion::TraceMotion::Joint { joint: last, index: 0, from: json!(0), to: json!(1) },
        samples: None,
        seeds: Vec::new(),
    };
    let started = solidcraft_testkit::CpuClock::start();
    let (occurrences, joints) = super::associative::graph(&s, &trace);
    let took = started.elapsed();
    // Every lid, the base the first hinge holds it to, and every hinge.
    assert_eq!(occurrences, s.doc.occurrences.iter().map(|o| o.id).collect::<std::collections::BTreeSet<u64>>());
    assert_eq!(joints, s.doc.assembly.joints.iter().map(|j| j.id).collect::<std::collections::BTreeSet<u64>>());
    assert!(took < std::time::Duration::from_secs(2), "gathering the chain took {took:?}");
}

#[test]
fn motion_study_exprs_survive_save_open_and_reject_mismatched_lengths() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "motion.study", json!({"name": "Travel", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    let saved = s.doc.to_json();
    let reopened = solidcraft_doc::Document::from_json(&saved).unwrap();
    let mut s2 = Session::new(reopened);
    run(&mut s2, "parameters.change", json!({"name": "stroke", "expression": "28 mm"}));
    let listed = run(&mut s2, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [10.0, 28.0]]), "{listed}");
    assert_eq!(listed["studies"][0]["keys"][0]["expressions"], json!([null, "stroke"]), "{listed}");
    run(&mut s2, "motion.play", json!({"study": "Travel", "step": 10}));
    assert!((b_x(&s2) - 38.0).abs() < 1e-6);

    let mut damaged: Value = serde_json::from_str(&saved).unwrap();
    damaged["assembly"]["studies"][0]["keys"][0]["exprs"] = json!([null, "stroke", "stroke"]);
    let err = solidcraft_doc::format::read(&damaged.to_string()).unwrap_err().to_string();
    assert!(err.contains("more expressions than points"), "{err}");
}

#[test]
fn joint_edit_type_change_across_units_drops_study_exprs() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "motion.study", json!({"name": "Travel", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    assert!(s.doc.assembly.studies[0].keys[0].has_exprs());
    run(&mut s, "joint.edit", json!({"joint": "Rail", "type": "revolute"}));
    assert!(!s.doc.assembly.studies[0].keys[0].has_exprs());
    run(&mut s, "motion.play", json!({"study": "Travel", "step": 10}));
}

/// A study key on a value the joint's new type no longer has goes with the change, as a deleted
/// joint's keys go. A cylindrical joint's turn (value 0) and slide (value 1) keyed, then the joint
/// made a slider, which has one value: the slide's key stayed, played into a second value the
/// slider has not got, and `motion.study` refused the keys listed back ("joint 7 has no moving
/// value 1").
#[test]
fn a_key_on_a_value_a_joint_loses_with_its_type_goes() {
    let mut s = rail();
    run(&mut s, "joint.edit", json!({"joint": "Rail", "type": "cylindrical"}));
    let keys = json!([{"joint": "Rail", "points": [[0, 10], [10, 20]]}, {"joint": "Rail", "index": 1, "points": [[0, 0], [10, 90]]}]);
    run(&mut s, "motion.study", json!({"name": "Spin", "steps": 10, "keys": keys}));
    run(&mut s, "joint.edit", json!({"joint": "Rail", "type": "slider"}));
    let listed = run(&mut s, "motion.list", json!({}))["studies"][0]["keys"].clone();
    assert_eq!(listed.as_array().map(Vec::len), Some(1), "{listed}");
    assert_eq!(listed[0]["index"], 0, "{listed}");
    run(&mut s, "motion.study", json!({"study": "Spin", "keys": listed}));
    run(&mut s, "motion.play", json!({"study": "Spin", "step": 5}));
    let rail = s.doc.assembly.joints.iter().find(|j| j.name == "Rail").map(|j| j.values.len());
    assert_eq!(rail, Some(1), "the slider keeps its one value");
    // The type change undone, the joint is cylindrical again with both keys.
    for _ in 0..3 {
        if s.doc.assembly.joints.iter().any(|j| j.name == "Rail" && j.kind == solidcraft_doc::joints::JointKind::Cylindrical) {
            break;
        }
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(s.doc.assembly.studies[0].keys.len(), 2);
}
#[test]
fn motion_list_round_trips_expressions_through_motion_study() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "motion.study", json!({"name": "Travel", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}]}));
    let listed = run(&mut s, "motion.list", json!({}));
    let study_id = listed["studies"][0]["id"].clone();
    let listed_keys = listed["studies"][0]["keys"].clone();
    assert_eq!(listed_keys[0]["points"], json!([[0.0, 0.0], [10.0, 20.0]]), "{listed}");
    assert_eq!(listed_keys[0]["expressions"], json!([null, "stroke"]), "{listed}");

    // Resubmitting `motion.list` keys unchanged preserves parameter links.
    run(&mut s, "motion.study", json!({"study": study_id, "keys": listed_keys.clone()}));
    run(&mut s, "motion.study", json!({"name": "TravelCopy", "steps": 10, "keys": listed_keys}));
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "42 mm"}));
    let after = run(&mut s, "motion.list", json!({}));
    assert_eq!(after["studies"][0]["keys"][0]["expressions"], json!([null, "stroke"]), "{after}");
    assert_eq!(after["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [10.0, 42.0]]), "{after}");
    assert_eq!(after["studies"][1]["keys"][0]["expressions"], json!([null, "stroke"]), "{after}");
    assert_eq!(after["studies"][1]["keys"][0]["points"], json!([[0.0, 0.0], [10.0, 42.0]]), "{after}");
    run(&mut s, "motion.play", json!({"study": "TravelCopy", "step": 10}));
    assert!((b_x(&s) - 52.0).abs() < 1e-6);

    // Inline string values in `points` override parallel `expressions`.
    run(
        &mut s,
        "motion.study",
        json!({"study": "Travel", "keys": [{"joint": "Rail", "points": [[0, 0], [10, "15 mm"]], "expressions": [null, "stroke"]}]}),
    );
    let overridden = run(&mut s, "motion.list", json!({}));
    assert!(overridden["studies"][0]["keys"][0].get("expressions").is_none(), "{overridden}");
    assert_eq!(overridden["studies"][0]["keys"][0]["points"], json!([[0.0, 0.0], [10.0, 15.0]]), "{overridden}");

    // Invalid parallel `expressions` fail clearly.
    for bad_exprs in [json!("stroke"), json!([null]), json!([null, 20])] {
        assert!(
            s.execute(
                "motion.study",
                &json!({"study": "Travel", "keys": [{"joint": "Rail", "points": [[0, 0], [10, 20]], "expressions": bad_exprs}]}),
            )
            .is_err(),
            "{bad_exprs}"
        );
    }
}

#[test]
fn motion_study_easings_and_step_t_curve_formulas_drive_and_round_trip() {
    let mut s = slider_and_hinge_with_params();
    // 1. Easing segments (`ease_in` and `step`).
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Eased",
            "steps": 20,
            "keys": [{
                "joint": "Rail",
                "points": [[0, 0], [10, 40], [20, 0]],
                "easings": ["ease_in", "step"]
            }]
        }),
    );
    let listed = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["keys"][0]["easings"], json!(["ease_in", "step"]), "{listed}");
    run(&mut s, "motion.play", json!({"study": "Eased", "step": 5}));
    // ease_in(0.5) = 0.25 => 10 mm displacement on B starting at x = 10 => x = 20.
    assert!((b_x(&s) - 20.0).abs() < 1e-6, "got {}", b_x(&s));
    run(&mut s, "motion.play", json!({"study": "Eased", "step": 15}));
    // step holds 40 mm until step == 20 => x = 50.
    assert!((b_x(&s) - 50.0).abs() < 1e-6, "got {}", b_x(&s));

    // 2. Continuous `curves` formula using local `t` and `step` plus design parameter `stroke`.
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "CurveFormula",
            "steps": 10,
            "keys": [{
                "joint": "Rail",
                "points": [[0, 0], [10, 20]],
                "curves": ["stroke * t^2 + step * 0.5 mm"]
            }]
        }),
    );
    let listed2 = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed2["studies"][1]["keys"][0]["curves"], json!(["stroke * t^2 + step * 0.5 mm"]), "{listed2}");
    // stroke = 20 mm; at step = 5 (t = 0.5): 20 * 0.25 + 5 * 0.5 = 7.5 mm -> b_x = 17.5.
    run(&mut s, "motion.play", json!({"study": "CurveFormula", "step": 5}));
    assert!((b_x(&s) - 17.5).abs() < 1e-6, "got {}", b_x(&s));

    // Export across 3 steps and confirm curves evaluate live against parameter edits.
    run(&mut s, "parameters.change", json!({"name": "stroke", "expression": "40 mm"}));
    let exported = run(&mut s, "motion.export", json!({"study": "CurveFormula", "samples": 3}));
    let rows = exported["samples"].as_array().unwrap();
    let x_at = |idx: usize| {
        rows[idx]["positions"].as_array().unwrap().iter().find(|p| p["occurrence"] == "B:1").unwrap()["pose"]["origin"][0].as_f64().unwrap()
    };
    assert!((x_at(1) - x_at(0) - (40.0 * 0.25 + 2.5)).abs() < 1e-6, "got 0={}, 1={}", x_at(0), x_at(1));
    assert!((x_at(2) - x_at(0) - (40.0 + 5.0)).abs() < 1e-6, "got 0={}, 2={}", x_at(0), x_at(2));
    let plotted = run(&mut s, "motion.plot", json!({"study": "CurveFormula", "samples": 3}));
    let vals = &plotted["joints"][0]["value"];
    assert!((vals[0].as_f64().unwrap() - 0.0).abs() < 1e-6, "{plotted}");
    assert!((vals[1].as_f64().unwrap() - 12.5).abs() < 1e-6, "{plotted}");
    assert!((vals[2].as_f64().unwrap() - 45.0).abs() < 1e-6, "{plotted}");

    // 3. Mid-interval curve evaluation error (e.g. divide by zero at t = 0.25, missed by endpoint/midpoint check)
    // propagates cleanly across play, export, trace, plot, and export_animation instead of falling back silently.
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Singularity",
            "steps": 4,
            "keys": [{
                "joint": "Rail",
                "points": [[0, 0], [4, 20]],
                "curves": ["10 mm / (t - 0.25)"]
            }]
        }),
    );
    assert!(s.execute("motion.play", &json!({"study": "Singularity", "step": 1})).is_err());
    assert!(s.execute("motion.export", &json!({"study": "Singularity", "samples": 5})).is_err());
    assert!(s.execute("motion.trace", &json!({"study": "Singularity", "occurrence": "B", "point": [20, 5, 5], "samples": 5})).is_err());
    assert!(s.execute("motion.plot", &json!({"study": "Singularity", "samples": 5})).is_err());
    let anim_dir = out_dir("curve_err");
    let anim_gif = anim_dir.join("err.gif");
    assert!(
        super::animation::export_with(
            &s,
            &json!({"study": "Singularity", "path": anim_gif.to_string_lossy(), "samples": 5, "width": 16, "height": 16}),
            Some(&cpu),
        )
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&anim_dir);

    // 4. Unsorted or duplicate points are rejected when per-segment easings or curves are supplied,
    // while unsorted points without segment metadata still sort as before.
    let err_easing = s
        .execute(
            "motion.study",
            &json!({"name": "BadOrderE", "steps": 20, "keys": [{"joint": "Rail", "points": [[20, 0], [0, 1], [10, 2]], "easings": ["step", "linear"]}]}),
        )
        .unwrap_err()
        .to_string();
    assert!(err_easing.contains("strictly increasing"), "{err_easing}");
    let err_curve = s
        .execute(
            "motion.study",
            &json!({"name": "BadOrderC", "steps": 20, "keys": [{"joint": "Rail", "points": [[0, 0], [0, 5], [10, 10]], "curves": [null, "step * 1 mm"]}]}),
        )
        .unwrap_err()
        .to_string();
    assert!(err_curve.contains("strictly increasing"), "{err_curve}");
    assert!(
        s.execute("motion.study", &json!({"name": "PlainUnsorted", "steps": 20, "keys": [{"joint": "Rail", "points": [[20, 10], [0, 0]]}]}),).is_ok()
    );
}

#[test]
fn motion_study_config_and_param_keys_drive_models_export_and_preserve_doc() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "len", "expression": "10 mm"}));
    run(&mut s, "component.create", json!({"name": "Tag"}));
    run(&mut s, "solid.box", json!({"length": "len", "width": 10, "height": 10, "corner": [0, 60, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "config.configure", json!({"params": ["stroke", "len"]}));
    run(&mut s, "config.row", json!({"name": "Compact", "values": {"param:stroke": "12 mm", "param:len": "10 mm"}}));
    run(&mut s, "config.row", json!({"name": "Extended", "values": {"param:stroke": "40 mm", "param:len": "20 mm"}}));

    // Reject bad step, unknown configuration, unknown parameter, and bad expression atomically.
    for bad_req in [
        json!({"name": "BadStep", "steps": 10, "configs": [{"step": 11, "config": "Compact"}]}),
        json!({"name": "BadCfg", "steps": 10, "configs": [{"step": 0, "config": "Missing"}]}),
        json!({"name": "BadParamStep", "steps": 10, "params": [{"step": 11, "name": "len", "value": "15 mm"}]}),
        json!({"name": "BadParamName", "steps": 10, "params": [{"step": 0, "name": "nope", "value": "15 mm"}]}),
        json!({"name": "BadParamExpr", "steps": 10, "params": [{"step": 0, "name": "len", "value": "1 +"}]}),
    ] {
        assert!(s.execute("motion.study", &bad_req).is_err(), "{bad_req}");
    }
    assert!(s.doc.assembly.studies.is_empty());

    // Combined joint + config + param study (entered out of step order to test sorting).
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "Modes",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}],
            "configs": [{"step": 6, "config": "Extended"}, {"step": 0, "config": "Compact"}],
            "params": [{"step": 8, "name": "stroke", "value": "55 mm"}, {"step": 3, "name": "len", "value": "30 mm"}]
        }),
    );

    // Renaming a configuration row updates study.configs automatically.
    run(&mut s, "config.row", json!({"name": "Compact", "rename": "Narrow"}));
    let listed = run(&mut s, "motion.list", json!({}));
    assert_eq!(listed["studies"][0]["configs"], json!([{"step": 0, "config": "Narrow"}, {"step": 6, "config": "Extended"}]), "{listed}");
    assert_eq!(
        listed["studies"][0]["params"],
        json!([{"step": 3, "name": "len", "value": "30 mm"}, {"step": 8, "name": "stroke", "value": "55 mm"}]),
        "{listed}"
    );

    // Step 5: Narrow (stroke = 12, Rail = 6) + len override = 30.
    run(&mut s, "motion.play", json!({"study": "Modes", "step": 5}));
    assert_eq!(s.doc.configs.active.as_deref(), Some("Narrow"));
    assert_eq!(s.doc.param("len").map(|p| p.expr.as_str()), Some("30 mm"));
    assert!((b_x(&s) - 16.0).abs() < 1e-6, "got {}", b_x(&s));

    // Step 10: Extended + stroke override = 55 => Rail = 55 -> b_x = 65.
    run(&mut s, "motion.play", json!({"study": "Modes", "step": 10}));
    assert_eq!(s.doc.configs.active.as_deref(), Some("Extended"));
    assert_eq!(s.doc.param("stroke").map(|p| p.expr.as_str()), Some("55 mm"));
    assert!((b_x(&s) - 65.0).abs() < 1e-6, "got {}", b_x(&s));

    // Export and animation run on a scratch copy without mutating the live document.
    let before = s.doc.clone();
    let exported = run(&mut s, "motion.export", json!({"study": "Modes", "samples": 3}));
    assert_eq!(*s.doc, *before, "motion.export must not mutate live document");
    let rows = exported["samples"].as_array().unwrap();
    let x_at = |idx: usize| {
        rows[idx]["positions"].as_array().unwrap().iter().find(|p| p["occurrence"] == "B:1").unwrap()["pose"]["origin"][0].as_f64().unwrap()
    };
    assert!((x_at(1) - x_at(0) - 6.0).abs() < 1e-6, "step 5 uses Narrow stroke=12 => dx=6: {} vs {}", x_at(0), x_at(1));
    assert!((x_at(2) - x_at(0) - 55.0).abs() < 1e-6, "step 10 uses override stroke=55 => dx=55: {} vs {}", x_at(0), x_at(2));

    let dir = out_dir("cfg_anim");
    let frames = dir.join("frames");
    super::animation::export_with(
        &s,
        &json!({"study": "Modes", "path": frames.to_string_lossy(), "samples": 2, "width": 64, "height": 48}),
        Some(&cpu),
    )
    .unwrap();
    assert_eq!(*s.doc, *before, "motion.export_animation must not mutate live document");
    assert_ne!(std::fs::read(frames.join("frame-0001.png")).unwrap(), std::fs::read(frames.join("frame-0002.png")).unwrap());
    let _ = std::fs::remove_dir_all(&dir);

    // Config/param-only study (no joint keys): creates, plays, and exports cleanly.
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "ParamOnly",
            "steps": 10,
            "keys": [],
            "configs": [{"step": 0, "config": "Narrow"}, {"step": 10, "config": "Extended"}],
            "params": [{"step": 5, "name": "len", "value": "45 mm"}]
        }),
    );
    run(&mut s, "motion.play", json!({"study": "ParamOnly", "step": 6}));
    assert_eq!(s.doc.configs.active.as_deref(), Some("Narrow"));
    assert_eq!(s.doc.param("len").map(|p| p.expr.as_str()), Some("45 mm"));
    run(&mut s, "motion.play", json!({"study": "ParamOnly", "step": 10}));
    assert_eq!(s.doc.configs.active.as_deref(), Some("Extended"));
    let exported_only = run(&mut s, "motion.export", json!({"study": "ParamOnly", "samples": 3}));
    assert_eq!(exported_only["samples"].as_array().unwrap().len(), 3);
}

#[test]
fn motion_play_backward_restores_pre_key_model_baseline() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
    run(&mut s, "solid.box", json!({"length": "width", "width": 10, "height": 10}));
    run(&mut s, "motion.study", json!({"name": "WidthStep", "steps": 20, "params": [{"step": 10, "name": "width", "value": "20 mm"}]}));
    run(&mut s, "motion.play", json!({"study": "WidthStep", "step": 20}));
    assert_eq!(s.doc.param("width").map(|p| p.expr.as_str()), Some("20 mm"));
    run(&mut s, "motion.play", json!({"study": "WidthStep", "step": 0}));
    assert_eq!(s.doc.param("width").map(|p| p.expr.as_str()), Some("10 mm"));
}

#[test]
fn motion_study_config_rebuild_errors_fail_unless_param_key_repairs_them() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "pad", "expression": "2 mm"}));
    run(&mut s, "component.create", json!({"name": "Pad"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [0, 80, 0]}));
    run(&mut s, "solid.fillet", json!({"edges": [[10, 80, 20]], "radius": "pad"}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "config.configure", json!({"params": ["pad"]}));
    run(&mut s, "config.row", json!({"name": "Good", "values": {"param:pad": "2 mm"}}));
    // Non-positive fillet radius is a valid parameter value (`-1 mm`), but causes fillet rebuild to fail.
    run(&mut s, "config.row", json!({"name": "Broken", "values": {"param:pad": "-1 mm"}}));

    run(
        &mut s,
        "motion.study",
        json!({"name": "BrokenCfgStudy", "steps": 10, "keys": [{"joint": "Rail", "points": [[0, 0], [10, 10]]}], "configs": [{"step": 0, "config": "Good"}, {"step": 6, "config": "Broken"}]}),
    );
    assert!(s.execute("motion.export", &json!({"study": "BrokenCfgStudy", "samples": 3})).is_err());
    assert!(s.execute("motion.play", &json!({"study": "BrokenCfgStudy", "step": 8})).is_err());

    // A parameter override on the same step that repairs `pad` lets export succeed cleanly.
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "RepairedCfgStudy",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [10, 10]]}],
            "configs": [{"step": 0, "config": "Good"}, {"step": 6, "config": "Broken"}],
            "params": [{"step": 6, "name": "pad", "value": "3 mm"}]
        }),
    );
    let r = run(&mut s, "motion.export", json!({"study": "RepairedCfgStudy", "samples": 3}));
    assert_eq!(r["samples"].as_array().unwrap().len(), 3);
}

#[test]
fn motion_export_keeps_sampled_pose_across_model_key_transition_with_rear_contact() {
    let mut s = rail();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "bump_y", "expression": "80 mm"}));
    // Initially `bump_y = 80` keeps Bump clear while B travels `0 -> 25` (`world X = [35, 45]`); at step 6
    // (after step 5 passes `31..=34`), `bump_y = 0` places Bump at `X = [31, 34]` behind B (`[35, 45]`) and in
    // front of baseline `Rail = 10` (`[20, 30]`). Resetting B to baseline before sweeping to `30` would hit Bump.
    run(&mut s, "component.create", json!({"name": "Bump"}));
    run(&mut s, "solid.box", json!({"length": 3, "width": 10, "height": 10, "corner": [31, "bump_y", 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Bump", "grounded": true}));
    run(&mut s, "contact.create", json!({"occurrences": ["B", "Bump"]}));
    run(&mut s, "contact.enable_sets", json!({}));
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "PassBehind",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [5, 25], [10, 30]]}],
            "params": [{"step": 6, "name": "bump_y", "value": "0 mm"}]
        }),
    );
    let exported = run(&mut s, "motion.export", json!({"study": "PassBehind", "samples": 3}));
    let rows = exported["samples"].as_array().unwrap();
    assert!(rows[2]["stopped_by_contact"].is_null(), "resetting to 0 would falsely hit rear bumper: {exported}");
    let bx_final = rows[2]["positions"].as_array().unwrap().iter().find(|p| p["occurrence"] == "B:1").unwrap()["pose"]["origin"][0].as_f64().unwrap();
    assert!((bx_final - 20.0).abs() < 1e-6, "got {bx_final}");
}

#[test]
fn motion_study_keyed_curve_validation_and_dependent_param_list() {
    let mut s = rail();
    run(&mut s, "parameters.add", json!({"name": "gap", "expression": "-1 mm"}));
    // Curve invalid at baseline (`gap = -1 mm`) is valid under step-0 param key (`gap = 4 mm`).
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "KeyedSqrt",
            "steps": 10,
            "params": [{"step": 0, "name": "gap", "value": "4 mm"}],
            "keys": [{"joint": "Rail", "points": [[0, 0], [10, 10]], "curves": ["sqrt(gap / (1 mm)) * 1 mm"]}]
        }),
    );
    let listed = run(&mut s, "motion.list", json!({}));
    assert!(listed["studies"][0].get("errors").is_none(), "{listed}");
    run(&mut s, "motion.play", json!({"study": "KeyedSqrt", "step": 5}));
    assert!((b_x(&s) - 12.0).abs() < 1e-6);
    let exported = run(&mut s, "motion.export", json!({"study": "KeyedSqrt", "samples": 3}));
    assert_eq!(exported["samples"].as_array().unwrap().len(), 3);
    let plotted = run(&mut s, "motion.plot", json!({"study": "KeyedSqrt", "samples": 3}));
    assert!((plotted["joints"][0]["value"][1].as_f64().unwrap() - 2.0).abs() < 1e-6);

    // Curve valid at baseline (`gap2 = 4 mm`) but invalid under step-0 param key (`gap2 = -1 mm`) is rejected on save.
    run(&mut s, "parameters.add", json!({"name": "gap2", "expression": "4 mm"}));
    assert!(
        s.execute(
            "motion.study",
            &json!({
                "name": "KeyedSqrtBad",
                "steps": 10,
                "params": [{"step": 0, "name": "gap2", "value": "-1 mm"}],
                "keys": [{"joint": "Rail", "points": [[0, 0], [10, 10]], "curves": ["sqrt(gap2 / (1 mm)) * 1 mm"]}]
            })
        )
        .is_err()
    );

    // Mutually-dependent simultaneous param overrides (`a = b`, `b = 2 mm`) validate cleanly in motion.list.
    run(&mut s, "parameters.add", json!({"name": "pa", "expression": "1 mm"}));
    run(&mut s, "parameters.add", json!({"name": "pb", "expression": "pa"}));
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "MutuallyValid",
            "steps": 10,
            "params": [{"step": 0, "name": "pa", "value": "pb"}, {"step": 0, "name": "pb", "value": "2 mm"}]
        }),
    );
    let listed2 = run(&mut s, "motion.list", json!({}));
    assert!(listed2["studies"][1].get("errors").is_none(), "{listed2}");
}

#[test]
fn motion_interference_and_plot_apply_model_keys() {
    let mut s = rail();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "parameters.add", json!({"name": "block_len", "expression": "10 mm"}));
    run(&mut s, "component.create", json!({"name": "Grower"}));
    run(&mut s, "solid.box", json!({"length": "block_len", "width": 10, "height": 10, "corner": [0, 80, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Target"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [12, 80, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));

    run(&mut s, "config.configure", json!({"params": ["block_len"]}));
    run(&mut s, "config.row", json!({"name": "Clear", "values": {"param:block_len": "10 mm"}}));
    run(&mut s, "config.row", json!({"name": "Overlap", "values": {"param:block_len": "20 mm"}}));

    // Config-only study (`keys: []`) enlarges Grower into Target (`[0,20]` overlaps `[12,22]` => 8*10*10 = 800 mm^3).
    run(
        &mut s,
        "motion.study",
        json!({"name": "CfgInterfere", "steps": 10, "keys": [], "configs": [{"step": 0, "config": "Clear"}, {"step": 5, "config": "Overlap"}]}),
    );
    let interf = run(&mut s, "motion.interference", json!({"study": "CfgInterfere", "occurrences": ["Grower", "Target"], "samples": 3}));
    assert_eq!(interf["clear"], false, "{interf}");
    let vol = interf["collisions"][0]["volume_mm3"].as_f64().unwrap();
    assert!((vol - 800.0).abs() < 1e-2, "expected 800 mm^3 overlap, got {vol} in {interf}");

    // `motion.plot` reflects parameter/config overrides via joint expressions.
    run(&mut s, "parameters.add", json!({"name": "stroke", "expression": "10 mm"}));
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "PlotKeyed",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}],
            "params": [{"step": 6, "name": "stroke", "value": "30 mm"}]
        }),
    );
    let plotted = run(&mut s, "motion.plot", json!({"study": "PlotKeyed", "samples": 3}));
    assert!((plotted["joints"][0]["value"][2].as_f64().unwrap() - 30.0).abs() < 1e-6, "{plotted}");
}

#[test]
fn motion_trace_refreshes_when_intermediate_config_row_changes() {
    let mut s = slider_and_hinge_with_params();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "config.configure", json!({"params": ["stroke"]}));
    run(&mut s, "config.row", json!({"name": "Start", "values": {"param:stroke": "10 mm"}}));
    run(&mut s, "config.row", json!({"name": "Mid", "values": {"param:stroke": "20 mm"}}));
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "CfgTrace",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [5, "stroke"], [10, 40]]}],
            "configs": [{"step": 0, "config": "Start"}, {"step": 4, "config": "Mid"}, {"step": 10, "config": "Start"}]
        }),
    );
    let kept = run(&mut s, "motion.trace.keep", json!({"occurrence": "B", "point": [10, 0, 0], "study": "CfgTrace", "samples": 3}));
    let sketch_id = kept["sketch"].as_u64().unwrap();
    let mid_pt = |s: &Session| s.doc.sketch(sketch_id).unwrap().wires[0].fit[1];
    let before = mid_pt(&s);

    // Edit only the intermediate `Mid` row cell value (endpoints step 0 and 10 keep `Start`).
    run(&mut s, "config.row", json!({"name": "Mid", "values": {"param:stroke": "35 mm"}}));
    let after = mid_pt(&s);
    assert!(before.dist(after) > 10.0, "trace midpoint should reflect updated Mid row: {before:?} -> {after:?}");
}

#[test]
fn export_animation_recreates_gpu_sequence_on_model_key_change_and_two_pass_gif() {
    use std::sync::{Arc, Mutex};
    let mut s = slider_and_hinge_with_params();
    run(
        &mut s,
        "motion.study",
        json!({
            "name": "ParamGif",
            "steps": 10,
            "keys": [{"joint": "Rail", "points": [[0, 0], [10, "stroke"]]}],
            "params": [{"step": 5, "name": "stroke", "value": "30 mm"}]
        }),
    );
    let dir = out_dir("gif_model_key_seq");
    let gif = dir.join("param.gif");

    #[derive(Default)]
    struct Log {
        begins: usize,
        frames: Vec<Vec<crate::capture::SlotMotion>>,
    }
    struct MockSeq {
        log: Arc<Mutex<Log>>,
        w: u32,
        h: u32,
    }
    impl crate::capture::Sequence for MockSeq {
        fn render(
            &mut self,
            _cam: &solidcraft_viewport::Camera,
            motions: &[crate::capture::SlotMotion],
        ) -> std::result::Result<crate::capture::Picture, String> {
            let mut g = self.log.lock().unwrap();
            let shade = (180 + (g.frames.len() * 11) % 60) as u8;
            g.frames.push(motions.to_vec());
            Ok(crate::capture::Picture { rgba: vec![shade; (self.w * self.h * 4) as usize], renderer: "gpu" })
        }
    }

    let log = Arc::new(Mutex::new(Log::default()));
    let sr: Box<crate::capture::SequenceRenderer> = Box::new({
        let log = Arc::clone(&log);
        move |_scene, w, h| {
            log.lock().unwrap().begins += 1;
            Ok(Some(Box::new(MockSeq { log: Arc::clone(&log), w, h })))
        }
    });

    // 5 frames of 16x16 > 16*16*3 budget forces 2-pass GIF: Pass 1 samples k={0,2,4}, Pass 2 encodes k=0..5.
    // `stroke` switches 20 mm -> 30 mm at step 5 (k=2), forcing sequence recreation twice in Pass 1
    // and again in Pass 2 after `applier.reset()` restores `20 mm` for k=0.
    let reply = super::animation::export_with_budget(
        &s,
        &json!({"study": "ParamGif", "path": gif.to_string_lossy(), "samples": 5, "width": 16, "height": 16}),
        Some(&cpu),
        Some(&*sr),
        16 * 16 * 3,
    )
    .unwrap();
    assert_eq!(reply["frames"], 5, "{reply}");
    assert_eq!(gif_frames(&std::fs::read(&gif).unwrap()), (16, 16, 5));
    let g = log.lock().unwrap();
    assert_eq!(g.begins, 4, "expected 2 sequence creations in Pass 1 and 2 in Pass 2");
    assert_eq!(g.frames.len(), 3 + 5, "3 sampled frames in Pass 1 + 5 frames in Pass 2");
    assert!(g.frames[0].is_empty() && g.frames[1].is_empty() && g.frames[3].is_empty() && g.frames[5].is_empty());
    drop(g);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A grounded pivot `A` and an arm `B` on a revolute joint `Turn` about the z axis at the
/// origin, the arm reaching to y 30: the numbers Route Check reports over a full turn of the arm
/// follow by hand.
fn arm() -> Session {
    let mut s = Session::default();
    for name in ["A", "B"] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
    }
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -2], "radius": 4, "height": 12, "body_name": "Pivot"}));
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 3], "radius": 3, "height": 7, "body_name": "Bearing"}));
    run(&mut s, "solid.box", json!({"corner": [-2.5, 0, 3], "length": 5, "width": 30, "height": 4, "body_name": "Arm"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "A:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "flip": true, "name": "Turn", "a": {"occurrence": "A", "face": [0, 0, 10], "x": [1, 0, 0]}, "b": {"occurrence": "B", "face": [0, 0, 10], "x": [1, 0, 0]}}),
    );
    s
}

#[test]
fn route_check_reports_the_length_envelope_over_a_full_turn() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({"anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}], "joint": "Turn", "from": 0, "to": 360, "samples": 5}),
    );
    // The arm's anchor is 30 mm from the axis, the ground anchor 10 mm beside it: over a full
    // turn their distance is sqrt(1000) at the ends and 40 and 20 mm at the sides, whichever way
    // the joint turns.
    let end = (1000.0f64).sqrt();
    let at = |i: usize| checked["lengths_mm"][i].as_f64().unwrap_or(f64::NAN);
    assert!((at(0) - end).abs() < 1e-6 && (at(4) - end).abs() < 1e-6, "{checked}");
    for i in 0..5 {
        assert!((at(i) - end).abs() < 1e-6 || (at(i) - 40.0).abs() < 1e-6 || (at(i) - 20.0).abs() < 1e-6, "{checked}");
    }
    assert!((checked["length"]["min_mm"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6, "{checked}");
    assert!((checked["length"]["max_mm"].as_f64().unwrap_or(f64::NAN) - 40.0).abs() < 1e-6, "{checked}");
    assert!((checked["length"]["swing_mm"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6, "{checked}");
    assert_eq!(checked["anchors"].as_u64(), Some(2));
    assert_eq!(checked["samples"].as_u64(), Some(5));
    assert!(checked["worst"]["sample"].as_u64().is_some_and(|k| k == 1 || k == 3));
    assert!((checked["worst"]["length_mm"].as_f64().unwrap_or(f64::NAN) - 40.0).abs() < 1e-6, "{checked}");
    assert!(checked["shortest"]["sample"].as_u64().is_some_and(|k| k == 1 || k == 3));
    assert!((checked["shortest"]["length_mm"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6, "{checked}");
    assert!(checked["turns"].as_array().is_some_and(std::vec::Vec::is_empty), "{checked}");
    assert!(checked["stopped_at"].is_null(), "{checked}");
}

#[test]
fn route_check_reports_the_turn_at_a_middle_anchor() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [10, 0, 5]},
                {"occurrence": "B", "point": [0, 15, 5]},
                {"occurrence": "B", "point": [0, 30, 5]}
            ],
            "radius": 10,
            "joint": "Turn",
            "from": 0,
            "to": 360,
            "samples": 5
        }),
    );
    // The middle anchor and the arm's end are both on the arm, 15 mm apart. Where the arm
    // points along x, the ground anchor, the middle anchor and the arm's end lie on one line:
    // the route runs straight through, no turn. Where the arm points along y, the route turns
    // by the angle between its legs there: acos(15 / sqrt(325)) ≈ 33.69°. The route's length
    // runs from 20 mm (the anchors in line) to 40 mm (folded).
    let across = (15.0f64 / (325.0f64).sqrt()).det_acos();
    assert_eq!(checked["turns"].as_array().map(Vec::len), Some(1));
    let turn = &checked["turns"][0];
    assert_eq!(turn["anchor"].as_u64(), Some(1));
    assert!((turn["max_deg"].as_f64().unwrap_or(f64::NAN) - across.to_degrees()).abs() < 1e-9, "{checked}");
    assert!(turn["at_sample"].as_u64().is_some_and(|k| k == 0 || k == 2 || k == 4));
    assert!((turn["radius_mm"].as_f64().unwrap_or(f64::NAN) - 10.0).abs() < 1e-9, "{checked}");
    assert!((turn["arc_mm"].as_f64().unwrap_or(f64::NAN) - 10.0 * across).abs() < 1e-9, "{checked}");
    assert!((turn["bulge_mm"].as_f64().unwrap_or(f64::NAN) - 10.0 * (1.0 - (across / 2.0).det_cos())).abs() < 1e-9, "{checked}");
    assert!((checked["length"]["min_mm"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6, "{checked}");
    assert!((checked["length"]["max_mm"].as_f64().unwrap_or(f64::NAN) - 40.0).abs() < 1e-6, "{checked}");
}

/// `round` marks a corner the cable may round past at its radius. Two 10 mm legs at a right
/// angle, rounded at R5: each span keeps 10 − 5 mm and the arc adds 5π/2, so the centreline
/// is 10 + 5π/2 at both poses (the anchors sit on the grounded part, so the joint moves
/// nothing). The polyline report stays as it was.
#[test]
fn route_check_rounds_a_marked_corner_into_the_length() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [0, 0, 0]},
                {"occurrence": "A", "point": [10, 0, 0], "round": true},
                {"occurrence": "A", "point": [10, 10, 0]}
            ],
            "radius": 5,
            "joint": "Turn", "from": 0, "to": 90, "samples": 2
        }),
    );
    let rounded = &checked["rounded"];
    assert_eq!(rounded["corners"], json!([1]));
    let expected = 10.0 + 5.0 * std::f64::consts::PI / 2.0;
    for sample in rounded["samples"].as_array().into_iter().flatten() {
        assert_eq!(sample["result"], "fits", "{checked}");
        assert!((sample["length_mm"].as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-9, "{checked}");
    }
    assert!((rounded["length"]["min_mm"].as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-9, "{checked}");
    assert!((rounded["length"]["swing_mm"].as_f64().unwrap_or(f64::NAN)).abs() < 1e-9, "{checked}");
    assert_eq!(checked["lengths_mm"], json!([20.0, 20.0]));
}

/// Two bends share the span between them: at R4 each right-angle bend takes 4 mm of straight
/// off each span it joins, so the shared span must hold 8 mm. At 7 mm the route is short by
/// 1 mm and gets no length; at 8 the arcs would join tangentially with no straight between
/// them, which the numbers cannot settle, so the pose reads unresolved; at 9 one straight mm
/// remains. The two bends lie in different planes.
#[test]
fn route_check_needs_the_shared_span_to_hold_both_bends() {
    for (shared, expected) in [(7.0, "short_span"), (8.0, "unresolved_span"), (9.0, "fits")] {
        let mut s = arm();
        let checked = run(
            &mut s,
            "route.check",
            json!({
                "anchors": [
                    {"occurrence": "A", "point": [0, 0, 0]},
                    {"occurrence": "A", "point": [10, 0, 0], "round": true},
                    {"occurrence": "A", "point": [10, shared, 0], "round": true},
                    {"occurrence": "A", "point": [10, shared, 10]}
                ],
                "radius": 4,
                "joint": "Turn", "from": 0, "to": 90, "samples": 2
            }),
        );
        let rounded = &checked["rounded"];
        assert_eq!(rounded["corners"], json!([1, 2]));
        for sample in rounded["samples"].as_array().into_iter().flatten() {
            assert_eq!(sample["result"], expected, "{checked}");
            if expected != "fits" {
                assert_eq!(sample["span"], 1, "{checked}");
            }
            if expected == "short_span" {
                assert!((sample["deficit_mm"].as_f64().unwrap_or(f64::NAN) - 1.0).abs() < 1e-9, "{checked}");
            }
        }
        if expected == "fits" {
            let length = 13.0 + 4.0 * std::f64::consts::PI;
            assert!((rounded["length"]["max_mm"].as_f64().unwrap_or(f64::NAN) - length).abs() < 1e-9, "{checked}");
        } else {
            assert!(rounded.get("length").is_none(), "{checked}");
        }
    }
}

/// A corner without `round` stays on the path: only the marked corner's arc replaces its
/// corner, and the unmarked one keeps its span whole on the end no arc takes from. The
/// straights are 5 + 5 + 10 with the R5 arc: 20 + 5π/2.
#[test]
fn route_check_leaves_an_unmarked_corner_on_the_path() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [0, 0, 0]},
                {"occurrence": "A", "point": [10, 0, 0], "round": true},
                {"occurrence": "A", "point": [10, 10, 0]},
                {"occurrence": "A", "point": [20, 10, 0]}
            ],
            "radius": 5,
            "joint": "Turn", "from": 0, "to": 90, "samples": 2
        }),
    );
    let rounded = &checked["rounded"];
    assert_eq!(rounded["corners"], json!([1]));
    let expected = 20.0 + 5.0 * std::f64::consts::PI / 2.0;
    for sample in rounded["samples"].as_array().into_iter().flatten() {
        assert_eq!(sample["result"], "fits", "{checked}");
        assert!((sample["length_mm"].as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-9, "{checked}");
    }
}

/// Every pose is judged on its own spans: over the same motion, the pose with the larger
/// turn fits (its shorter leg is 10 mm) while the pose with the smaller turn does not (its
/// outgoing leg is 1 mm, shorter than the 5/3 mm the arc takes off it).
#[test]
fn route_check_judges_each_pose_on_its_own_spans() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [-10.6, -10.8, 0]},
                {"occurrence": "A", "point": [-10.6, -0.8, 0], "round": true},
                {"occurrence": "B", "point": [0, 10, 0]}
            ],
            "radius": 5,
            "joint": "Turn", "from": 0, "to": 90, "samples": 2
        }),
    );
    let samples = &checked["rounded"]["samples"];
    assert_eq!(samples[0]["result"], "fits", "{checked}");
    assert_eq!(samples[1]["result"], "short_span", "{checked}");
    assert_eq!(samples[1]["span"], 1, "{checked}");
    assert!((samples[1]["deficit_mm"].as_f64().unwrap_or(f64::NAN) - 2.0 / 3.0).abs() < 1e-6, "{checked}");
    assert!(checked["rounded"].get("length").is_none(), "{checked}");
}

/// `routed_mm` is the cable along the path the route lays, bends included, beside the anchor
/// polyline `lengths_mm`: two 10 mm legs rounded at R5 lay 10 + 5π/2 of cable where the
/// polyline is 20, and a pose whose arcs do not fit lays none.
#[test]
fn route_check_gives_the_routed_length_of_a_rounded_route() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [0, 0, 0]},
                {"occurrence": "A", "point": [10, 0, 0], "round": true},
                {"occurrence": "A", "point": [10, 10, 0]}
            ],
            "radius": 5,
            "joint": "Turn", "from": 0, "to": 90, "samples": 2
        }),
    );
    let expected = 10.0 + 5.0 * std::f64::consts::PI / 2.0;
    let routed = checked["routed_mm"].as_array().expect("routed_mm at every sample");
    assert_eq!(routed.len(), 2, "{checked}");
    for length in routed {
        assert!((length.as_f64().unwrap_or(f64::NAN) - expected).abs() < 1e-9, "{checked}");
    }
    assert_eq!(checked["lengths_mm"], json!([20.0, 20.0]));

    // The pose whose outgoing leg is too short for its arc has no routed length.
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [-10.6, -10.8, 0]},
                {"occurrence": "A", "point": [-10.6, -0.8, 0], "round": true},
                {"occurrence": "B", "point": [0, 10, 0]}
            ],
            "radius": 5,
            "joint": "Turn", "from": 0, "to": 90, "samples": 2
        }),
    );
    let fits = checked["rounded"]["samples"][0]["length_mm"].as_f64().expect("the first pose fits");
    assert_eq!(checked["routed_mm"], json!([fits, null]), "{checked}");
}

/// A route with lengths lays the cable its shape solves: `routed_mm` is that cable's length at
/// each pose it solves, not the anchors' chord, and `null` where the cable is too short.
#[test]
fn route_check_gives_the_routed_length_of_a_cable_of_set_length() {
    let mut s = lid();
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 120}));
    let open = json!([
        {"occurrence": "Lid", "point": [0.0, 30.0 * (-0.5) - 6.0 * 0.75f64.sqrt(), 30.0 * 0.75f64.sqrt() + 6.0 * (-0.5)]},
        {"occurrence": "Base", "point": [10, -25, -6]}
    ]);
    let made = run(&mut s, "route.create", json!({"anchors": open, "lengths": [45.0]}));
    let checked = run(&mut s, "route.check", json!({"route": made["route"], "joint": "Hinge", "from": 120, "to": 0, "samples": 13}));
    let samples = checked["shape"]["samples"].as_array().unwrap();
    let routed = checked["routed_mm"].as_array().expect("routed_mm at every sample");
    assert_eq!(routed.len(), samples.len(), "{checked}");
    assert!(checked["lengths_mm"][0].as_f64().is_some_and(|chord| chord < 40.0), "{checked}");
    for (sample, length) in samples.iter().zip(routed) {
        if sample["result"] == "solved" {
            assert!((length.as_f64().unwrap_or(f64::NAN) - 45.0).abs() < 1e-6, "{checked}");
        } else {
            assert!(length.is_null(), "{checked}");
        }
    }
    assert!(samples.iter().any(|k| k["result"] == "too_short"), "{checked}");
}

/// Without lengths or rounded corners the route's path is its polyline: `routed_mm` is
/// `lengths_mm`, sample by sample.
#[test]
fn route_check_gives_the_polyline_as_the_routed_length_of_a_plain_route() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({"anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}], "joint": "Turn", "from": 0, "to": 360, "samples": 5}),
    );
    assert_eq!(checked["routed_mm"], checked["lengths_mm"], "{checked}");
    assert_eq!(checked["routed_mm"].as_array().map(Vec::len), Some(5), "{checked}");
}

/// `round` on an end of the route, or on a corner with no radius to round at, is refused
/// before the motion is walked.
#[test]
fn route_check_refuses_round_on_an_end_or_without_a_radius() {
    let mut s = arm();
    let e = s
        .execute(
            "route.check",
            &json!({"anchors": [
                {"occurrence": "A", "point": [0, 0, 0], "round": true},
                {"occurrence": "A", "point": [10, 0, 0]}
            ], "radius": 5, "joint": "Turn", "from": 0, "to": 90}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("anchor 0 is an end of the route"), "{e}");
    let e = s
        .execute(
            "route.check",
            &json!({"anchors": [
                {"occurrence": "A", "point": [0, 0, 0]},
                {"occurrence": "A", "point": [10, 0, 0], "round": true},
                {"occurrence": "A", "point": [10, 10, 0]}
            ], "joint": "Turn", "from": 0, "to": 90}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("anchor 1 is marked `round` with no bend radius"), "{e}");
}

/// Without a corner marked `round` the reply is the same as before, flag or no flag,
/// including with the spare-length and clearance reports.
#[test]
fn route_check_without_round_replies_as_it_did() {
    let mut s = arm();
    let mut motion = json!({"radius": 10, "cut_length": 40, "od": 2, "against": ["A"], "joint": "Turn", "from": 0, "to": 360, "samples": 5});
    motion["anchors"] = json!([
        {"occurrence": "A", "point": [10, 0, 5]},
        {"occurrence": "B", "point": [0, 15, 5]},
        {"occurrence": "B", "point": [0, 30, 5]}
    ]);
    let plain = run(&mut s, "route.check", motion.clone());
    motion["anchors"] = json!([
        {"occurrence": "A", "point": [10, 0, 5], "round": false},
        {"occurrence": "B", "point": [0, 15, 5], "round": false},
        {"occurrence": "B", "point": [0, 30, 5], "round": false}
    ]);
    let flagged = run(&mut s, "route.check", motion);
    assert_eq!(plain, flagged);
    assert!(plain.get("rounded").is_none(), "{plain}");
}

#[test]
fn route_check_refuses_what_is_no_route() {
    let mut s = arm();
    let a = json!({"occurrence": "A", "point": [10, 0, 5]});
    let b = json!({"occurrence": "B", "point": [0, 30, 5]});
    // One anchor is no route.
    assert!(s.execute("route.check", &json!({"anchors": [a.clone()], "joint": "Turn", "from": 0, "to": 360})).is_err());
    // An anchor without its point.
    assert!(s.execute("route.check", &json!({"anchors": [{"occurrence": "A"}, b], "joint": "Turn", "from": 0, "to": 360})).is_err());
    // A bend radius that allows no bend.
    assert!(s.execute("route.check", &json!({"anchors": [a, b], "radius": 0, "joint": "Turn", "from": 0, "to": 360})).is_err());
    // An anchor on no occurrence.
    assert!(
        s.execute("route.check", &json!({"anchors": [a, {"occurrence": "No part", "point": [0, 30, 5]}], "joint": "Turn", "from": 0, "to": 360}))
            .is_err()
    );
    // No motion to sample.
    assert!(s.execute("route.check", &json!({"anchors": [a, b]})).is_err());
}

#[test]
fn route_check_reports_the_spare_length_and_its_deepest_loop() {
    let mut s = arm();
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A", "point": [10, 0, 5]},
                {"occurrence": "B", "point": [0, 15, 5]},
                {"occurrence": "B", "point": [0, 30, 5]}
            ],
            "radius": 10,
            "cut_length": 45,
            "joint": "Turn",
            "from": 0,
            "to": 360,
            "samples": 5
        }),
    );
    // The route needs 20 mm where the anchors lie in line and 40 mm folded, so a cable cut at
    // 45 mm has 25 mm spare at the short pose. The 15 mm span on the arm is where that spare
    // loops deepest: 40 mm of cable on a 15 mm chord, about 14.4 mm deep.
    let across = (325.0f64).sqrt() + 15.0;
    let excess = checked["excess_mm"].as_array().unwrap();
    for (got, want) in excess.iter().zip([45.0 - across, 5.0, 45.0 - across, 25.0, 45.0 - across]) {
        assert!((got.as_f64().unwrap_or(f64::NAN) - want).abs() < 1e-6, "{checked}");
    }
    assert_eq!(checked["shortest"]["sample"].as_u64(), Some(3));
    assert!((checked["shortest"]["length_mm"].as_f64().unwrap_or(f64::NAN) - 20.0).abs() < 1e-6, "{checked}");
    assert_eq!(checked["slack_loop"]["span"].as_u64(), Some(1), "{checked}");
    assert_eq!(checked["slack_loop"]["at_sample"].as_u64(), Some(3), "{checked}");
    let depth = checked["slack_loop"]["depth_mm"].as_f64().unwrap_or(f64::NAN);
    assert!((14.3..=14.6).contains(&depth), "{checked}");
}

#[test]
fn route_check_reports_the_tubes_clearance_to_a_part() {
    let mut s = arm();
    // A wall the arm swings toward: its face 50 mm from the axis, the arm's end reaching 30 mm
    // out. The tube ends flat at the arm's end, 20 mm from the wall where the arm points at it;
    // the cross-section's chord comes off the reported gap, so it reads a little under 20 mm.
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Wall"}));
    run(&mut s, "solid.box", json!({"corner": [50, -50, -50], "length": 10, "width": 100, "height": 100, "body_name": "Wall"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Wall:1", "grounded": true}));
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}],
            "od": 6,
            "against": ["Wall"],
            "joint": "Turn",
            "from": 0,
            "to": 360,
            "samples": 5
        }),
    );
    let clearance = &checked["clearance"];
    let chord = 3.0 * (1.0 - (std::f64::consts::PI / 16.0).det_cos());
    assert!((clearance["min_mm"].as_f64().unwrap_or(f64::NAN) - (20.0 - chord)).abs() < 1e-9, "{checked}");
    assert!(clearance["at_sample"].as_u64().is_some_and(|k| k == 1 || k == 3), "{checked}");
    assert_eq!(clearance["part"].as_str(), Some("Wall:1"), "{checked}");
    assert!((clearance["at"][0].as_f64().unwrap_or(f64::NAN) - 50.0).abs() < 1e-6, "{checked}");
    // The nearest point on the wall faces the tube's flat end, within its 3 mm radius of the
    // arm's end at (0, 5).
    let (y, z) = (clearance["at"][1].as_f64().unwrap_or(f64::NAN), clearance["at"][2].as_f64().unwrap_or(f64::NAN) - 5.0);
    assert!(y * y + z * z <= 9.0 + 1e-6, "{checked}");
    assert!(clearance["stopped_at"].is_null(), "{checked}");
    // `od` and `against` come together.
    assert!(
        s.execute("route.check", &json!({"anchors": [{"occurrence": "A", "point": [10, 0, 5]}], "od": 6, "joint": "Turn", "from": 0, "to": 360}))
            .is_err()
    );
    assert!(s.execute("route.check", &json!({"anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}], "against": ["Wall"], "joint": "Turn", "from": 0, "to": 360})).is_err());
}

/// A route's clearance to the parts it is given counts only those parts and the way down to them
/// against the placement budget: a design placing a part 4225 times elsewhere refused it
/// (#27045). The clearance is the one `route_check_reports_the_tubes_clearance_to_a_part` derives.
#[test]
fn route_check_clearance_is_not_refused_for_the_designs_other_placements() {
    let mut s = arm();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Wall"}));
    run(&mut s, "solid.box", json!({"corner": [50, -50, -50], "length": 10, "width": 100, "height": 100, "body_name": "Wall"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Wall:1", "grounded": true}));
    // A 1 mm cube placed 65 × 65 times, well clear of the arm and the wall: 4225 placements.
    run(&mut s, "component.create", json!({"name": "Peg", "grounded": true}));
    run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [500, 500, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"components": ["Peg"], "dir1": [1, 0, 0], "count1": 65, "spacing1": 2, "dir2": [0, 1, 0], "count2": 65, "spacing2": 2}),
    );
    assert!(s.doc.occurrences.len() > 4096, "{} placements", s.doc.occurrences.len());
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}],
            "od": 6,
            "against": ["Wall"],
            "joint": "Turn",
            "from": 0,
            "to": 360,
            "samples": 5
        }),
    );
    let clearance = &checked["clearance"];
    let chord = 3.0 * (1.0 - (std::f64::consts::PI / 16.0).det_cos());
    assert!((clearance["min_mm"].as_f64().unwrap_or(f64::NAN) - (20.0 - chord)).abs() < 1e-9, "{checked}");
    assert_eq!(clearance["part"].as_str(), Some("Wall:1"), "{checked}");
    assert!(clearance["stopped_at"].is_null(), "{checked}");
}

#[test]
fn route_check_names_the_mesh_body_it_cannot_measure() {
    let mut s = arm();
    run(&mut s, "component.create", json!({"name": "Fixture"}));
    // The entered occurrence and the body under it have different names.
    let fixture = s.doc.find_component("Fixture").unwrap();
    let imported = s
        .doc_mut()
        .add_feature(
            solidcraft_doc::FeatureKind::MeshImport {
                file: "guard.stl".into(),
                meshes: vec![solidcraft_doc::MeshData {
                    name: "Scanned guard".into(),
                    positions: vec![50.0, 0.0, 0.0, 50.0, 10.0, 0.0, 50.0, 0.0, 10.0].into(),
                    triangles: vec![0, 1, 2].into(),
                    color: None,
                    corner_normals: Default::default(),
                    fan_diagonals: Default::default(),
                }],
            },
            Some("Imported guard"),
        )
        .unwrap();
    s.doc_mut().feature_mut(imported).unwrap().component = fixture;
    s.refresh();
    run(&mut s, "component.activate", json!({"component": "root"}));
    assert!(s.model.state().body("Scanned guard").unwrap().body.is_mesh());

    let sweep = super::contact_sweep::ContactGeometry::of_sets(&s, &[vec![occ(&s, "Fixture")]]).err().expect("contact mesh body must be refused");
    assert!(
        matches!(
            sweep,
            crate::EngineError::BadParams { ref cmd, ref msg }
                if cmd == "contact.sweep" && msg == "contact sweep does not support mesh bodies; disable their contact set to move them"
        ),
        "{sweep}"
    );
    let route = s
        .execute(
            "route.check",
            &json!({
                "anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}],
                "od": 6,
                "against": ["Fixture:1"],
                "joint": "Turn",
                "from": 0,
                "to": 90,
                "samples": 2
            }),
        )
        .unwrap_err();
    assert!(
        matches!(
            route,
            crate::EngineError::BadParams { ref cmd, ref msg }
                if cmd == "route.check" && msg.contains("`Scanned guard`") && msg.contains("`against`")
        ),
        "{route}"
    );
}

#[test]
fn route_check_clearance_stops_and_refuses_what_it_cannot_follow() {
    let mut s = arm();
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Wall"}));
    run(&mut s, "solid.box", json!({"corner": [50, -50, -50], "length": 10, "width": 100, "height": 100, "body_name": "Wall"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Wall:1", "grounded": true}));
    let anchors = json!([{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}]);
    // A budget that is gone at once stops the clearance with no measurement: the reply keeps
    // the stop instead of losing the clearance.
    let stopped = run(
        &mut s,
        "route.check",
        json!({"anchors": anchors, "od": 6, "against": ["Wall"], "budget_s": 0.000000001, "joint": "Turn", "from": 0, "to": 360, "samples": 5}),
    );
    assert!(stopped["clearance"]["min_mm"].is_null(), "{stopped}");
    assert_eq!(stopped["clearance"]["stopped_at"].as_u64(), Some(0), "{stopped}");
    // A study that keys a parameter rebuilds parts as it plays: the checked meshes would be
    // from before the rebuild, so clearance is refused.
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "30 mm"}));
    run(&mut s, "motion.study", json!({"name": "Grow", "steps": 4, "params": [{"step": 2, "name": "reach", "value": "40 mm"}]}));
    assert!(s.execute("route.check", &json!({"anchors": anchors, "od": 6, "against": ["Wall"], "study": "Grow", "samples": 3})).is_err());
}

/// A saved route keeps its anchors as the parts they sit on see them: create resolves each
/// anchor to its part, list reads them back, edit replaces them without changing the id,
/// delete removes the route, and each is one undo step. The route survives the document's
/// own JSON round trip, which is what a design file saves.
#[test]
fn saved_routes_create_list_edit_delete_and_round_trip() {
    let mut s = arm();
    let made = run(
        &mut s,
        "route.create",
        json!({"name": "Dress pack", "od": 6, "anchors": [
            {"occurrence": "A", "point": [10, 0, 5]},
            {"occurrence": "B", "point": [0, 15, 5], "round": true, "radius": 10},
            {"occurrence": "B", "point": [0, 30, 5]}
        ]}),
    );
    assert_eq!(made["name"], "Dress pack", "{made}");
    assert_eq!(made["anchors"], 3, "{made}");
    let id = made["route"].as_u64().unwrap();
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"].as_array().map(Vec::len), Some(1), "{listed}");
    let route = &listed["routes"][0];
    assert_eq!(route["od"].as_f64(), Some(6.0), "{listed}");
    let anchors = route["anchors"].as_array().cloned().unwrap_or_default();
    assert_eq!(anchors.len(), 3, "{listed}");
    for (i, anchor) in anchors.iter().enumerate() {
        assert_eq!(anchor["state"], "at", "{listed}");
        assert_eq!(anchor["anchor"].as_u64(), Some(i as u64), "{listed}");
    }
    assert_eq!(anchors[0]["occurrence"], "A:1", "{listed}");
    assert_eq!(anchors[1]["occurrence"], "B:1", "{listed}");
    // The design's own JSON, which a file saves, keeps the route.
    let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(saved.cable_routes.len(), 1);
    assert_eq!(saved.cable_routes[0].id, id);
    assert_eq!(saved.cable_routes[0].name, "Dress pack");
    // Editing replaces the anchors and keeps the id; renaming keeps it too.
    let edited = run(
        &mut s,
        "route.edit",
        json!({"route": id, "name": "Dress pack 2", "anchors": [
            {"occurrence": "A", "point": [10, 0, 5]},
            {"occurrence": "B", "point": [0, 30, 5]}
        ]}),
    );
    assert_eq!(edited["route"].as_u64(), Some(id), "{edited}");
    assert_eq!(edited["name"], "Dress pack 2", "{edited}");
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"].as_array().map(Vec::len), Some(2), "{listed}");
    // Repeating the edit does not consume the undo step for the actual change.
    let undo = s.undo.len();
    run(&mut s, "route.edit", json!({"route": id, "name": "Dress pack 2", "od": 6}));
    assert_eq!(s.undo.len(), undo);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "route.list", json!({})), json!({"routes": [route]}));
    run(&mut s, "edit.redo", json!({}));
    // One undo step each way.
    let undo = s.undo.len();
    run(&mut s, "route.delete", json!({"route": "Dress pack 2"}));
    assert!(run(&mut s, "route.list", json!({}))["routes"].as_array().is_some_and(|routes| routes.is_empty()));
    assert_eq!(s.undo.len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "route.list", json!({}))["routes"].as_array().map(Vec::len), Some(1));
}

/// A saved route checks as its own anchors do: the reply is the same as the same anchors
/// given to `route.check` directly. The route's own outside diameter stands in when the call
/// leaves `od` out.
#[test]
fn a_saved_route_checks_as_its_anchors_do() {
    let mut s = arm();
    let anchors = json!([
        {"occurrence": "A", "point": [0, 0, 0]},
        {"occurrence": "A", "point": [10, 0, 0], "round": true, "radius": 5},
        {"occurrence": "A", "point": [10, 10, 0]}
    ]);
    run(&mut s, "route.create", json!({"anchors": anchors, "od": 2}));
    let motion = json!({"od": 2, "against": ["A"], "joint": "Turn", "from": 0, "to": 90, "samples": 2});
    let mut ad_hoc_params = motion.clone();
    ad_hoc_params["anchors"] = anchors;
    let ad_hoc = run(&mut s, "route.check", ad_hoc_params);
    let mut by_route = motion.clone();
    by_route["route"] = json!("Route1");
    let by_route = run(&mut s, "route.check", by_route);
    assert_eq!(ad_hoc, by_route);
    // The saved od stands in when the call leaves it out.
    let mut without_od = json!({"route": "Route1", "against": ["A"], "joint": "Turn", "from": 0, "to": 90, "samples": 2});
    let checked = run(&mut s, "route.check", without_od.clone());
    assert!(checked["clearance"].is_object(), "{checked}");
    without_od["route"] = json!(999999);
    assert!(s.execute("route.check", &without_od).is_err());
    // Give both, or neither, is refused.
    let both = json!({"route": "Route1", "anchors": [{"occurrence": "A", "point": [0, 0, 0]}, {"occurrence": "A", "point": [10, 0, 0]}], "joint": "Turn", "from": 0, "to": 90});
    let e = s.execute("route.check", &both).unwrap_err().to_string();
    assert!(e.contains("not both"), "{e}");
    let neither = json!({"joint": "Turn", "from": 0, "to": 90});
    let e = s.execute("route.check", &neither).unwrap_err().to_string();
    assert!(e.contains("give `anchors`"), "{e}");
}

/// Saved OD is metadata for a clearance call, not an implicit request for clearance.
#[test]
fn saved_route_od_only_supplies_clearance_against_requested_parts() {
    let mut s = arm();
    let anchors = json!([{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}]);
    let made = run(&mut s, "route.create", json!({"anchors": anchors, "od": 6}));
    let mut check = json!({"route": made["route"], "joint": "Turn", "from": 0, "to": 90, "samples": 2});
    let length_only = run(&mut s, "route.check", check.clone());
    assert!(length_only.get("clearance").is_none(), "{length_only}");
    let err = |s: &mut Session, params: &Value| {
        let e = s.execute("route.check", params).unwrap_err().to_string();
        // A target without `od` (its message names `against` alone, as before `solved_against`
        // and `wall` existed).
        assert!(e.contains("give `od`"), "{e}");
    };
    // `od` alone sizes the fold check (#32658), for a saved route or bare anchors; it asks for no
    // clearance.
    let mut explicit = check.clone();
    explicit["od"] = json!(6);
    assert!(run(&mut s, "route.check", explicit.clone()).get("clearance").is_none());
    explicit.as_object_mut().unwrap().remove("route");
    explicit["anchors"] = anchors;
    assert!(run(&mut s, "route.check", explicit).get("clearance").is_none());
    check["against"] = json!(["A"]);
    assert!(run(&mut s, "route.check", check.clone())["clearance"].is_object());
    run(&mut s, "route.edit", json!({"route": made["route"], "name": "Dress pack"}));
    assert!(run(&mut s, "route.check", check.clone())["clearance"].is_object());
    s.param_check = crate::schema::ParamCheck::Strict;
    run(&mut s, "route.edit", json!({"route": made["route"], "od": null}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!(listed["routes"][0]["od"].is_null(), "{listed}");
    err(&mut s, &check);
    check["od"] = json!(6);
    assert!(run(&mut s, "route.check", check)["clearance"].is_object());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(run(&mut s, "route.list", json!({}))["routes"][0]["od"].as_f64(), Some(6.0));
}

/// A route must name the actual copy of a nested part. A list entry has the exact path and
/// bend inputs needed to write its anchors back without losing that identity.
#[test]
fn saved_route_requires_exact_nested_paths_and_lists_round_trip_inputs() {
    let mut s = arm();
    run(&mut s, "component.create", json!({"name": "Frame"}));
    run(&mut s, "component.create", json!({"name": "Guide", "parent": "Frame"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let frame = occ(&s, "Frame");
    let guide = occ(&s, "Guide");
    let copies = run(&mut s, "solid.pattern.rectangular", json!({"components": ["Frame"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    let second = copies["occurrences"][0].as_u64().unwrap();
    let mut anchors = json!([
        {"occurrence": "root", "point": [40, 0, 0]},
        {"occurrence": "Guide:1", "point": [50, 0, 0], "radius": 3, "round": true},
        {"occurrence": [second, guide], "point": [50, 10, 0]}
    ]);
    for shorthand in [json!("Guide:1"), json!(guide)] {
        anchors[1]["occurrence"] = shorthand;
        let e = s.execute("route.create", &json!({"anchors": anchors})).unwrap_err().to_string();
        assert!(e.contains("multiple placements") && e.contains("full occurrence path"), "{e}");
    }
    // The ad-hoc name still follows the first placement, as it did before saved routes.
    let mut check = json!({"anchors": anchors, "joint": "Turn", "from": 0, "to": 90, "samples": 2});
    check["anchors"][1]["occurrence"] = json!("Guide:1");
    let legacy = run(&mut s, "route.check", check.clone());
    check["anchors"][1]["occurrence"] = json!([frame, guide]);
    assert_eq!(legacy, run(&mut s, "route.check", check));
    anchors[1]["occurrence"] = json!([second, guide]);
    let made = run(&mut s, "route.create", json!({"anchors": anchors}));
    let listed = run(&mut s, "route.list", json!({}));
    let rows = listed["routes"][0]["anchors"].as_array().unwrap();
    assert_eq!(rows[0]["path"], json!([]));
    assert_eq!(rows[1]["path"], json!([second, guide]));
    assert_eq!(rows[1]["occurrence"], "Guide:1");
    assert_eq!(rows[1]["radius"].as_f64(), Some(3.0));
    assert_eq!(rows[1]["round"], true);
    let mut round_trip: Vec<_> =
        rows.iter().map(|row| json!({"occurrence": row["path"], "point": row["at"], "radius": row["radius"], "round": row["round"]})).collect();
    s.param_check = crate::schema::ParamCheck::Strict;
    let before = s.doc.cable_routes[0].clone();
    run(&mut s, "route.edit", json!({"route": made["route"], "anchors": round_trip}));
    assert_eq!(s.doc.cable_routes[0], before);
    round_trip[1]["occurrence"] = json!(guide);
    let e = s.execute("route.edit", &json!({"route": made["route"], "anchors": round_trip})).unwrap_err().to_string();
    assert!(e.contains("full occurrence path"), "{e}");
    assert_eq!(s.doc.cable_routes[0], before);
}

/// A component name does not name one of its top-level copies. A saved route must not
/// attach to the first copy and mask that choice by showing the supplied world point.
#[test]
fn saved_route_requires_one_placement_for_a_component_name() {
    let mut s = arm();
    let copies = run(&mut s, "solid.pattern.rectangular", json!({"components": ["B"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    let copy = copies["occurrences"][0].as_u64().unwrap();
    let name = s.occurrence_placement(&[copy]).unwrap().name;
    let mut anchors = json!([
        {"occurrence": [], "point": [0, 0, 0]},
        {"occurrence": "B", "point": [50, 30, 5]}
    ]);
    let e = s.execute("route.create", &json!({"anchors": anchors})).unwrap_err().to_string();
    assert!(e.contains("full occurrence path"), "{e}");
    assert!(s.doc.cable_routes.is_empty());
    // The old ad-hoc shorthand still means the first placement.
    let ad_hoc =
        |s: &mut Session, anchors: &Value| run(s, "route.check", json!({"anchors": anchors, "joint": "Turn", "from": 0, "to": 90, "samples": 2}));
    let legacy = ad_hoc(&mut s, &anchors);
    let first = occ(&s, "B");
    anchors[1]["occurrence"] = json!([first]);
    assert_eq!(legacy, ad_hoc(&mut s, &anchors));

    anchors[1]["occurrence"] = json!([copy]);
    let made = run(&mut s, "route.create", json!({"anchors": anchors}));
    let route = &made["route"];
    let before = s.doc.cable_routes[0].clone();
    let undo = s.undo.len();
    for selector in [json!(copy), json!(copy.to_string()), json!(name)] {
        anchors[1]["occurrence"] = selector;
        run(&mut s, "route.edit", json!({"route": route, "anchors": anchors}));
        assert_eq!(s.doc.cable_routes[0], before);
    }
    anchors[1]["occurrence"] = json!("B");
    let e = s.execute("route.edit", &json!({"route": route, "anchors": anchors})).unwrap_err().to_string();
    assert!(e.contains("full occurrence path"), "{e}");
    assert_eq!(s.doc.cable_routes[0], before);
    assert_eq!(s.undo.len(), undo);

    run(&mut s, "timeline.suppress", json!({"feature": copies["feature"], "suppressed": true}));
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"][1]["reason"], "path");
    anchors[1]["occurrence"] = json!(copy);
    let e = s.execute("route.edit", &json!({"route": route, "anchors": anchors})).unwrap_err().to_string();
    assert!(e.contains("no active occurrence"), "{e}");
    anchors[1]["occurrence"] = json!("B");
    anchors[1]["point"] = json!([0, 30, 5]);
    run(&mut s, "route.edit", json!({"route": route, "anchors": anchors}));
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"][1]["path"], json!([first]));
}

/// The world point is on the shown part, so capturing a pending move does not add its offset
/// to an anchor a second time.
#[test]
fn saved_route_anchor_authors_on_a_shown_move_before_capture() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Guide", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Guide:1", "translate": [50, 0, 0], "capture": false}));
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": "Guide:1", "point": [52, 1, 2]}, {"occurrence": "root", "point": [60, 1, 2]}]}));
    assert_eq!(s.doc.cable_routes[0].anchors[0].point, Vec3::new(2.0, 1.0, 2.0));
    let before = run(&mut s, "route.list", json!({}));
    assert_eq!(before["routes"][0]["anchors"][0]["at"], json!([52.0, 1.0, 2.0]));
    run(&mut s, "component.capture_position", json!({}));
    assert_eq!(before, run(&mut s, "route.list", json!({})));
}

/// A preview that only moves a placement poses no joint, but its result still has the
/// cable routes: the lines it shows ride the moved part, instead of staying at the
/// committed placement beside the body the preview moved.
#[test]
fn a_placement_only_preview_moves_its_route_lines() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Guide", "grounded": false}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Guide:1", "translate": [50, 0, 0]}));
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": "Guide:1", "point": [52, 1, 2]}, {"occurrence": "root", "point": [60, 1, 2]}]}));
    let preview =
        s.preview_visible_world(&[("occurrence.align".into(), json!({"occurrence": "Guide:1", "from": [52, 0, 0], "to": [102, 0, 0]}))]).unwrap();
    let routes = preview.routes.expect("the preview resolves its routes");
    let (name, points) = routes.first().map(|(name, points)| (name.as_str(), points[0])).unwrap();
    assert_eq!((name, points), ("Route1", Vec3::new(102.0, 1.0, 2.0)), "the line follows the moved part");
}

/// A keyed study can suppress a placement that was readable in the base model. Saved checks
/// must revalidate anchors on each keyed pose rather than report a partial route.
#[test]
fn saved_route_rejects_an_anchor_lost_in_a_keyed_study() {
    let mut s = arm();
    run(&mut s, "component.create", json!({"name": "Guide"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let pattern =
        run(&mut s, "solid.pattern.rectangular", json!({"name": "Guides", "components": ["Guide"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 50}));
    let copy = pattern["occurrences"][0].as_u64().unwrap();
    run(&mut s, "config.configure", json!({"features": ["Guides"]}));
    run(&mut s, "config.row", json!({"name": "On", "values": {"suppress:Guides": false}}));
    run(&mut s, "config.row", json!({"name": "Off", "values": {"suppress:Guides": true}}));
    run(&mut s, "config.activate", json!({"row": "On"}));
    run(&mut s, "motion.study", json!({"name": "Fold", "steps": 2, "configs": [{"step": 0, "config": "On"}, {"step": 2, "config": "Off"}]}));
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": [copy], "point": [50, 0, 0]}, {"occurrence": "root", "point": [60, 0, 0]}]}));
    let before = s.doc.clone();
    let e = s.execute("route.check", &json!({"route": "Route1", "study": "Fold", "samples": 3})).unwrap_err().to_string();
    assert!(e.contains("route `Route1` anchor 0 is broken") && e.contains("occurrence path"), "{e}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
}

/// A route-only edit between steps of a keyed study keeps the study's retained baseline:
/// stepping back still returns the parameter the study set, instead of re-capturing the
/// study-modified state as the new baseline. A model edit between steps still discards it.
#[test]
fn a_route_edit_between_keyed_study_steps_keeps_the_baseline() {
    let reach = |s: &mut Session| {
        let listed = s.execute("parameters.list", &json!({})).unwrap();
        listed["parameters"].as_array().unwrap().iter().find(|p| p["name"] == "reach").and_then(|p| p["value"].as_f64()).unwrap_or(f64::NAN)
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "reach", "expression": "30 mm"}));
    run(&mut s, "solid.box", json!({"length": "reach", "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": "root", "point": [0, 0, 1]}, {"occurrence": "root", "point": [5, 0, 1]}]}));
    run(&mut s, "motion.study", json!({"name": "Scan", "steps": 2, "params": [{"step": 2, "name": "reach", "value": "40 mm"}]}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 2, "quiet": true}));
    assert_eq!(reach(&mut s), 40.0);

    // A rename, a creation and a deletion each keep the baseline: step 0 returns the
    // parameter the study changed, and the edit itself survives the step back.
    run(&mut s, "route.edit", json!({"route": "Route1", "name": "Dress pack"}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 0, "quiet": true}));
    assert_eq!(reach(&mut s), 30.0);
    assert_eq!(s.doc.cable_routes[0].name, "Dress pack");

    let second =
        run(&mut s, "route.create", json!({"anchors": [{"occurrence": "root", "point": [0, 0, 1]}, {"occurrence": "root", "point": [5, 0, 1]}]}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 2, "quiet": true}));
    assert_eq!(reach(&mut s), 40.0);
    run(&mut s, "route.delete", json!({"route": second["name"].as_str().unwrap()}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 0, "quiet": true}));
    assert_eq!(reach(&mut s), 30.0);
    assert_eq!((s.doc.cable_routes.len(), s.doc.cable_routes[0].name.as_str()), (1, "Dress pack"), "the step back kept the deletion");

    // A route created and deleted again leaves the routes as they were and moves only the
    // id counter: the baseline is kept all the same.
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 2, "quiet": true}));
    let net_zero =
        run(&mut s, "route.create", json!({"anchors": [{"occurrence": "root", "point": [0, 0, 1]}, {"occurrence": "root", "point": [5, 0, 1]}]}));
    run(&mut s, "route.delete", json!({"route": net_zero["name"].as_str().unwrap()}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 0, "quiet": true}));
    assert_eq!(reach(&mut s), 30.0, "a net-zero route edit keeps the baseline");
    assert_eq!(s.doc.cable_routes.len(), 1, "the routes stand as they were");

    // A model edit is not a route-only change: the pre-study baseline is discarded, so the
    // step back does not revert the edit, and the study-modified value stands.
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 2, "quiet": true}));
    assert_eq!(reach(&mut s), 40.0);
    run(&mut s, "parameters.add", json!({"name": "spare", "expression": "1 mm"}));
    run(&mut s, "motion.play", json!({"study": "Scan", "step": 0, "quiet": true}));
    assert_eq!(reach(&mut s), 40.0);
    assert!(
        run(&mut s, "parameters.list", json!({}))["parameters"].as_array().unwrap().iter().any(|p| p["name"] == "spare"),
        "the step back kept the model edit"
    );
}

/// A keyed study grows a pattern, a route is made on the grown copy, and the same step is
/// played again: the replay must regrow the copy under its saved id, so the anchor keeps
/// holding instead of naming an occurrence that was never made again. A step without the
/// growth removes the copy and breaks the anchor; the step back regrows it under the same
/// id again.
#[test]
fn a_route_anchor_keeps_its_generated_copy_through_a_replayed_step() {
    let anchor = |s: &mut Session| {
        let listed = run(s, "route.list", json!({}));
        let a = &listed["routes"][0]["anchors"][0];
        (a["state"].as_str().unwrap_or("missing").to_string(), a["reason"].as_str().unwrap_or("").to_string(), a["at"].clone())
    };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "copies", "expression": "2", "unit": ""}));
    run(&mut s, "component.create", json!({"name": "Guide"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"name": "Guides", "components": ["Guide"], "dir1": [1, 0, 0], "count1": "copies", "spacing1": 50}),
    );
    run(&mut s, "motion.study", json!({"name": "Grow", "steps": 2, "params": [{"step": 2, "name": "copies", "value": "3"}]}));
    run(&mut s, "motion.play", json!({"study": "Grow", "step": 2, "quiet": true}));
    assert!(s.doc.occurrences.iter().any(|o| o.name == "Guide:3"), "the study grew the pattern");
    run(&mut s, "route.create", json!({"anchors": [{"occurrence": "Guide:3", "point": [102, 2, 2]}, {"occurrence": "root", "point": [160, 2, 2]}]}));

    // The same step again: the replay regrows the copy under the id the anchor names.
    run(&mut s, "motion.play", json!({"study": "Grow", "step": 2, "quiet": true}));
    let (state, _, at) = anchor(&mut s);
    assert_eq!((state.as_str(), at), ("at", json!([102.0, 2.0, 2.0])), "the generated copy keeps its id");

    // A step without the growth: the copy is gone, and the anchor says so.
    run(&mut s, "motion.play", json!({"study": "Grow", "step": 0, "quiet": true}));
    let (state, reason, _) = anchor(&mut s);
    assert_eq!((state.as_str(), reason.as_str()), ("broken", "path"), "the pattern is back to two copies");

    // Back to the growing step: the copy returns under the same id.
    run(&mut s, "motion.play", json!({"study": "Grow", "step": 2, "quiet": true}));
    let (state, _, at) = anchor(&mut s);
    assert_eq!((state.as_str(), at), ("at", json!([102.0, 2.0, 2.0])), "the copy regrows under its saved id");
}

/// Corrupt stored counts or bends are not valid polylines, even when a call supplies a radius.
#[test]
fn saved_route_rejects_malformed_bends_before_drawing_or_checking_them() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({"anchors": [
            {"occurrence": "root", "point": [0, 0, 0]},
            {"occurrence": "root", "point": [10, 0, 0], "round": true, "radius": 5},
            {"occurrence": "root", "point": [10, 10, 0]}
        ]}),
    );
    let original = s.doc.cable_routes[0].anchors.clone();
    let check = json!({"route": "Route1", "radius": 2, "joint": "Turn", "from": 0, "to": 90, "samples": 2});
    let checked = run(&mut s, "route.check", check.clone());
    assert_eq!(checked["turns"][0]["radius_mm"].as_f64(), Some(5.0), "{checked}");
    for (index, r, round, reason) in [
        (1, None, true, "no bend radius"),
        (1, Some(f64::NAN), true, "must be above 0"),
        (1, Some(-1.0), false, "must be above 0"),
        (0, Some(5.0), true, "end of the route"),
    ] {
        let a = &mut s.doc_mut().cable_routes[0].anchors;
        a.clone_from(&original);
        a[index].round = round;
        a[index].radius = r;
        let e = s.execute("route.check", &check).unwrap_err().to_string();
        assert!(e.contains(reason), "{e}");
        assert!(s.shown_routes().is_empty());
    }
    for count in [1, 65] {
        s.doc_mut().cable_routes[0].anchors = vec![original[0].clone(); count];
        let e = s.execute("route.check", &check).unwrap_err().to_string();
        assert!(e.contains("2…64 anchors"), "{e}");
        assert!(s.shown_routes().is_empty());
    }
}

/// A route whose part is deleted keeps every anchor and names the broken one: `route.list`
/// reports it broken with its reason, and `route.check` refuses to walk a truncated route.
/// Undoing the deletion repairs the route.
#[test]
fn a_deleted_part_breaks_the_routes_anchor_until_undo() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({"anchors": [
            {"occurrence": "A", "point": [10, 0, 5]},
            {"occurrence": "B", "point": [0, 15, 5]},
            {"occurrence": "B", "point": [0, 30, 5]}
        ]}),
    );
    run(&mut s, "component.delete", json!({"component": "B"}));
    let listed = run(&mut s, "route.list", json!({}));
    let anchors = listed["routes"][0]["anchors"].as_array().cloned().unwrap_or_default();
    assert_eq!(anchors[0]["state"], "at", "{listed}");
    for broken in &anchors[1..] {
        assert_eq!(broken["state"], "broken", "{listed}");
        assert_eq!(broken["reason"], "path", "{listed}");
    }
    let e = s.execute("route.check", &json!({"route": "Route1", "joint": "Turn", "from": 0, "to": 90})).unwrap_err().to_string();
    assert!(e.contains("route `Route1` anchor 1 is broken"), "{e}");
    run(&mut s, "edit.undo", json!({}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!(listed["routes"][0]["anchors"].as_array().is_some_and(|anchors| anchors.iter().all(|anchor| anchor["state"] == "at")), "{listed}");
}

/// A relink that re-sources a linked design keeps every host id while the geometry under them
/// changes; the anchor's pinned source fingerprint catches it. Two source files sharing
/// their ids, as the relink's tree sync reuses them: the route's anchor on the nested part
/// breaks with the source reason until it is re-attached.
#[test]
fn a_resourced_link_breaks_the_routes_anchor() {
    let dir = std::env::temp_dir().join(format!("solidcraft-route-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.sc");
    run(&mut s_from(&source, 10), "file.save", json!({"path": source}));
    let mut s = Session::default();
    run(&mut s, "component.insert_design", json!({"path": source, "structure": true}));
    run(
        &mut s,
        "route.create",
        json!({"anchors": [
            {"occurrence": "NestedPart:1", "point": [5, 5, 5]},
            {"occurrence": "NestedPart:1", "point": [8, 5, 5]}
        ]}),
    );
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"][1]["state"], "at", "{listed}");
    // A different source, its parts sharing the first one's ids, replaces the link under the
    // same host component: every path and component id stays, the geometry changes.
    let other = dir.join("other.sc");
    run(&mut s_from(&other, 17), "file.save", json!({"path": other}));
    run(&mut s, "component.relink", json!({"component": "source", "path": other, "structure": true}));
    let listed = run(&mut s, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["anchors"][1]["state"], "broken", "{listed}");
    assert_eq!(listed["routes"][0]["anchors"][1]["reason"], "source", "{listed}");
    let _ = std::fs::remove_dir_all(&dir);

    /// A source design with one nested part, its box `size` mm long, named for the file it
    /// becomes: two sources differ in their box and in their name, so in their fingerprint.
    fn s_from(path: &std::path::Path, size: i64) -> Session {
        let mut s = Session::default();
        run(&mut s, "file.new", json!({"name": path.file_stem().unwrap().to_string_lossy()}));
        run(&mut s, "component.create", json!({"name": "NestedPart"}));
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": size, "width": 4, "height": 6, "body_name": "ChildBox"}));
        s
    }
}

/// What the view draws of a saved route: the centreline at the pose the world shows — its
/// marked corner's arc where the bend fits there, the anchors' own polyline where none is
/// marked — while a route with a broken anchor is left out entirely, for a partial line
/// would stand for a part of the route the design no longer has.
#[test]
fn shown_routes_draw_the_rounded_centreline_of_the_pose() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({"anchors": [
            {"occurrence": "A", "point": [0, 0, 0]},
            {"occurrence": "A", "point": [10, 0, 0], "round": true, "radius": 5},
            {"occurrence": "A", "point": [10, 10, 0]}
        ]}),
    );
    run(
        &mut s,
        "route.create",
        json!({"name": "Plain", "anchors": [{"occurrence": "A", "point": [0, 0, 0]}, {"occurrence": "B", "point": [0, 20, 0]}]}),
    );
    let shown = s.shown_routes();
    assert_eq!(shown.len(), 2, "{shown:?}");
    // The rounded route: the anchor, where the arc leaves the span, its 16 points, the far
    // anchor — 19 in all, the arc's middle at the R5 quarter circle's halfway.
    let (name, line) = &shown[0];
    assert_eq!(name, "Route1", "{shown:?}");
    assert_eq!(line.len(), 19, "{line:?}");
    assert_eq!(line[1], Vec3::new(5.0, 0.0, 0.0), "{line:?}");
    let middle = line[9];
    assert!((middle.x - (5.0 + 5.0 / std::f64::consts::SQRT_2)).abs() < 1e-9, "{line:?}");
    assert!((middle.y - (5.0 - 5.0 / std::f64::consts::SQRT_2)).abs() < 1e-9, "{line:?}");
    // The plain route: just its two anchors.
    assert_eq!(shown[1].0, "Plain", "{shown:?}");
    assert_eq!(shown[1].1, vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 20.0, 0.0)], "{shown:?}");
    // A broken anchor keeps the route out of the view until it is repaired.
    run(&mut s, "component.delete", json!({"component": "B"}));
    assert_eq!(s.shown_routes().len(), 1, "{:?}", s.shown_routes());
    assert_eq!(s.shown_routes()[0].0, "Route1");
}

/// A grounded base and a lid on a hinge along x through the origin, opening 0…120°: a cable
/// crossing the hinge between a tie on the lid and a tie on the base (part of #3719).
fn lid() -> Session {
    let mut s = Session::default();
    for name in ["Base", "Lid"] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
    }
    run(&mut s, "component.activate", json!({"component": "Base"}));
    run(&mut s, "solid.box", json!({"corner": [-40, -60, -16], "length": 80, "width": 57, "height": 6, "body_name": "Base plate"}));
    run(&mut s, "component.activate", json!({"component": "Lid"}));
    run(&mut s, "solid.box", json!({"corner": [-40, 3, 10], "length": 80, "width": 60, "height": 4, "body_name": "Lid plate"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "flip": true, "name": "Hinge", "limits": [[0, 120]], "a": {"occurrence": "Base", "point": [0, 0, 0], "z": [1, 0, 0]}, "b": {"occurrence": "Lid", "point": [0, 0, 0], "z": [1, 0, 0]}}),
    );
    s
}

/// The lid's cable across the hinge, its base tie turned back (`folded`) or in line, and
/// the one run along the hinge axis.
fn lid_cable(folded: bool) -> Value {
    json!([
        {"occurrence": "Lid", "point": [0, 30, 6], "direction": [0, -1, 0]},
        {"occurrence": "Base", "point": [10, -25, -6], "direction": [0, if folded { 1 } else { -1 }, 0]}
    ])
}

#[test]
fn a_saved_cable_holds_its_lengths_directions_and_slides() {
    let mut s = lid();
    let anchors = json!([
        {"occurrence": "Lid", "point": [0, 30, 6], "direction": [0, -2, 0]},
        {"occurrence": "Base", "point": [0, -10, -6], "slides": true},
        {"occurrence": "Base", "point": [30, -10, -6]}
    ]);
    // A cut length is shared out over the spans as laid: √(40² + 12²) + 30 = 71.76 mm apart, 8.04 spare.
    let made = run(&mut s, "route.create", json!({"name": "Lid cable", "anchors": anchors, "cut_length": 79.8, "od": 4}));
    let id = made["route"].as_u64().unwrap();
    let listed = run(&mut s, "route.list", json!({}));
    let route = &listed["routes"][0];
    let lengths: Vec<f64> = route["lengths"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    let first = (40.0f64 * 40.0 + 12.0 * 12.0).sqrt();
    let spare = 79.8 - first - 30.0;
    let expected = [first + spare * first / (first + 30.0), 30.0 + spare * 30.0 / (first + 30.0)];
    assert_eq!(lengths.len(), 2, "{listed}");
    assert!(lengths.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-9), "{listed}");
    assert_eq!(route["anchors"][0]["direction"], json!([0.0, -1.0, 0.0]), "{listed}");
    assert_eq!(route["anchors"][1]["slides"], true, "{listed}");
    assert!(route["anchors"][2]["direction"].is_null(), "{listed}");
    // Saved and read back as they were.
    let saved = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(saved.cable_routes, s.doc.cable_routes);
    // The direction turns with its part.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let turned = run(&mut s, "route.list", json!({}));
    let d: Vec<f64> = turned["routes"][0]["anchors"][0]["direction"].as_array().unwrap().iter().filter_map(Value::as_f64).collect();
    assert!((d[0]).abs() < 1e-9 && (d[1]).abs() < 1e-9 && (d[2] + 1.0).abs() < 1e-9, "{turned}");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    // Edits: keep the lengths, clear them, refuse what does not fit.
    run(&mut s, "route.edit", json!({"route": id, "name": "Lid cable 2"}));
    assert!(run(&mut s, "route.list", json!({}))["routes"][0]["lengths"].is_array());
    let e = s
        .execute(
            "route.edit",
            &json!({"route": id, "anchors": [{"occurrence": "Lid", "point": [0, 30, 6]}, {"occurrence": "Base", "point": [0, -10, -6]}]}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("one length a span"), "{e}");
    // New anchors further apart than the kept lengths reach are refused; the same anchors
    // again keep them.
    let wide = json!([
        {"occurrence": "Lid", "point": [0, 30, 6]},
        {"occurrence": "Base", "point": [0, -40, -6], "slides": true},
        {"occurrence": "Base", "point": [30, -40, -6]}
    ]);
    let e = s.execute("route.edit", &json!({"route": id, "anchors": wide})).unwrap_err().to_string();
    assert!(e.contains("spans 0 to 1 hold") && e.contains("shorter than their anchors"), "{e}");
    run(&mut s, "route.edit", json!({"route": id, "anchors": anchors}));
    // Across a sliding anchor only the sum must reach: 40 mm is short of the first span's
    // 41.8, and with 40 more for the second (30) the run reaches.
    run(&mut s, "route.edit", json!({"route": id, "lengths": [40, 40]}));
    let e = s.execute("route.edit", &json!({"route": id, "lengths": [40, 30]})).unwrap_err().to_string();
    assert!(e.contains("spans 0 to 1 hold 70 mm"), "{e}");
    run(&mut s, "route.edit", json!({"route": id, "lengths": null}));
    assert!(run(&mut s, "route.list", json!({}))["routes"][0]["lengths"].is_null());
    let refused = |s: &mut Session, params: Value, words: &str| {
        let e = s.execute("route.create", &params).unwrap_err().to_string();
        assert!(e.contains(words), "{e}");
    };
    let two = json!([{"occurrence": "Lid", "point": [0, 30, 6]}, {"occurrence": "Base", "point": [0, -10, -6]}]);
    refused(&mut s, json!({"anchors": two, "lengths": [1.0]}), "shorter than its anchors are apart");
    refused(&mut s, json!({"anchors": two, "lengths": [80.0, 1.0]}), "one length a span");
    refused(&mut s, json!({"anchors": two, "lengths": [80.0], "cut_length": 80}), "not both");
    refused(&mut s, json!({"anchors": two, "cut_length": 10}), "shorter than the anchors are apart");
    refused(
        &mut s,
        json!({"anchors": [{"occurrence": "Lid", "point": [0, 30, 6], "slides": true}, {"occurrence": "Base", "point": [0, -10, -6]}]}),
        "an end of the route",
    );
    refused(
        &mut s,
        json!({"anchors": [{"occurrence": "Lid", "point": [0, 30, 6]}, {"occurrence": "Base", "point": [0, -10, -6], "round": true, "radius": 5}, {"occurrence": "Base", "point": [30, -10, -6]}], "cut_length": 100}),
        "passes through every anchor",
    );
    refused(
        &mut s,
        json!({"anchors": [{"occurrence": "Lid", "point": [0, 30, 6], "direction": [0, 0, 0]}, {"occurrence": "Base", "point": [0, -10, -6]}]}),
        "`direction`",
    );
}

/// The cable's shape along the motion. Its base tie turned back, the cable bends far tighter
/// than R10 as it crosses the hinge, with 5 mm to spare over the anchors' longest distance
/// (31.0…57.2 mm over the opening); run along the hinge axis instead, it keeps above R12. The
/// straight-span report sees neither: two anchors have no corner to turn at.
#[test]
fn route_check_solves_the_cable_shape_along_the_motion() {
    let mut s = lid();
    let hinge = json!({"joint": "Hinge", "from": 0, "to": 120, "samples": 25, "radius": 10, "od": 4, "against": ["Base"]});
    let check = |s: &mut Session, anchors: Value, lengths: f64| {
        let mut p = hinge.clone();
        p["anchors"] = anchors;
        p["lengths"] = json!([lengths]);
        run(s, "route.check", p)
    };
    let folded = check(&mut s, lid_cable(true), 62.2);
    let shape = &folded["shape"];
    let samples = shape["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 25, "{folded}");
    assert!(samples.iter().all(|k| k["result"] == "solved"), "{folded}");
    let tightest = shape["tightest"]["radius_mm"].as_f64().unwrap();
    assert!(tightest > 0.5 && tightest < 2.5, "{folded}");
    assert!(shape["poses_below_radius"].as_u64().is_some_and(|n| n > 0), "{folded}");
    assert!(folded["turns"].as_array().is_some_and(Vec::is_empty), "{folded}");
    let along = check(
        &mut s,
        json!([
            {"occurrence": "Lid", "point": [-25, 4, 3], "direction": [1, 0, 0]},
            {"occurrence": "Base", "point": [25, -4, -3], "direction": [1, 0, 0]}
        ]),
        56.0,
    );
    let tightest = along["shape"]["tightest"]["radius_mm"].as_f64().unwrap();
    assert!(tightest > 12.0, "{along}");
    assert_eq!(along["shape"]["poses_below_radius"].as_u64(), Some(0), "{along}");
    assert_eq!(along["shape"].get("self_contact"), Some(&Value::Null), "{along}");
    // Without lengths there is no shape, and the reply is as before.
    let mut plain = hinge.clone();
    plain["anchors"] = lid_cable(true);
    assert!(run(&mut s, "route.check", plain).get("shape").is_none());
}

/// A cable too short for where the motion takes its anchors is reported pose by pose, with
/// the shortfall, rather than drawn taut through the parts. Laid with the lid open (its ties
/// 31.0 mm apart), 45 mm of cable cannot reach once the lid closes towards 57.2 mm.
#[test]
fn route_check_reports_where_a_cable_of_set_length_is_too_short() {
    let mut s = lid();
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 120}));
    let open = json!([
        {"occurrence": "Lid", "point": [0.0, 30.0 * (-0.5) - 6.0 * 0.75f64.sqrt(), 30.0 * 0.75f64.sqrt() + 6.0 * (-0.5)]},
        {"occurrence": "Base", "point": [10, -25, -6]}
    ]);
    let made = run(&mut s, "route.create", json!({"anchors": open, "lengths": [45.0]}));
    let checked = run(&mut s, "route.check", json!({"route": made["route"], "joint": "Hinge", "from": 120, "to": 0, "samples": 13}));
    let samples = checked["shape"]["samples"].as_array().unwrap();
    assert_eq!(samples[0]["result"], "solved", "{checked}");
    let short = samples.iter().find(|k| k["result"] == "too_short").expect("the lid closes past the cable's reach");
    let at = short["sample"].as_u64().unwrap() as usize;
    let reach = checked["lengths_mm"][at].as_f64().unwrap();
    assert!((short["deficit_mm"].as_f64().unwrap() - (reach - 45.0)).abs() < 1e-9, "{checked}");
    // A saved route reads its own lengths: the call cannot give others.
    let e = s.execute("route.check", &json!({"route": made["route"], "lengths": [50.0], "joint": "Hinge", "from": 0, "to": 90})).unwrap_err();
    assert!(e.to_string().contains("its own lengths"), "{e}");
}

/// The R20 hinge of the #3719 fixtures: a cable of exactly a quarter circle's length (10π)
/// between clamps at (−10, 10, 12) and (10, 30, 12), leaving them along +X and +Y, so at rest
/// its least-bending shape is the R20 quarter circle about (−10, 30, 12), whose midpoint is
/// (√200 − 10, 30 − √200, 12). A grounded 1 mm cube centred exactly there is reserved space the
/// solved cable's centreline passes through, while the anchor polyline's chord misses it.
fn r20_hinge(cube_off_arc: f64) -> Session {
    let mut s = Session::default();
    for name in ["A", "B"] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
    }
    run(&mut s, "component.activate", json!({"component": "A"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, -2], "radius": 4, "height": 12, "body_name": "Pivot"}));
    run(&mut s, "component.activate", json!({"component": "B"}));
    run(&mut s, "solid.cylinder", json!({"base": [0, 0, 3], "radius": 3, "height": 7, "body_name": "Bearing"}));
    run(&mut s, "solid.box", json!({"corner": [-2.5, 0, 3], "length": 5, "width": 30, "height": 4, "body_name": "Arm"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "A:1", "grounded": true}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "flip": true, "name": "Turn", "a": {"occurrence": "A", "face": [0, 0, 10], "x": [1, 0, 0]}, "b": {"occurrence": "B", "face": [0, 0, 10], "x": [1, 0, 0]}}),
    );
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Hinge cable",
            "anchors": [
                {"occurrence": "A:1", "point": [-10, 10, 12], "direction": [1, 0, 0]},
                {"occurrence": "B:1", "point": [10, 30, 12], "direction": [0, 1, 0]}
            ],
            "lengths": [31.41592653589793],
            "od": 2
        }),
    );
    run(&mut s, "component.create", json!({"name": "Reserved block", "activate": true, "grounded": true}));
    let mid = 200.0f64.sqrt();
    run(
        &mut s,
        "solid.box",
        json!({"center": [mid - 10.0 + cube_off_arc, 30.0 - mid, 12.0], "length": 1, "width": 1, "height": 1, "body_name": "Reserved block"}),
    );
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// The solved cable's body overlaps a part the sketch clearance stands clear of: the same
/// design, the same motion, two different answers from two different geometries, each honest
/// about what it measured (#3719).
#[test]
fn route_check_reports_where_the_solved_cable_overlaps_a_part() {
    let mut s = r20_hinge(0.0);
    let solved = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let si = &solved["solved_interference"];
    let samples = si["samples"].as_array().expect("every reached pose");
    assert_eq!(samples.len(), 11, "{solved}");
    assert_eq!(si["decided"].as_u64(), Some(11), "{solved}");
    assert_eq!(si["undecided"].as_u64(), Some(0), "{solved}");
    for s in samples {
        assert_eq!(s["parts"][0]["result"], "overlap", "{solved}");
        assert!(s["parts"][0]["volume_mm3"].as_f64().is_some_and(|v| v > 0.0), "{solved}");
        assert!(s["unbuilt"].is_null(), "{solved}");
    }
    // At rest the quarter circle's axis runs through the cube's centre, so the shared volume is
    // the cube's own (measured 0.9999999…): more than 0.99 of it.
    let first = samples[0]["parts"][0]["volume_mm3"].as_f64().unwrap();
    assert!(first > 0.99, "{solved}");
    // The arm swings the cable off the cube as it turns: less shared volume at the last pose.
    let last = samples[10]["parts"][0]["volume_mm3"].as_f64().unwrap();
    assert!(last < first, "{solved}");
    // The sketch tube on the anchor polyline misses the cube: its closest approach is the
    // analytic gap 20 − √200 − √2/2 − 1 − (1 − cos(π/16)) = 4.1315 mm — clear, by its own
    // question, in the same reply's sibling call.
    let sketch = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": 0, "samples": 2}),
    );
    let gap = sketch["clearance"]["min_mm"].as_f64().expect("the sketch tube measures");
    assert!((gap - 4.131543).abs() < 1e-4, "{sketch}");
    assert!(sketch.get("solved_interference").is_none(), "{sketch}");
}

/// Poses the cable cannot reach have no body, and say so: the check reports them unbuilt with
/// the shortfall, counts them undecided, and never reads their absence as clear.
#[test]
fn solved_interference_marks_poses_where_no_cable_body_stands() {
    let mut s = r20_hinge(0.0);
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -15, "samples": 16}),
    );
    let si = &checked["solved_interference"];
    let samples = si["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 16, "{checked}");
    // The same too-short tail `shape` reports, as the overlap check's own words.
    let unbuilt: Vec<&Value> = samples.iter().filter(|s| !s["unbuilt"].is_null()).collect();
    assert_eq!(unbuilt.len(), 3, "{checked}");
    assert!(unbuilt.iter().all(|s| s["parts"].as_array().is_some_and(Vec::is_empty)), "{checked}");
    assert!(unbuilt.iter().all(|s| s["unbuilt"].as_str().is_some_and(|why| why.contains("too short"))), "{checked}");
    assert_eq!(si["decided"].as_u64(), Some(13), "{checked}");
    assert_eq!(si["undecided"].as_u64(), Some(3), "{checked}");
}

/// A part the cable stands clear of while their boxes still overlap: the verdict comes from the
/// kernel's certified check, not the boxes-apart shortcut. The cube moved 2.5 mm along the arc
/// from its midpoint sits inside the cable's box at every pose, while its nearest corner stays
/// ≈1.8 mm from the centreline — past the cable's 1 mm radius, so nothing is shared.
#[test]
fn solved_interference_certifies_a_part_apart_where_their_boxes_still_overlap() {
    let mut s = r20_hinge(2.5);
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let si = &checked["solved_interference"];
    assert_eq!(si["decided"].as_u64(), Some(11), "{checked}");
    assert_eq!(si["undecided"].as_u64(), Some(0), "{checked}");
    let samples = si["samples"].as_array().unwrap();
    assert!(
        samples.iter().all(|s| s["parts"][0]["result"] == "no_overlap" && s["parts"][0].get("volume_mm3").is_none() && s["unbuilt"].is_null()),
        "{checked}"
    );
}

/// A spare cable's fold has two mirror shapes at a symmetric pose. The check follows the
/// branch the motion arrived on — the side its own earlier poses already lay on — while a Cable
/// body solved afresh at that pose picks its own, and here stands where neither block is: the
/// overlap the followed cable runs through is one the fresh solve never sees. That is the
/// check's reason to take its shape from the seeded chain: its verdicts read the same cable
/// `shape` reports, not a new guess at each pose.
#[test]
fn solved_interference_follows_the_branch_the_motion_arrived_on() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Hairpin",
            "anchors": [
                {"occurrence": "A:1", "point": [0, 10, 12], "direction": [0, 1, 0]},
                {"occurrence": "B:1", "point": [0, 30, 12], "direction": [0, -1, 0]}
            ],
            "lengths": [60],
            "od": 4
        }),
    );
    // Blocks either side of the fold. At 0° both anchors sit on the y axis with directions +Y
    // and −Y, so the fold's two mirror branches bulge one side of it or the other, past a block
    // each; at −15° the arm has swung the second anchor round and the fold lies plain across
    // both blocks' side of the axis.
    for (name, x) in [("Side block", 10.0), ("Mirror block", -10.0)] {
        run(&mut s, "component.create", json!({"name": name, "activate": true, "grounded": true}));
        run(&mut s, "solid.box", json!({"center": [x, 40, 12], "length": 6, "width": 6, "height": 6, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "solved_against": ["Side block:1", "Mirror block:1"], "joint": "Turn", "from": -15, "to": 0, "samples": 6}),
    );
    let samples = checked["solved_interference"]["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 6, "{checked}");
    let verdict = |sample: &Value, part: &str| sample["parts"].as_array().unwrap().iter().find(|p| p["part"] == part).unwrap().clone();
    // From −9° to 0° the followed fold lies on the mirror side only. That is its own history:
    // the poses between never cross back, and a fold on the side block's side at 0° would have
    // to pass through them.
    for sample in &samples[2..] {
        assert_eq!(verdict(sample, "Mirror block:1")["result"], "overlap", "{checked}");
        assert_eq!(verdict(sample, "Side block:1")["result"], "no_overlap", "{checked}");
    }
    // The same design, the same motion, through the Cable body's own path: every pose is solved
    // afresh, without the pose before. At the symmetric pose its fold stands where neither
    // block is — the overlap above is one it does not see, though it saw the same fold as the
    // check while the arm held the pose asymmetric.
    run(&mut s, "route.body", json!({"route": "Hairpin", "body_name": "Cable"}));
    run(&mut s, "motion.study", json!({"name": "Swing", "steps": 5, "keys": [{"joint": "Turn", "points": [[0, -15], [5, 0]]}]}));
    let found = run(&mut s, "motion.interference", json!({"study": "Swing", "occurrences": ["root"], "against": ["Side block:1", "Mirror block:1"]}));
    let collisions = found["collisions"].as_array().unwrap();
    assert!(collisions.iter().any(|c| c["a"] == "Mirror block:1" && c["first_step"] == 0.0), "{found}");
    for c in collisions {
        assert!(c["last_step"].as_f64().unwrap() < 5.0, "the fresh solve misses both blocks at the symmetric pose: {found}");
    }
}

/// A part that moves with the motion is placed where each pose leaves it. The rider block on
/// the arm sits on the cable's arc at rest and is swung out of it as the arm turns: the
/// verdicts follow it pose by pose, where a placement read once at the first pose would keep
/// reporting the block the cable ran through at rest.
#[test]
fn solved_interference_places_a_moving_part_where_each_pose_leaves_it() {
    let mut s = r20_hinge(0.0);
    // The rider at the arc's midpoint, on the arm: at rest it is the reserved block of the
    // headline test, and the cable's axis runs through its centre.
    run(&mut s, "component.activate", json!({"component": "B"}));
    let mid = 200.0f64.sqrt();
    run(&mut s, "solid.box", json!({"center": [mid - 10.0, 30.0 - mid, 12.0], "length": 1, "width": 1, "height": 1, "body_name": "Rider block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["B:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let samples = checked["solved_interference"]["samples"].as_array().unwrap();
    let verdict = |sample: &Value, body: &str| sample["parts"].as_array().unwrap().iter().find(|p| p["body"] == body).unwrap().clone();
    // At rest the rider shares its whole volume with the cable, as the grounded block does.
    assert_eq!(verdict(&samples[0], "Rider block")["result"], "overlap", "{checked}");
    assert!(verdict(&samples[0], "Rider block")["volume_mm3"].as_f64().is_some_and(|v| v > 0.99), "{checked}");
    // The arm's own parts stand apart from the cable at every pose.
    for sample in samples {
        assert_eq!(verdict(sample, "Arm")["result"], "no_overlap", "{checked}");
        assert_eq!(verdict(sample, "Bearing")["result"], "no_overlap", "{checked}");
    }
    // At −10° the arm has carried the rider out of the cable's arc: clear, where the rider's
    // placement read once at rest would still sit on the arc and report the rest pose's
    // overlap.
    assert_eq!(verdict(&samples[10], "Rider block")["result"], "no_overlap", "{checked}");
}

/// The check runs on anchors given in the call, with their `lengths`, as it does on a saved
/// route: the same R20 cable, ad hoc, runs through the same block.
#[test]
fn solved_interference_runs_on_anchors_given_in_the_call() {
    let mut s = r20_hinge(0.0);
    let checked = run(
        &mut s,
        "route.check",
        json!({
            "anchors": [
                {"occurrence": "A:1", "point": [-10, 10, 12], "direction": [1, 0, 0]},
                {"occurrence": "B:1", "point": [10, 30, 12], "direction": [0, 1, 0]}
            ],
            "lengths": [31.41592653589793],
            "od": 2,
            "solved_against": ["Reserved block:1"],
            "joint": "Turn",
            "from": 0,
            "to": -10,
            "samples": 11
        }),
    );
    let si = &checked["solved_interference"];
    assert_eq!(si["decided"].as_u64(), Some(11), "{checked}");
    let samples = si["samples"].as_array().unwrap();
    assert!(samples.iter().all(|s| s["parts"][0]["result"] == "overlap" && s["unbuilt"].is_null()), "{checked}");
    assert!(samples[0]["parts"][0]["volume_mm3"].as_f64().is_some_and(|v| v > 0.99), "{checked}");
}

/// The hairpin's two-block fixture with the fold accepted where it lies plain: the arm at
/// −15°, where the fold crosses the mirror side. Returns the reopened session and the check
/// run at the symmetric pose, 0°.
fn hairpin_accepted() -> (Session, Value) {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Hairpin",
            "anchors": [
                {"occurrence": "A:1", "point": [0, 10, 12], "direction": [0, 1, 0]},
                {"occurrence": "B:1", "point": [0, 30, 12], "direction": [0, -1, 0]}
            ],
            "lengths": [60],
            "od": 4
        }),
    );
    for (name, x) in [("Side block", 10.0), ("Mirror block", -10.0)] {
        run(&mut s, "component.create", json!({"name": name, "activate": true, "grounded": true}));
        run(&mut s, "solid.box", json!({"center": [x, 40, 12], "length": 6, "width": 6, "height": 6, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    // The control: at the symmetric pose, cold, the fold lands where neither block is.
    let cold = run(
        &mut s,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "solved_against": ["Side block:1", "Mirror block:1"], "joint": "Turn", "from": 0, "to": 0, "samples": 2}),
    );
    assert!(cold["shape"]["followed_accepted"].is_null(), "{cold}");
    assert!(
        cold["solved_interference"]["samples"].as_array().unwrap().iter().all(|sample| sample["parts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["result"] == "no_overlap")),
        "{cold}"
    );
    // Accept the fold where the arm holds it plain.
    run(&mut s, "joint.drive", json!({"joint": "Turn", "value": -15}));
    let accepted = run(&mut s, "route.accept", json!({"route": "Hairpin"}));
    assert_eq!(accepted["spans"].as_u64(), Some(1), "{accepted}");
    assert!((accepted["length_mm"].as_f64().unwrap_or(f64::NAN) - 60.0).abs() < 1e-9, "{accepted}");
    // The acceptance is what a design file saves: it survives the save and reopen.
    let saved = s.doc.to_json();
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    run(&mut reopened, "joint.drive", json!({"joint": "Turn", "value": 0}));
    let listed = run(&mut reopened, "route.list", json!({}));
    assert_eq!(listed["routes"][0]["accepted"]["spans"].as_u64(), Some(1), "{listed}");
    let checked = run(
        &mut reopened,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "solved_against": ["Side block:1", "Mirror block:1"], "joint": "Turn", "from": 0, "to": 0, "samples": 2}),
    );
    (reopened, checked)
}

/// An accepted installation follows through the save and reopen, and the check reads the cable
/// the user installed: the fold accepted at −15° still lies on the mirror side at the symmetric
/// pose, where the cold solve of the same route stands on neither side.
#[test]
fn an_accepted_installation_follows_through_save_and_reopen() {
    let (mut s, checked) = hairpin_accepted();
    assert_eq!(checked["shape"]["followed_accepted"], json!(true), "{checked}");
    let samples = checked["solved_interference"]["samples"].as_array().unwrap();
    let verdict = |sample: &Value, part: &str| sample["parts"].as_array().unwrap().iter().find(|p| p["part"] == part).unwrap().clone();
    for sample in samples {
        assert_eq!(verdict(sample, "Mirror block:1")["result"], "overlap", "{checked}");
        assert_eq!(verdict(sample, "Side block:1")["result"], "no_overlap", "{checked}");
    }
    // The Cable body follows the accepted installation too: at the symmetric pose it lies on
    // the mirror side, where its cold rebuild of the same route stands on neither.
    run(&mut s, "route.body", json!({"route": "Hairpin", "body_name": "Cable"}));
    run(&mut s, "motion.study", json!({"name": "Hold", "steps": 1, "keys": [{"joint": "Turn", "points": [[0, 0], [1, 0]]}]}));
    let found = run(&mut s, "motion.interference", json!({"study": "Hold", "occurrences": ["root"], "against": ["Side block:1", "Mirror block:1"]}));
    let collisions = found["collisions"].as_array().unwrap();
    assert!(collisions.iter().any(|c| c["a"] == "Mirror block:1"), "{found}");
    assert!(!collisions.iter().any(|c| c["a"] == "Side block:1"), "{found}");
}

/// The acceptance anchors the branch where the pose is near it, and yields to the geometry
/// where it is not: at −30°, 45° past the acceptance, the seeded check and the cold solve of
/// the same route agree exactly (the arm has swung the fold plainly onto the side block, and
/// the geometry leaves one shape to find).
#[test]
fn an_acceptance_anchors_nearby_and_yields_to_the_geometry_far_away() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Hairpin",
            "anchors": [
                {"occurrence": "A:1", "point": [0, 10, 12], "direction": [0, 1, 0]},
                {"occurrence": "B:1", "point": [0, 30, 12], "direction": [0, -1, 0]}
            ],
            "lengths": [60],
            "od": 4
        }),
    );
    for (name, x) in [("Side block", 10.0), ("Mirror block", -10.0)] {
        run(&mut s, "component.create", json!({"name": name, "activate": true, "grounded": true}));
        run(&mut s, "solid.box", json!({"center": [x, 40, 12], "length": 6, "width": 6, "height": 6, "body_name": name}));
        run(&mut s, "component.activate", json!({"component": "root"}));
    }
    let at = |s: &mut Session, from: f64, against: &str| {
        run(
            s,
            "route.check",
            json!({"route": "Hairpin", "od": 4, "solved_against": [against], "joint": "Turn", "from": from, "to": from, "samples": 2}),
        )
    };
    // Far past the acceptance the seeded chain and the cold solve agree: both find the fold
    // the arm has swung onto the side block.
    let cold = at(&mut s, -30.0, "Side block:1");
    assert!(cold["shape"]["followed_accepted"].is_null(), "{cold}");
    assert_eq!(cold["solved_interference"]["samples"][0]["parts"][0]["result"], "overlap", "{cold}");
    let cold_volume = cold["solved_interference"]["samples"][0]["parts"][0]["volume_mm3"].as_f64().unwrap();
    run(&mut s, "joint.drive", json!({"joint": "Turn", "value": -15}));
    run(&mut s, "route.accept", json!({"route": "Hairpin"}));
    run(&mut s, "joint.drive", json!({"joint": "Turn", "value": -30}));
    let seeded = at(&mut s, -30.0, "Side block:1");
    assert_eq!(seeded["shape"]["followed_accepted"], json!(true), "{seeded}");
    assert_eq!(seeded["solved_interference"]["samples"][0]["parts"][0]["result"], "overlap", "{seeded}");
    let seeded_volume = seeded["solved_interference"]["samples"][0]["parts"][0]["volume_mm3"].as_f64().unwrap();
    assert!((seeded_volume - cold_volume).abs() < 1e-9, "{seeded} against {cold}");
}

/// An acceptance answers the route's anchors and lengths as they were: replacing either clears
/// it, and a diameter or name edit keeps it.
#[test]
fn editing_a_route_clears_its_accepted_installation() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({
            "name": "Dress pack",
            "anchors": [
                {"occurrence": "A:1", "point": [0, 10, 12], "direction": [0, 1, 0]},
                {"occurrence": "B:1", "point": [0, 30, 12], "direction": [0, -1, 0]}
            ],
            "lengths": [60]
        }),
    );
    run(&mut s, "route.accept", json!({"route": "Dress pack"}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!(listed["routes"][0]["accepted"].is_object(), "{listed}");
    // A diameter edit keeps the acceptance: the centreline it records is unchanged.
    run(&mut s, "route.edit", json!({"route": "Dress pack", "od": 5}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!(listed["routes"][0]["accepted"].is_object(), "{listed}");
    // Replacing the lengths clears it: the acceptance answered a different cable.
    run(&mut s, "route.edit", json!({"route": "Dress pack", "lengths": [65]}));
    let listed = run(&mut s, "route.list", json!({}));
    assert!(listed["routes"][0]["accepted"].is_null(), "{listed}");
    let checked = run(&mut s, "route.check", json!({"route": "Dress pack", "joint": "Turn", "from": 0, "to": 0, "samples": 2}));
    assert!(checked["shape"]["followed_accepted"].is_null(), "{checked}");
}

/// `route.accept` refuses what it cannot accept: a route without lengths (no shape to accept),
/// and a cable too short for where the parts are placed.
#[test]
fn route_accept_refuses_what_it_cannot_solve() {
    let mut s = arm();
    run(
        &mut s,
        "route.create",
        json!({"name": "Path", "anchors": [{"occurrence": "A", "point": [10, 0, 5]}, {"occurrence": "B", "point": [0, 30, 5]}]}),
    );
    let e = s.execute("route.accept", &json!({"route": "Path"})).unwrap_err().to_string();
    assert!(e.contains("lengths"), "{e}");
    let mut s = r20_hinge(0.0);
    run(&mut s, "joint.drive", json!({"joint": "Turn", "value": -15}));
    let e = s.execute("route.accept", &json!({"route": "Hinge cable"})).unwrap_err().to_string();
    assert!(e.contains("too short"), "{e}");
}

/// The R20 hinge with a wall facing its arc's bulge and a keep-out block behind the wall: the
/// parts the wall-vs-keep-out demo of #3719 needs. The wall's plane is 6.5 mm past the
/// anchors' chord towards the arc's 5.86 mm bulge — the cable's surface rests on it, so the
/// centreline is held a radius (1 mm) above, at 5.5 mm, where the free arc's 0.36 mm dip is a
/// point contact. The block sits past the wall: the free cable's body dips into it, the leaned
/// cable's surface only reaches the plane.
fn r20_wall_demo() -> Session {
    let mut s = r20_hinge(0.0);
    run(&mut s, "component.create", json!({"name": "Block", "activate": true, "grounded": true}));
    run(&mut s, "solid.box", json!({"center": [7.0, 12.5, 12.0], "length": 5, "width": 5, "height": 5, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    s
}

/// The wall's plane 6.5 mm past the R20 anchors' chord (the cable's surface rests on it),
/// anchored to the part `occurrence` names.
fn chord_wall(occurrence: &str) -> Value {
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    json!({"occurrence": occurrence, "point": [6.5 * inv, 20.0 - 6.5 * inv, 12.0], "normal": [-inv, inv, 0.0]})
}

/// The #3719 demo, in the app's own terms: the same design, the same motion — the keep-out
/// flags the overlap and the cable's shape stands as it was, while the wall in the same place
/// bends the cable onto it and the keep-out then reads the leaned shape: one cable, two
/// honest answers.
#[test]
fn a_wall_bends_the_cable_a_keep_out_only_flags() {
    let mut s = r20_wall_demo();
    // The keep-out alone: the free cable dips into the block at the start of the motion, and
    // its shape is the free solve's (nothing bends it away).
    let flagged = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Block:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    assert!(flagged["shape"]["wall"].is_null(), "{flagged}");
    let parts = flagged["solved_interference"]["samples"][0]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["result"], "overlap", "{flagged}");
    assert!(parts[0]["volume_mm3"].as_f64().is_some_and(|v| v > 0.0), "{flagged}");
    // The wall in the same place: the cable leans on it, the touch where the free arc's
    // deepest point is lifted onto the centreline's plane (5.5 mm past the chord), and the
    // keep-out behind the wall reads the leaned shape: the cable's surface rests on the plane
    // and no further — pure contact, certified apart.
    let leaned = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "wall": chord_wall("A:1"), "solved_against": ["Block:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let wall = leaned["shape"]["wall"].as_array().unwrap();
    assert_eq!(wall[0]["result"], "contact", "{leaned}");
    let at = wall[0]["at"].as_array().unwrap();
    for (got, want) in at.iter().zip([3.89, 16.11, 12.0]) {
        assert!((got.as_f64().unwrap() - want).abs() < 0.05, "{leaned}");
    }
    let parts = leaned["solved_interference"]["samples"][0]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["result"], "no_overlap", "{leaned}");
    // Deeper into the swing the cable would take the wall along a stretch: said so, never
    // passed off as clear.
    assert_eq!(wall[2]["result"], "unsupported", "{leaned}");
    assert!(wall[2]["reason"].as_str().is_some_and(|why| why.contains("along a stretch")), "{leaned}");
    let unbuilt = leaned["solved_interference"]["samples"][2]["unbuilt"].as_str().unwrap_or_default();
    assert!(unbuilt.contains("along a stretch"), "{leaned}");
}

/// The wall anchored to the moving arm: the cable leans on it at rest, the arm swings it away,
/// and the cable stands free — the pose between, where the cable would take the wall along a
/// stretch, is said so.
#[test]
fn the_cable_leaves_the_wall_as_its_part_moves_away() {
    let mut s = r20_wall_demo();
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "wall": chord_wall("B:1"), "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let wall = checked["shape"]["wall"].as_array().unwrap();
    assert_eq!(wall[0]["result"], "contact", "{checked}");
    assert_eq!(wall[1]["result"], "unsupported", "{checked}");
    for sample in &wall[2..] {
        assert_eq!(sample["result"], "free", "{checked}");
    }
}

/// A dip the cable would take along a stretch of the wall is refused with the reason, at every
/// level of the reply: the wall's own report, the shape's per-pose result, and the overlap
/// check's unbuilt. Never a silent clear.
#[test]
fn a_deep_parallel_dip_is_refused_not_pretended() {
    let mut s = r20_wall_demo();
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    let deep = json!({"occurrence": "A:1", "point": [3.0 * inv, 20.0 - 3.0 * inv, 12.0], "normal": [-inv, inv, 0.0]});
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "wall": deep, "solved_against": ["Block:1"], "joint": "Turn", "from": 0, "to": 0, "samples": 2}),
    );
    let wall = checked["shape"]["wall"].as_array().unwrap();
    assert!(wall.iter().all(|w| w["result"] == "unsupported" && w["reason"].as_str().is_some_and(|r| r.contains("along a stretch"))), "{checked}");
    assert!(checked["shape"]["samples"].as_array().unwrap().iter().all(|s| s["result"] == "wall_refused"), "{checked}");
    let unbuilt = checked["solved_interference"]["samples"][0]["unbuilt"].as_str().unwrap_or_default();
    assert!(unbuilt.contains("along a stretch"), "{checked}");
}

/// The R20 hinge with a rounded wall grazing its arc's midpoint from the concave side: a
/// cylinder of `radius` whose surface the free arc dips 0.1 mm under at rest, the cable's
/// surface resting on it (the centreline a radius off). The wall's part is grounded, so the
/// wall stands still while the arm swings the cable across it.
fn r20_rounded_wall(radius: f64) -> (Session, Value) {
    let s = r20_hinge(0.0);
    // The free R20 arc's midpoint, and the cylinder's axis on the concave side, a tenth of a
    // millimetre clear at rest: the arm swings the cable in as the motion runs. The arc's own
    // 20 mm bends tighter than the wall, so the dip stays narrow — one touch holds it.
    let mid = [4.142, 15.858, 12.0];
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    let off = radius + 1.0 + 0.1;
    let axis = [mid[0] - off * inv, mid[1] + off * inv, mid[2]];
    let wall = json!({"occurrence": "A:1", "point": axis, "normal": [0.0, 0.0, 1.0], "radius": radius});
    (s, wall)
}

/// A rounded wall leans like a flat one and props the touch: the same R20 hinge, the same
/// motion — the cable crosses the wall's surface as the arm swings, touches it where the arc
/// dips, and the touch's bend keeps at least the wall's own radius plus the cable's (an 8 mm
/// rounding, an OD4 cable: 10 mm). The poses where the dip deepens past one touch are said so,
/// never passed off as clear.
#[test]
fn a_rounded_wall_touches_and_props_the_cables_bend() {
    let (mut s, wall) = r20_rounded_wall(8.0);
    let checked =
        run(&mut s, "route.check", json!({"route": "Hinge cable", "od": 2, "wall": wall, "joint": "Turn", "from": 0, "to": -10, "samples": 11}));
    let samples = checked["shape"]["wall"].as_array().unwrap();
    // At rest the wall grazes: the arm has not yet swung the cable into it.
    assert_eq!(samples[0]["result"], "free", "{checked}");
    // Mid-swing the cable leans: the touch's bend keeps the wall's own 10 mm (8 mm rounding +
    // the OD4 cable's 2), to the solver's own measure.
    let contacts: Vec<&Value> = samples.iter().filter(|w| w["result"] == "contact").collect();
    assert!(!contacts.is_empty(), "{checked}");
    for touch in &contacts {
        let bend = touch["bend_mm"].as_f64().unwrap();
        assert!(bend >= 10.0 * 0.95, "a touch bent tighter than the wall props: {bend}, {checked}");
    }
    // Deeper into the swing the dip deepens past one touch: said so, each way it comes out.
    for w in samples.iter() {
        let result = w["result"].as_str().unwrap();
        assert!(matches!(result, "free" | "contact" | "unsupported" | "not_solved"), "{checked}");
    }
}

/// The hairpin's fold against a rounded wall: a small rounding (0.5 mm, the cable's 2 mm on
/// top) touches the fold at its tip — one point, the fold's own bend standing (7.5 mm, well
/// above the rounding's 2.5) — where a rounding the fold would wrap around (7 mm, 9 mm with
/// the cable) is a contact interval, refused with the reason. One fold, two honest answers:
/// what a point touch can hold, and what only an interval can.
#[test]
fn a_small_rounding_touches_the_fold_a_big_one_cannot_hold() {
    let mut s = r20_hinge(0.0);
    run(&mut s, "route.delete", json!({"route": "Hinge cable"}));
    run(
        &mut s,
        "route.create",
        json!({"anchors": [
            {"occurrence": "A:1", "point": [0, 10, 12], "direction": [0, 1, 0]},
            {"occurrence": "B:1", "point": [0, 30, 12], "direction": [0, -1, 0]}],
          "lengths": [60], "od": 4, "name": "Hairpin"}),
    );
    // The fold's tightest bend at −15°, from the free solve: 7.56 mm at its tip.
    let free = run(
        &mut s,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "solved_against": ["A:1"], "joint": "Turn", "from": -15, "to": -15, "samples": 2}),
    );
    let tightest = free["shape"]["tightest"].as_object().unwrap();
    let tip = tightest["at"].as_array().unwrap();
    let free_bend = tightest["radius_mm"].as_f64().unwrap();
    assert!((6.5..8.5).contains(&free_bend), "the fold's own bend: {free_bend}, {free}");
    let wall = |radius: f64| {
        let off = radius + 2.0 - 0.1;
        json!({"occurrence": "A:1", "point": [tip[0].as_f64().unwrap(), tip[1].as_f64().unwrap() - off, 12.0], "normal": [0.0, 0.0, 1.0], "radius": radius})
    };
    // The small rounding: the fold touches it at its tip, its own bend standing.
    let touched = run(
        &mut s,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "wall": wall(0.5), "solved_against": ["A:1"], "joint": "Turn", "from": -15, "to": -15, "samples": 2}),
    );
    let samples = touched["shape"]["wall"].as_array().unwrap();
    assert_eq!(samples[1]["result"], "contact", "{touched}");
    let bend = samples[1]["bend_mm"].as_f64().unwrap();
    assert!((2.5 * 0.95..10.0).contains(&bend), "the fold's own bend at the touch: {bend}, {touched}");
    // The big rounding: the fold would wrap it — a contact interval, refused with the reason.
    let wrapped = run(
        &mut s,
        "route.check",
        json!({"route": "Hairpin", "od": 4, "wall": wall(7.0), "solved_against": ["A:1"], "joint": "Turn", "from": -15, "to": -15, "samples": 2}),
    );
    let samples = wrapped["shape"]["wall"].as_array().unwrap();
    assert!(samples.iter().all(|w| w["result"] == "unsupported"), "{wrapped}");
    assert!(samples[1]["reason"].as_str().is_some_and(|r| r.contains("along a stretch")), "{wrapped}");
}

/// A motion the mechanism stops short of is checked where it actually stopped: the stopped
/// pose reports the joint's held value, not the one it asked for, and the poses past the stop
/// are absent, never guessed.
#[test]
fn solved_interference_reports_the_pose_the_motion_actually_reached() {
    let mut s = r20_hinge(0.0);
    run(&mut s, "component.create", json!({"name": "Bumper", "activate": true, "grounded": true}));
    run(&mut s, "solid.box", json!({"corner": [6.0, 25.0, 4.0], "length": 2.0, "width": 4.0, "height": 2.0, "body_name": "Bumper"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "contact.create", json!({"occurrences": ["B:1", "Bumper:1"]}));
    run(&mut s, "contact.enable_sets", json!({}));
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    assert_eq!(checked["stopped_at"].as_u64(), Some(7), "{checked}");
    let samples = checked["solved_interference"]["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 8, "{checked}");
    // The bumper's upper-left corner (6, 25) first touches the arm's long side at −6.8468°:
    // the held pose stands short of the −7° the sample asked for, in the reply's own numbers.
    let held = samples[7]["reached"][0]["values"][0].as_f64().unwrap().to_degrees();
    assert!((held - -6.846753).abs() < 0.001, "{checked}");
    let asked = samples[7]["requested"][0]["values"][0].as_f64().unwrap().to_degrees();
    assert!((asked - -7.0).abs() < 1e-9, "{checked}");
    // A far part stands apart at every reached pose: certified, with nothing to measure.
    let clear = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Bumper:1"], "joint": "Turn", "from": 0, "to": 0, "samples": 2}),
    );
    let samples = clear["solved_interference"]["samples"].as_array().unwrap();
    assert_eq!(clear["solved_interference"]["decided"].as_u64(), Some(2), "{clear}");
    assert!(samples.iter().all(|s| s["parts"][0]["result"] == "no_overlap" && s["parts"][0].get("volume_mm3").is_none()), "{clear}");
}

/// A budget that runs out leaves the pairs it did not reach unchecked, with the reason: the
/// reply never turns an unanswered pair into a clear one, and the poses it did check stand.
#[test]
fn solved_interference_leaves_pairs_unchecked_when_its_budget_runs_out() {
    let mut s = r20_hinge(0.0);
    let checked = run(
        &mut s,
        "route.check",
        json!({"route": "Hinge cable", "od": 2, "solved_against": ["Reserved block:1"], "budget_s": 0.000000001, "joint": "Turn", "from": 0, "to": -10, "samples": 11}),
    );
    let si = &checked["solved_interference"];
    assert_eq!(si["decided"].as_u64(), Some(0), "{checked}");
    assert_eq!(si["undecided"].as_u64(), Some(11), "{checked}");
    let samples = si["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 11, "{checked}");
    assert!(
        samples.iter().all(|s| s["parts"][0]["result"] == "unchecked" && s["parts"][0]["reason"].as_str().is_some_and(|why| why.contains("budget"))),
        "{checked}"
    );
    // The shape itself still solved: the check's budget stops its pairs, not the solve.
    assert_eq!(checked["shape"]["samples"].as_array().unwrap().len(), 11, "{checked}");
}

/// `solved_against` is refused where it cannot run, with the reason: against both geometries
/// at once, without the lengths that solve the cable, and with an outside diameter but
/// nothing to check against.
#[test]
fn solved_against_is_refused_where_it_cannot_run() {
    let mut s = r20_hinge(0.0);
    let both = s
        .execute(
            "route.check",
            &json!({"route": "Hinge cable", "od": 2, "against": ["Reserved block:1"], "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -10}),
        )
        .unwrap_err()
        .to_string();
    assert!(both.contains("not both"), "{both}");
    let unlengthed = s
        .execute(
            "route.check",
            &json!({"anchors": [
                {"occurrence": "A:1", "point": [-10, 10, 12], "direction": [1, 0, 0]},
                {"occurrence": "B:1", "point": [10, 30, 12], "direction": [0, 1, 0]}
            ], "od": 2, "solved_against": ["Reserved block:1"], "joint": "Turn", "from": 0, "to": -10}),
        )
        .unwrap_err()
        .to_string();
    assert!(unlengthed.contains("lengths"), "{unlengthed}");
    // `od` alone sizes the fold check (#32658); it asks for no clearance or overlap check.
    let bare = run(&mut s, "route.check", json!({"route": "Hinge cable", "od": 2, "joint": "Turn", "from": 0, "to": -10}));
    assert!(bare["clearance"].is_null() && bare["solved_interference"].is_null(), "{bare}");
}

fn placed_part(id: u64, component: u64, parent: u64, x: f64) -> solidcraft_doc::Occurrence {
    let mut transform = solidcraft_doc::IDENTITY;
    transform[0][0] = 1.0 + x / 7.0;
    transform[0][3] = x;
    transform[1][2] = x * 0.1;
    solidcraft_doc::Occurrence {
        id,
        component,
        parent,
        name: format!("part{id}"),
        transform,
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

/// Three levels, the second component placed twice, one id used twice and one parent that does
/// not exist.
fn placed_parts() -> solidcraft_doc::Document {
    solidcraft_doc::Document {
        occurrences: vec![
            placed_part(1, 1, 0, 10.0),
            placed_part(2, 2, 1, 3.3),
            placed_part(3, 2, 1, 5.1),
            placed_part(4, 4, 2, 0.7),
            placed_part(4, 5, 2, 9.9),
            placed_part(6, 6, 77, 2.2),
        ],
        ..solidcraft_doc::Document::default()
    }
}

/// `positions` against the search for each occurrence's world that it used to make, on `doc`.
fn positions_same_as_old(doc: solidcraft_doc::Document) {
    let bits = |m: &solidcraft_doc::Mat| m.iter().flatten().map(|x| x.to_bits()).collect::<Vec<u64>>();
    let s = Session::new(doc);
    let got = super::positions(&s);
    let old_world = |id| solidcraft_doc::joints::occurrence_world(&s.doc, id);
    let old: Vec<(String, solidcraft_doc::Mat)> = s.doc.occurrences.iter().map(|o| (o.name.clone(), old_world(o.id))).collect();
    assert!(got.len() >= old.len());
    for ((name, world), (was_name, was)) in got.iter().zip(&old) {
        assert_eq!((name, bits(world)), (was_name, bits(was)));
    }
}

/// #27896: each occurrence's world is looked up once for the design, and `positions` puts it
/// where the search for each one did, to the bit.
#[test]
fn positions_are_where_each_occurrence_is_as_before() {
    positions_same_as_old(placed_parts());
    // With a flexible occurrence's copy posed, which `positions` lists after the occurrences.
    let mut doc = placed_parts();
    let transform = placed_part(0, 0, 0, 4.4).transform;
    doc.assembly.poses = vec![solidcraft_doc::joints::PlacedPose { occurrence: 2, through: Vec::new(), inner: 4, transform }];
    doc.assembly.order_poses();
    positions_same_as_old(doc);
}

/// The cable's body: its volume and centroid in the world, where the parts are now.
fn cable_measure(s: &Session) -> (f64, Vec3) {
    let m = crate::kernel::measure(&s.model.state().body("Cable").unwrap().body).unwrap();
    (m.volume, m.centroid)
}

#[test]
fn a_cable_body_follows_its_route_as_the_hinge_turns_and_keeps_its_length() {
    let mut s = lid();
    // The ties are 57.2 mm apart with the lid shut, the furthest they get: 5 mm spare there.
    let made = run(&mut s, "route.create", json!({"name": "Lid cable", "anchors": lid_cable(false), "cut_length": 62.2, "od": 4}));
    let id = made["route"].as_u64().unwrap();
    run(&mut s, "route.body", json!({"route": id, "name": "Lid cable body", "body_name": "Cable"}));
    // A 4 mm cable 62.2 mm long: π · 2² · 62.2 = 781.6 mm³, whatever shape it bends to.
    let tube = std::f64::consts::PI * 4.0 * 62.2;
    let (shut, at_shut) = cable_measure(&s);
    assert!((shut - tube).abs() < 0.01 * tube, "volume {shut} against {tube}");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let (open, at_open) = cable_measure(&s);
    assert!((open - tube).abs() < 0.01 * tube, "volume {open} against {tube} at 90°");
    // The lid's tie turned with the lid: so did the cable.
    assert!((at_open - at_shut).len() > 5.0, "{at_shut:?} → {at_open:?}");
    // Back where it was, the cable is where it was.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    let (_, again) = cable_measure(&s);
    assert!((again - at_shut).len() < 1e-6, "{at_shut:?} → {again:?}");
    // An edit of the route rebuilds the body: a longer cable has more volume.
    run(&mut s, "route.edit", json!({"route": id, "cut_length": 72.2}));
    let (longer, _) = cable_measure(&s);
    assert!((longer - std::f64::consts::PI * 4.0 * 72.2).abs() < 0.01 * tube, "volume {longer} after the edit");
    // Saved and opened again, the body is rebuilt the same.
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert!(reopened.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CableBody { route } if route == id)));
}

#[test]
fn a_cable_body_needs_a_diameter_and_reports_a_cable_too_short_to_reach() {
    let mut s = lid();
    let made = run(&mut s, "route.create", json!({"name": "Bare", "anchors": lid_cable(false)}));
    let id = made["route"].as_u64().unwrap();
    let e = s.execute("route.body", &json!({"route": id})).unwrap_err().to_string();
    assert!(e.contains("outside diameter"), "{e}");
    // Long enough at 120°, where the ties are closest, and too short with the lid shut.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 120}));
    run(&mut s, "route.edit", json!({"route": id, "od": 3, "lengths": [45]}));
    let body = run(&mut s, "route.body", json!({"route": id, "body_name": "Cable"}));
    let feature = s.doc.features.last().map(|f| f.id).unwrap();
    assert!(s.model.state().body("Cable").is_some(), "{body}");
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 0}));
    let error = s.model.result(feature).and_then(|r| r.error.as_ref().map(ToString::to_string)).unwrap_or_default();
    assert!(error.contains("too short") && error.contains("anchor 1 to anchor 2"), "{error}");
    // Measuring the body that was not built says why, not that the name is unknown (#30248).
    let measured = s.execute("inspect.measure", &json!({"bodies": ["Cable"]})).unwrap_err().to_string();
    assert!(measured.contains("body `Cable` is not built") && measured.contains("too short"), "{measured}");
    let unknown = s.execute("inspect.measure", &json!({"bodies": ["Nothing"]})).unwrap_err().to_string();
    assert!(unknown.contains("unknown body name"), "{unknown}");
    // Motion Interference does not call the samples where the cable fails to build clear.
    run(&mut s, "motion.study", json!({"name": "Close", "steps": 4, "keys": [{"joint": "Hinge", "points": [[0, 120], [4, 0]]}]}));
    let checked = run(&mut s, "motion.interference", json!({"study": "Close"}));
    assert_eq!(checked["clear"], json!(false), "{checked}");
    let unbuilt = &checked["unbuilt"][0];
    assert!(unbuilt["first_step"].as_f64().is_some_and(|k| k > 0.0), "{checked}");
    assert!(unbuilt["reason"].as_str().is_some_and(|r| r.contains("too short")), "{checked}");
    // Of the study's 5 samples, those where the cable was not built are not counted as checked.
    let failed: f64 = unbuilt["steps"].as_array().unwrap().iter().map(|r| r[1].as_f64().unwrap() - r[0].as_f64().unwrap() + 1.0).sum();
    assert!(failed >= 1.0, "{checked}");
    assert_eq!(checked["samples"].as_f64(), Some(5.0 - failed), "{checked}");
    // A check its work budget stops at the last sample, where the cable fails, counts the
    // samples it reached with the cable built, not the one it stopped at: the same as in full.
    assert_eq!(unbuilt["steps"].as_array().and_then(|r| r.last()).map(|r| r[1].clone()), Some(json!(4.0)), "{checked}");
    let p = json!({"study": "Close"});
    let mut cut = |budget| super::analysis::interference_within(&mut s, &p, budget, None);
    let (mut short, mut whole) = (1usize, 1usize << 40);
    assert!(cut(whole).is_ok_and(|r| r["truncated"] == false));
    while whole - short > 1 {
        let mid = short + (whole - short) / 2;
        if cut(mid).is_ok_and(|r| r["truncated"] == false) { whole = mid } else { short = mid }
    }
    let stopped = cut(short).unwrap();
    assert_eq!(stopped["truncated"], json!(true), "{stopped}");
    assert_eq!(stopped["checked_to"], json!(3.0), "{stopped}");
    assert_eq!(stopped["samples"], checked["samples"], "{stopped}");
}

#[test]
fn a_cable_body_without_lengths_rounds_its_corners_and_refuses_a_sharp_one() {
    let mut s = lid();
    // Along the base plate's top: 30 mm in X, then 30 mm in Y, round or sharp at the turn.
    let anchors = |round: bool| {
        json!([
            {"occurrence": "Base", "point": [-20, -50, -6]},
            {"occurrence": "Base", "point": [10, -50, -6], "round": round, "radius": 8},
            {"occurrence": "Base", "point": [10, -20, -6]}
        ])
    };
    let made = run(&mut s, "route.create", json!({"name": "Sharp", "anchors": anchors(false), "od": 3}));
    let refused = s.execute("route.body", &json!({"route": made["route"], "body_name": "Sharp"}));
    let error = match refused {
        Err(e) => e.to_string(),
        Ok(_) => s.doc.features.last().and_then(|f| s.model.result(f.id)).and_then(|r| r.error.as_ref().map(ToString::to_string)).unwrap_or_default(),
    };
    assert!(error.contains("anchor 2") && error.contains("without rounding"), "{error}");
    let made = run(&mut s, "route.create", json!({"name": "Round", "anchors": anchors(true), "od": 3}));
    run(&mut s, "route.body", json!({"route": made["route"], "body_name": "Cable"}));
    // Two 22 mm straights and an R8 quarter circle: 44 + 4π mm of a 3 mm tube.
    let length = 44.0 + 4.0 * std::f64::consts::PI;
    let tube = std::f64::consts::PI * 1.5 * 1.5 * length;
    let (volume, _) = cable_measure(&s);
    assert!((volume - tube).abs() < 1e-3 * tube, "volume {volume} against {tube}");
}

#[test]
fn motion_interference_checks_a_cable_where_each_pose_lays_it() {
    let mut s = lid();
    // A root box inside the lid plate at every step: found by default and when the root is named.
    run(&mut s, "solid.box", json!({"corner": [-2, 20, 11], "length": 4, "width": 4, "height": 2, "body_name": "Root box"}));
    run(&mut s, "motion.study", json!({"name": "Open", "steps": 6, "keys": [{"joint": "Hinge", "points": [[0, 0], [6, 90]]}]}));
    let found = run(&mut s, "motion.interference", json!({"study": "Open"}));
    let pairs: Vec<(String, String)> = found["collisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["a"].as_str().unwrap().to_string(), c["b"].as_str().unwrap().to_string()))
        .collect();
    assert!(pairs.iter().any(|(a, b)| a == "Root box" || b == "Root box"), "{found}");
    let named = run(&mut s, "motion.interference", json!({"study": "Open", "occurrences": ["root"], "against": ["Lid"]}));
    assert_eq!(named["collisions"].as_array().map(Vec::len), Some(1), "{named}");
    let root_box = s.doc.features.last().map(|f| f.id.to_string()).unwrap();
    run(&mut s, "timeline.delete", json!({"feature": root_box}));
    // The cable, against a block on the base that it reaches only as the lid opens.
    let made = run(&mut s, "route.create", json!({"name": "Lid cable", "anchors": lid_cable(false), "cut_length": 62.2, "od": 4}));
    run(&mut s, "route.body", json!({"route": made["route"], "body_name": "Cable"}));
    run(&mut s, "component.activate", json!({"component": "Base"}));
    // At 90° the lid's tie is at (0, -6, 30), the cable leaving it downwards: the block is just below.
    run(&mut s, "solid.box", json!({"corner": [-3, -8, 22], "length": 6, "width": 4, "height": 6, "body_name": "Block"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    // Held open where the cable meets the block: the study's first sample shuts the lid, and
    // the cable is read where that lays it, not where the design has it.
    run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 90}));
    let checked = run(&mut s, "motion.interference", json!({"study": "Open", "occurrences": ["root"], "against": ["Base"]}));
    let steps = &checked["collisions"][0]["steps"];
    assert!(!checked["clear"].as_bool().unwrap_or(true), "{checked}");
    // Where the lid is shut the cable lies low, clear of the block.
    assert_ne!(checked["collisions"][0]["first_step"], json!(0), "{steps}");
}

#[test]
fn a_cable_body_builds_through_bends_twice_its_radius_at_every_pose() {
    // The lid's tie turned back, 15 mm spare and a 4.3 mm cable: bends from 4.2 mm (shut) to
    // 11 mm, at most 2 radii. A spline's swept control net folded back on these, and a path of
    // short lines or nearly straight arcs was beyond the kernel; tangent arcs sweep at every pose.
    let mut s = lid();
    let made = run(&mut s, "route.create", json!({"name": "Lid cable", "anchors": lid_cable(true), "cut_length": 72.2, "od": 4.3}));
    run(&mut s, "route.body", json!({"route": made["route"], "body_name": "Cable"}));
    let feature = s.doc.features.last().map(|f| f.id).unwrap();
    // The tube's wall and ends: π · 4.3 · 72.2 + 2 · π · 2.15² = 1004.4 mm².
    let area = std::f64::consts::PI * 4.3 * 72.2 + 2.0 * std::f64::consts::PI * 2.15 * 2.15;
    for angle in (0..=120).step_by(10) {
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": angle}));
        let error = s.model.result(feature).and_then(|r| r.error.as_ref().map(ToString::to_string));
        assert!(error.is_none(), "{angle}°: {error:?}");
        let made = crate::kernel::measure(&s.model.state().body("Cable").unwrap().body).unwrap().area;
        assert!((made - area).abs() < 0.002 * area, "{angle}°: area {made} against {area}");
    }
}

#[test]
fn a_cable_body_builds_at_a_pose_between_poses_that_build() {
    // Two 10 mm boxes on a hinge about y, and a 40 mm cable of 4.3 mm between a point on each
    // (#30248). At 28° its tightest bend is 3.11 mm, between 3.22 mm at 26° and 3.00 mm at 30°,
    // all wider than the cable's 2.15 mm radius. The arcs fitted to its last stretch bent to
    // 2.10 mm and back (an S over one segment, ending along the anchor's direction), so the sweep
    // split the tube there and the join failed; at 26° and 30° it built.
    let mut s = Session::default();
    for name in ["Base", "Arm"] {
        run(&mut s, "solid.box", json!({"name": name, "body_name": name, "length": 10, "width": 10, "height": 10}));
    }
    run(&mut s, "component.create", json!({"name": "Fixed", "grounded": true, "activate": false}));
    run(&mut s, "component.create", json!({"name": "Moving", "grounded": false, "activate": false}));
    run(&mut s, "component.move_features", json!({"features": ["Base"], "component": "Fixed"}));
    run(&mut s, "component.move_features", json!({"features": ["Arm"], "component": "Moving"}));
    let frame = json!({"origin": [0, 0, 0], "z": [0, 1, 0], "x": [1, 0, 0]});
    run(
        &mut s,
        "joint.create",
        json!({"type": "revolute", "name": "Hinge", "limits": [[-180, 180]], "a": {"occurrence": "Fixed:1", "frame": frame}, "b": {"occurrence": "Moving:1", "frame": frame}}),
    );
    let anchors = json!([
        {"occurrence": "Moving:1", "point": [0, 7, -22.4], "direction": [0, -1, 0]},
        {"occurrence": "Fixed:1", "point": [13, 1.5, -22.4], "direction": [-1, 0, 0]}
    ]);
    run(&mut s, "route.create", json!({"name": "Lead", "od": 4.3, "cut_length": 40, "anchors": anchors}));
    run(&mut s, "route.body", json!({"route": "Lead", "body_name": "Cable", "name": "Cable"}));
    let feature = s.doc.features.last().map(|f| f.id).unwrap();
    // A tube bent no tighter than its radius: π · 2.15² · 40 = 580.88 mm³.
    let volume = std::f64::consts::PI * 2.15 * 2.15 * 40.0;
    for angle in [26, 28, 30] {
        run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": angle}));
        let error = s.model.result(feature).and_then(|r| r.error.as_ref().map(ToString::to_string));
        assert!(error.is_none(), "{angle}°: {error:?}");
        let made = crate::kernel::measure(&s.model.state().body("Cable").unwrap().body).unwrap().volume;
        assert!((made - volume).abs() < 1e-3 * volume, "{angle}°: volume {made} against {volume}");
    }
}

/// #30145 review: `model_threads` exports a scratch copy of the design, and a scratch copy drops
/// the frame a previewed study shows for an ordinary joint (`Session::drag_preview`); the copy is
/// given that frame's moves, so the file with `model_threads` is the plain export's, with the lid
/// turned. Once a step is applied at rest the file differs, so the turned lid is really in it.
#[test]
fn an_export_with_model_threads_writes_a_previewed_joints_placement() {
    let mut s = hinged_plates(0.0);
    run(&mut s, "motion.study", json!({"name": "Turn", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
    let r = run(&mut s, "motion.play", json!({"study": "Turn", "step": 10, "preview": true}));
    assert_eq!(r["moved"], true, "{r}");
    assert!(!s.drag_moves().is_empty(), "the preview shows its turn as a frame of moves");
    let dir = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-motion-threads-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The triangles: the 80-byte header of an STL differs between any two exports.
    let stl = |s: &mut Session, file: &str, threads: bool| {
        let path = dir.join(file);
        let mut p = json!({"path": path.to_string_lossy()});
        if threads && let Some(m) = p.as_object_mut() {
            m.insert("model_threads".into(), json!("all"));
        }
        let reply = run(s, "file.export", p);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{file}: {e}"));
        (bytes.get(80..).unwrap_or_default().to_vec(), reply)
    };
    let (plain, _) = stl(&mut s, "plain.stl", false);
    let (threaded, reply) = stl(&mut s, "threaded.stl", true);
    assert_eq!(reply["modelled_threads"], json!(0), "{reply}");
    assert!(plain == threaded, "the file with model_threads shows the previewed turn");
    run(&mut s, "motion.play", json!({"study": "Turn", "step": 0}));
    let (rest, _) = stl(&mut s, "rest.stl", true);
    assert!(rest != threaded, "the preview's turn changes the file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #26898: of two exploded views that move the same way, `explode.list` reports the one shown,
/// and deleting it leaves no view reported (its placements stay shown, #30315), not its twin.
#[test]
fn the_view_shown_is_the_one_picked_among_twins() {
    let mut s = rail();
    let moves = json!([{"occurrence": "B", "translate": [0, 0, 40]}]);
    let first = run(&mut s, "explode.create", json!({"name": "Twin1", "moves": moves}))["view"].clone();
    let second = run(&mut s, "explode.create", json!({"name": "Twin2", "moves": moves}))["view"].clone();
    run(&mut s, "explode.show", json!({"view": "Twin2"}));
    assert_eq!(run(&mut s, "explode.list", json!({}))["shown"], second);
    run(&mut s, "explode.show", json!({"view": "Twin1"}));
    assert_eq!(run(&mut s, "explode.list", json!({}))["shown"], first);
    run(&mut s, "explode.show", json!({"view": "Twin2"}));
    run(&mut s, "explode.delete", json!({"view": "Twin2"}));
    assert!(run(&mut s, "explode.list", json!({}))["shown"].is_null(), "not the twin");
    assert!(!s.exploded.is_empty(), "the placements stay shown");
}

/// A part of a sub-assembly placed twice is in the export once for each placement, and each
/// follows its own sub-assembly.
#[test]
fn motion_export_lists_each_placement_of_a_shared_part() {
    let mut s = rail();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sub = occ(&s, "Sub");
    run(&mut s, "occurrence.copy", json!({"occurrence": sub, "translate": [0, 40, 0]}));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 10], [2, 12]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 2}));
    for sample in e["samples"].as_array().unwrap() {
        let rows: Vec<(&str, f64)> = sample["positions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["occurrence"].as_str().unwrap(), p["pose"]["origin"][1].as_f64().unwrap().round()))
            .filter(|(n, _)| n.contains("Part") || n.contains("Sub"))
            .collect();
        assert_eq!(rows, [("Sub:1", 0.0), ("Part:1", 0.0), ("Sub:2", 40.0), ("Sub:2/Part:1", 40.0)]);
    }
}

/// Sub-assemblies placed twice inside each other give many placements from few occurrences: at
/// the cap on rows the export stops adding placements and says so.
#[test]
fn motion_export_stops_adding_placements_at_its_row_cap() {
    let mut s = rail();
    for level in 0..8 {
        run(&mut s, "component.create", json!({"name": format!("L{level}")}));
    }
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    for level in (0..8).rev() {
        let parent = (level > 0).then(|| s.doc.find_component(&format!("L{}", level - 1)).unwrap());
        run(&mut s, "component.activate", json!({"component": parent.unwrap_or(0)}));
        let o = occ(&s, &format!("L{level}"));
        run(&mut s, "occurrence.copy", json!({"occurrence": o, "translate": [0, 10, 0]}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 10], [2, 12]]}]}));
    // 100 samples leave room for 20 rows in each.
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 100}));
    assert_eq!(e["samples"].as_array().unwrap().len(), 100);
    assert_eq!(e["samples"][99]["positions"].as_array().unwrap().len(), 20);
    assert!(e["warnings"][0].as_str().is_some_and(|w| w.contains("too many placements")), "{e}");
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 2}));
    assert!(e.get("warnings").is_none(), "{e}");
    let leaves = e["samples"][0]["positions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["occurrence"].as_str().is_some_and(|n| n.rsplit('/').next().unwrap().starts_with("L7:")))
        .count();
    assert_eq!(leaves, 256);
}

/// The rows of the occurrences alone can pass the cap: all of them are written, and only the
/// further placements of a repeated part are left out.
#[test]
fn motion_export_writes_every_occurrence_past_its_row_cap() {
    let mut s = rail();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    run(&mut s, "component.create", json!({"name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sub = occ(&s, "Sub");
    run(&mut s, "occurrence.copy", json!({"occurrence": sub, "translate": [0, 40, 0]}));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 10], [2, 12]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 500}));
    assert!(500 * s.doc.occurrences.len() > 2_000);
    assert_eq!(e["samples"][499]["positions"].as_array().unwrap().len(), s.doc.occurrences.len(), "{e}");
    assert!(e["warnings"][0].as_str().is_some_and(|w| w.contains("too many placements")), "{e}");
}

/// A joint inside a sub-assembly placed twice moves both placements, and each row of the shared
/// part follows its own sub-assembly at every sample.
#[test]
fn motion_export_moves_a_shared_part_with_each_sub_assembly() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Sub"}));
    for (name, x) in [("Base", 0), ("Slide", 20)] {
        let sub = s.doc.find_component("Sub").unwrap();
        run(&mut s, "component.activate", json!({"component": sub}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
    }
    let base = occ(&s, "Base");
    run(&mut s, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
    run(&mut s, "joint.create", json!({"type": "slider", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}, "name": "Rail"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let sub = occ(&s, "Sub");
    run(&mut s, "occurrence.copy", json!({"occurrence": sub, "translate": [0, 40, 0]}));
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 0], [2, 7]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 3}));
    let mut seen = Vec::new();
    for sample in e["samples"].as_array().unwrap() {
        let at = |name: &str| {
            let row = sample["positions"].as_array().unwrap().iter().find(|p| p["occurrence"] == name).unwrap_or_else(|| panic!("{name}: {sample}"));
            [row["pose"]["origin"][0].as_f64().unwrap(), row["pose"]["origin"][1].as_f64().unwrap()]
        };
        let (first, second) = (at("Slide:1"), at("Sub:2/Slide:1"));
        assert!((second[0] - first[0]).abs() < 1e-9 && (second[1] - first[1] - 40.0).abs() < 1e-9, "{first:?} {second:?}");
        seen.push(first[0]);
    }
    assert!((seen[2] - seen[0]).abs() > 6.0, "the part moves: {seen:?}");
}

/// A design file can nest more levels than the placement walk goes down: the export still has
/// a row for each occurrence, and warns only where a repeated sub-assembly is then short of rows.
#[test]
fn motion_export_writes_an_assembly_deeper_than_the_placement_walk() {
    let mut s = rail();
    let mut levels = Vec::new();
    for level in 0..70 {
        run(&mut s, "component.activate", json!({"component": "root"}));
        levels.push(run(&mut s, "component.create", json!({"name": format!("D{level}")}))["component"].as_u64().unwrap());
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    // A lone part placed twice: both placements are occurrences, so no row is missing.
    let lone = occ(&s, "A");
    run(&mut s, "occurrence.copy", json!({"occurrence": lone, "translate": [0, 80, 0]}));
    // The commands refuse to nest this deep, so the nesting is made as a file would hold it.
    for pair in levels.windows(2) {
        s.doc_mut().occurrences.iter_mut().filter(|o| o.component == pair[1]).for_each(|o| o.parent = pair[0]);
    }
    assert!(!s.doc.placements_complete());
    run(&mut s, "motion.study", json!({"name": "Push", "steps": 2, "keys": [{"joint": "Rail", "points": [[0, 10], [2, 12]]}]}));
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 2}));
    assert_eq!(e["samples"][0]["positions"].as_array().unwrap().len(), s.doc.occurrences.len(), "{e}");
    assert!(e.get("warnings").is_none(), "{e}");
    run(&mut s, "component.create", json!({"name": "Rep"}));
    run(&mut s, "component.create", json!({"name": "Inner"}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let outer = occ(&s, "Rep");
    run(&mut s, "occurrence.copy", json!({"occurrence": outer, "translate": [0, 10, 0]}));
    let e = run(&mut s, "motion.export", json!({"study": "Push", "samples": 2}));
    assert_eq!(e["samples"][0]["positions"].as_array().unwrap().len(), s.doc.occurrences.len(), "{e}");
    assert!(e["warnings"][0].as_str().is_some_and(|w| w.contains("too many placements")), "{e}");
}

/// #32658: a corner whose radius is less than half the cable's outside diameter cannot be bent
/// without folding the cable's inner side, and Route Check says so on that turn. Half the 8 mm
/// cable's diameter is 4: a 1 mm corner folds, a 4 mm or 6 mm one does not, and a route with no
/// diameter is never flagged.
#[test]
fn route_check_flags_a_corner_tighter_than_half_the_cable() {
    let folds = |radius: f64, od: Option<f64>| {
        let mut s = Session::default();
        for (name, corner, grounded) in [("A", [0.0, 0.0, 0.0], true), ("B", [60.0, 0.0, 0.0], true), ("C", [60.0, 60.0, 0.0], false)] {
            s.execute("component.create", &json!({"name": name, "grounded": grounded})).unwrap();
            s.execute("solid.box", &json!({"corner": corner, "length": 10, "width": 10, "height": 10})).unwrap();
            s.execute("component.activate", &json!({"component": 0})).unwrap();
        }
        s.execute(
            "joint.create",
            &json!({"type": "slider", "a": {"occurrence": "A:1", "point": [5, 5, 10], "z": [0, 0, 1]}, "b": {"occurrence": "C:1", "point": [65, 65, 10], "z": [0, 0, 1]}, "name": "S", "flip": true}),
        )
        .unwrap();
        let mut route = json!({"anchors": [
            {"occurrence": "A:1", "point": [5, 5, 10]},
            {"occurrence": "B:1", "point": [65, 5, 10], "radius": radius, "round": true},
            {"occurrence": "C:1", "point": [65, 65, 10]}
        ]});
        if let Some(od) = od {
            route["od"] = json!(od);
        }
        s.execute("route.create", &route).unwrap();
        let r = s.execute("route.check", &json!({"route": "Route1", "joint": "S", "from": 0, "to": 1, "samples": 2})).unwrap();
        let turn = &r["turns"][0];
        assert_eq!(turn["anchor"], 1, "{r}");
        turn["folds"].as_bool().unwrap_or(false)
    };
    assert!(folds(1.0, Some(8.0)));
    // Anchors in line on a diagonal: the turn is rounding noise, not a bend.
    let mut s = Session::default();
    for (name, corner, grounded) in [("A", [0.0, 0.0, 0.0], true), ("C", [40.0, 40.0, 0.0], false)] {
        s.execute("component.create", &json!({"name": name, "grounded": grounded})).unwrap();
        s.execute("solid.box", &json!({"corner": corner, "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
    }
    s.execute("joint.create", &json!({"type": "slider", "a": {"occurrence": "A:1", "point": [0, 0, 10], "z": [0, 0, 1]}, "b": {"occurrence": "C:1", "point": [40, 40, 10], "z": [0, 0, 1]}, "name": "S", "flip": true})).unwrap();
    s.execute("route.create", &json!({"anchors": [
        {"occurrence": "A:1", "point": [0, 0, 10]}, {"occurrence": "A:1", "point": [1, 1, 10], "radius": 1}, {"occurrence": "A:1", "point": [2, 2, 10]}
    ], "od": 8})).unwrap();
    let r = s.execute("route.check", &json!({"route": "Route1", "joint": "S", "from": 0, "to": 1, "samples": 2})).unwrap();
    assert!(r["turns"][0]["folds"].is_null(), "a straight run does not fold: {r}");

    // The issue's route, checked by its anchors with `od` alone: the corner folds in `turns`, and
    // `rounded` does not call it a fit.
    let mut s = Session::default();
    for (name, corner, grounded) in [("A", [0.0, 0.0, 0.0], true), ("B", [60.0, 0.0, 0.0], true), ("C", [60.0, 60.0, 0.0], false)] {
        s.execute("component.create", &json!({"name": name, "grounded": grounded})).unwrap();
        s.execute("solid.box", &json!({"corner": corner, "length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
    }
    s.execute("joint.create", &json!({"type": "slider", "a": {"occurrence": "A:1", "point": [5, 5, 10], "z": [0, 0, 1]}, "b": {"occurrence": "C:1", "point": [65, 65, 10], "z": [0, 0, 1]}, "name": "S", "flip": true})).unwrap();
    let anchors = json!([
        {"occurrence": "A:1", "point": [5, 5, 10]},
        {"occurrence": "B:1", "point": [65, 5, 10], "radius": 1, "round": true},
        {"occurrence": "C:1", "point": [65, 65, 10]}
    ]);
    let r = s.execute("route.check", &json!({"anchors": anchors, "od": 8, "joint": "S", "from": 0, "to": 1, "samples": 2})).unwrap();
    assert_eq!(r["turns"][0]["folds"], true, "{r}");
    let samples = r["rounded"]["samples"].as_array().unwrap();
    assert_eq!(samples.len(), 2, "{r}");
    for sample in samples {
        assert_eq!(sample["result"], "folds", "{r}");
        assert_eq!(
            (sample["corner"].as_u64(), sample["radius_mm"].as_f64(), sample["min_radius_mm"].as_f64()),
            (Some(1), Some(1.0), Some(4.0)),
            "{r}"
        );
    }
    assert!(r["rounded"]["length"].is_null(), "no pose fits, so no length: {r}");
    // A 4 mm corner (exactly half) bends without folding: it fits.
    let anchors = json!([
        {"occurrence": "A:1", "point": [5, 5, 10]},
        {"occurrence": "B:1", "point": [65, 5, 10], "radius": 4, "round": true},
        {"occurrence": "C:1", "point": [65, 65, 10]}
    ]);
    let r = s.execute("route.check", &json!({"anchors": anchors, "od": 8, "joint": "S", "from": 0, "to": 1, "samples": 2})).unwrap();
    assert!(r["rounded"]["samples"].as_array().unwrap().iter().all(|x| x["result"] == "fits"), "{r}");
    assert!(!folds(4.0, Some(8.0)));
    assert!(!folds(6.0, Some(8.0)));
    assert!(!folds(1.0, None));
}

/// Showing an exploded view and leaving it keeps the moves not captured yet: they are the
/// user's work, not the view's. A view that would move such a part is refused.
#[test]
fn explode_show_keeps_moves_not_captured() {
    let mut s = rail();
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let (b, c) = (occ(&s, "B"), occ(&s, "C"));
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.create", json!({"name": "Lift C", "moves": [{"occurrence": "C", "translate": [0, 0, 20]}]}));
    run(&mut s, "occurrence.move", json!({"occurrence": c, "translate": [0, 7, 0], "capture": false}));
    let moved = s.pending_moves[&c];
    for _ in 0..2 {
        // A view of another part is shown beside the move, and leaving it leaves the move.
        run(&mut s, "explode.show", json!({"view": "Apart"}));
        assert_eq!(s.pending_moves.get(&c), Some(&moved));
        assert!(s.pending_moves.contains_key(&b) && s.moved_uncaptured());
        run(&mut s, "explode.show", json!({"view": "none"}));
        assert_eq!(s.pending_moves.iter().collect::<Vec<_>>(), vec![(&c, &moved)]);
    }
    let e = s.execute("explode.show", &json!({"view": "Lift C"})).unwrap_err().to_string();
    assert!(e.contains("C:1 moved and not captured yet"), "{e}");
    assert_eq!(s.pending_moves.get(&c), Some(&moved));
    run(&mut s, "component.capture_position", json!({}));
    run(&mut s, "explode.show", json!({"view": "Lift C"}));
    run(&mut s, "explode.show", json!({}));
    assert!(s.pending_moves.is_empty() && !s.moved_uncaptured());
}

/// What a view put there is told by the view, not by its numbers: a move by the same
/// translation a saved view gives is still the user's. Undo keeps telling the two apart.
#[test]
fn explode_show_keeps_a_move_equal_to_a_saved_views() {
    let mut s = rail();
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let c = occ(&s, "C");
    run(&mut s, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "B", "translate": [0, 0, 50]}]}));
    run(&mut s, "explode.create", json!({"name": "Lift C", "moves": [{"occurrence": "C", "translate": [0, 0, 20]}]}));
    run(&mut s, "occurrence.move", json!({"occurrence": c, "translate": [0, 0, 20], "capture": false}));
    let moved = s.pending_moves.clone();
    run(&mut s, "explode.show", json!({"view": "none"}));
    assert_eq!(s.pending_moves, moved);
    let e = s.execute("explode.show", &json!({"view": "Lift C"})).unwrap_err().to_string();
    assert!(e.contains("C:1 moved and not captured yet"), "{e}");
    assert_eq!(s.pending_moves, moved);
    // Undo to a shown view with the move beside it: hiding the view leaves the move alone.
    run(&mut s, "explode.show", json!({"view": "Apart"}));
    let both = s.pending_moves.clone();
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [90, 0, 0]}));
    run(&mut s, "explode.show", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.pending_moves, both);
    let save = s.execute("file.save_as", &json!({"path": std::env::temp_dir().join("sc-explode-own.sc").to_string_lossy()})).unwrap_err().to_string();
    assert!(save.contains("C:1 moved") && !save.contains("B:1"), "{save}");
    run(&mut s, "explode.show", json!({}));
    assert_eq!(s.pending_moves, moved);
}

/// #26898: a view is still reported as shown beside a move not captured yet (#32484), and Undo
/// reports the view whose placements it brings back.
#[test]
fn the_view_shown_is_reported_beside_a_move_and_after_undo() {
    let mut s = rail();
    run(&mut s, "component.create", json!({"name": "C"}));
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    let c = occ(&s, "C");
    let mut view = |name: &str, z: i32| {
        run(&mut s, "explode.create", json!({"name": name, "moves": [{"occurrence": "B", "translate": [0, 0, z]}]}))["view"].clone()
    };
    let (low, _high) = (view("Low", 20), view("High", 50));
    run(&mut s, "occurrence.move", json!({"occurrence": c, "translate": [0, 7, 0], "capture": false}));
    run(&mut s, "explode.show", json!({"view": "Low"}));
    assert!(s.moved_uncaptured(), "the user's move stays beside the view");
    assert_eq!(run(&mut s, "explode.list", json!({}))["shown"], low);
    run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [90, 0, 0]}));
    for view in ["High", "none"] {
        run(&mut s, "explode.show", json!({"view": view}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "explode.list", json!({}))["shown"], low, "after {view} and Undo");
        run(&mut s, "edit.redo", json!({}));
    }
}
