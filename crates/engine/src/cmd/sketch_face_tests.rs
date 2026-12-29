use crate::Session;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}
fn top_pick(s: &Session, body: &str) -> Value {
    let world = s.world_state().unwrap();
    let body = world.body(body).unwrap();
    let face = body
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .filter(|face| face.plane_normal.is_some_and(|normal| normal.dot(Vec3::Z) > 0.999))
        .max_by(|a, b| a.centroid.z.total_cmp(&b.centroid.z))
        .unwrap();
    json!({"body":body.name,"index":face.index,"face":[face.centroid.x,face.centroid.y,face.centroid.z]})
}
fn draw(s: &mut Session) {
    run(s, "sketch.rectangle.two_point", json!({"p0":[1,1],"p1":[3,3]}));
    run(s, "sketch.dimension", json!({"entities":["l1"],"value":2}));
    run(s, "sketch.finish", json!({}));
}
#[test]
fn exact_selected_base_follows_height_and_never_retargets_control() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":30,"body_name":"Control","name":"ControlFeature"}));
    let pick = top_pick(&s, "Base");
    let sketch = run(&mut s, "sketch.create", json!({"name":"Attached","plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    draw(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch":sketch,"distance":2,"operation":"new","body_name":"Badge"}));
    let height = s.doc.find_feature("BaseFeature").unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"20 mm"}));
    assert!((s.model.state().sketch(sketch).unwrap().plane.origin.z - 20.).abs() < 1e-6);
    assert!((s.world_state().unwrap().body("Badge").unwrap().mesh().bounds().max.z - 22.).abs() < 1e-6);
    run(&mut s, "timeline.delete", json!({"features":["BaseFeature"]}));
    assert!(s.model.result(sketch).unwrap().error.is_some());
    assert!(s.model.state().body("Badge").is_none());
    assert!((s.world_state().unwrap().body("Control").unwrap().mesh().bounds().max.z - 30.).abs() < 1e-6);
    let before = s.doc.to_json();
    let reopened = Session::new(solidcraft_doc::Document::from_json(&before).unwrap());
    assert!(reopened.model.result(sketch).unwrap().error.is_some());
}
#[test]
fn explicit_rebind_preserves_geometry_dimensions_context_and_one_undo() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":30,"body_name":"Control"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    draw(&mut s);
    run(&mut s, "timeline.delete", json!({"features":["BaseFeature"]}));
    let geometry = s.doc.sketch(id).unwrap().clone();
    let before = s.doc.to_json();
    let context = (s.active_component, s.active_occurrence_path.clone(), s.active_sketch);
    let pick = top_pick(&s, "Control");
    let commands = vec![("sketch.redefine".into(), json!({"sketch":id,"plane":pick}))];
    let preview = s.preview_visible_world(&commands).unwrap();
    assert_eq!(s.doc.to_json(), before);
    assert!(preview.after.sketch(id).is_some());
    run(&mut s, "sketch.redefine", commands[0].1.clone());
    assert_eq!(s.doc.sketch(id).unwrap(), &geometry);
    assert_eq!((s.active_component, s.active_occurrence_path.clone(), s.active_sketch), context);
    assert!((s.model.state().sketch(id).unwrap().plane.origin.z - 30.).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.result(id).unwrap().error.is_some());
    run(&mut s, "edit.redo", json!({}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!((reopened.model.state().sketch(id).unwrap().plane.origin.z - 30.).abs() < 1e-6);
}
#[test]
fn unsupported_face_has_explicit_fixed_alternative_and_no_live_projection() {
    let mut s = Session::default();
    // A wedge's face: a wedge reports no roles for its faces (Traced::unnamed), so its flat
    // faces have no construction certificate and no exact history name to attach by.
    run(
        &mut s,
        "solid.wedge",
        json!({"corner":[0,0,0],"length":30,"width":20,"height":20,"top_x_min":0,"top_x_max":30,"top_z_min":0,"top_z_max":0,"body_name":"Ramp"}),
    );
    let mut pick = {
        let world = s.world_state().unwrap();
        let body = world.body("Ramp").unwrap();
        let face = body.body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some()).unwrap();
        json!({"body":"Ramp","index":face.index,"face":[face.centroid.x,face.centroid.y,face.centroid.z]})
    };
    let before = s.doc.to_json();
    let error = s.execute("sketch.create", &json!({"plane":pick})).unwrap_err();
    assert!(error.to_string().contains("fixed"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    pick["fixed"] = json!(true);
    let id = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    assert!(matches!(s.doc.feature(id).unwrap().kind, solidcraft_doc::FeatureKind::Sketch { plane: solidcraft_doc::PlaneRef::Custom { .. }, .. }));
    assert!(s.doc.sketch(id).unwrap().links.is_empty());
}
#[test]
fn malformed_exact_face_and_path_leave_every_session_field_unchanged() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let pick = top_pick(&s, "Base");
    for invalid in [
        json!({"body":"Missing","index":pick["index"],"face":pick["face"]}),
        json!({"body":"Base","index":-1,"face":pick["face"]}),
        json!({"body":"Base","index":pick["index"],"face":pick["face"],"path":[999]}),
        json!({"body":"Base","face":pick["face"]}),
    ] {
        let before = s.doc.to_json();
        let pending = s.pending_moves.clone();
        let context = (s.active_component, s.active_occurrence_path.clone(), s.active_sketch);
        assert!(s.execute("sketch.create", &json!({"plane":invalid})).is_err());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.pending_moves, pending);
        assert_eq!((s.active_component, s.active_occurrence_path.clone(), s.active_sketch), context);
    }
}

#[test]
fn default_certified_borders_follow_width_and_height_with_stable_entities() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":8,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    assert!(s.doc.sketch(id).unwrap().links.iter().any(|link| link.auto_face));
    let old_ids: Vec<_> = s.doc.sketch(id).unwrap().curves.iter().map(|curve| curve.id.clone()).collect();
    run(&mut s, "sketch.finish", json!({}));
    let dimensions = s.doc.find_feature("BaseFeature").unwrap().param_names.clone();
    run(&mut s, "parameters.change", json!({"name":dimensions[0],"expression":"20 mm"}));
    run(&mut s, "parameters.change", json!({"name":dimensions[2],"expression":"15 mm"}));
    let resolved = s.model.state();
    let sketch = resolved.sketch(id).unwrap();
    assert!((sketch.plane.origin.z - 15.).abs() < 1e-6);
    assert!(sketch.sketch.links.iter().all(|link| !link.lost));
    assert_eq!(sketch.sketch.curves.iter().map(|curve| curve.id.clone()).collect::<Vec<_>>(), old_ids);
    let max_x = sketch.sketch.points.iter().map(|point| point.pos.x).fold(f64::NEG_INFINITY, f64::max);
    let min_x = sketch.sketch.points.iter().map(|point| point.pos.x).fold(f64::INFINITY, f64::min);
    let max_y = sketch.sketch.points.iter().map(|point| point.pos.y).fold(f64::NEG_INFINITY, f64::max);
    let min_y = sketch.sketch.points.iter().map(|point| point.pos.y).fold(f64::INFINITY, f64::min);
    assert!(((max_x - min_x) * (max_y - min_y) - 160.).abs() < 1e-5);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.state().sketch(id).unwrap().sketch.links.iter().all(|link| !link.lost));
}

#[test]
fn nested_offset_retains_exact_attachment_during_height_change() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"offset":"3 mm","project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let height = s.doc.find_feature("BaseFeature").unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"20 mm"}));
    assert!((s.model.state().sketch(id).unwrap().plane.origin.z - 23.).abs() < 1e-6);
}

#[test]
fn exact_nested_source_and_cross_owner_pending_paths_capture_only_involved_positions() {
    let mut s = Session::default();
    let parent = run(&mut s, "component.create", json!({"name":"Parent","parent":0}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":parent["occurrence"],"translate":[40,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":parent["component"],"occurrence":second,"path":[second]}));
    let child = run(&mut s, "component.create", json!({"name":"Child"}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let child_occ = child["occurrence"].as_u64().unwrap();
    run(&mut s, "occurrence.move", json!({"occurrence":second,"translate":[10,0,0],"capture":false}));
    run(&mut s, "occurrence.move", json!({"occurrence":child_occ,"translate":[0,20,0],"capture":false}));
    let unrelated = run(&mut s, "component.create", json!({"name":"Unrelated","parent":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":unrelated["occurrence"],"translate":[300,0,0],"capture":false}));
    let author = run(&mut s, "component.create", json!({"name":"Author","parent":0}));
    run(&mut s, "occurrence.move", json!({"occurrence":author["occurrence"],"translate":[100,0,0],"angle":"90 deg","capture":false}));
    let world = s.world_state().unwrap();
    let key = s
        .placed_document()
        .body_frames_with_source(&s.model.state())
        .into_iter()
        .find(|(_, source, _, path, _)| source == "Base" && *path == vec![second, child_occ])
        .unwrap()
        .0;
    assert!(world.body(&key).is_some());
    let mut pick = top_pick(&s, &key);
    pick["path"] = json!([second, child_occ]);
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not sketch") };
    let anchor = super::anchor(plane).unwrap();
    assert_eq!(anchor.path, vec![second, child_occ]);
    assert_eq!(anchor.author_path, vec![author["occurrence"].as_u64().unwrap()]);
    assert_eq!(s.pending_moves.len(), 1);
    assert!(s.pending_moves.contains_key(&unrelated["occurrence"].as_u64().unwrap()));
    let saved = s.doc.to_json();
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
    run(&mut s, "edit.redo", json!({}));
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(reopened.model.result(id).unwrap().error.is_none());
    run(&mut reopened, "component.activate", json!({"component":0}));
    let original = reopened.doc.to_json();
    let undo = reopened.undo.len();
    let dirty = reopened.is_dirty();
    run(&mut reopened, "sketch.edit", json!({"sketch":id}));
    assert_eq!(reopened.doc.to_json(), original);
    assert_eq!(reopened.undo.len(), undo);
    assert_eq!(reopened.is_dirty(), dirty);
    assert_eq!(reopened.active_component, author["component"].as_u64().unwrap());
    assert_eq!(reopened.active_occurrence_path, Some(vec![author["occurrence"].as_u64().unwrap()]));
}

#[test]
fn fixed_rebind_freezes_current_resized_borders_and_only_detaches_auto_links() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":8,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.project", json!({"refs":[{"origin":true}]}));
    run(&mut s, "sketch.finish", json!({}));
    let length = s.doc.find_feature("BaseFeature").unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":length,"expression":"20 mm"}));
    let visible = s.model.state().sketch(id).unwrap().sketch.clone();
    let auto: Vec<_> = visible.links.iter().filter(|link| link.auto_face).map(|link| link.id.clone()).collect();
    let manual: Vec<_> = visible.links.iter().filter(|link| !link.auto_face).map(|link| link.id.clone()).collect();
    let before = s.doc.to_json();
    let mut pick = top_pick(&s, "Base");
    pick["fixed"] = json!(true);
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":pick}));
    let fixed = s.doc.sketch(id).unwrap();
    assert!(auto.iter().all(|id| fixed.link(id).is_none()));
    assert!(manual.iter().all(|id| fixed.link(id).is_some()));
    assert_eq!(
        fixed.curves.iter().map(|curve| curve.id.clone()).collect::<Vec<_>>(),
        visible.curves.iter().map(|curve| curve.id.clone()).collect::<Vec<_>>()
    );
    assert_eq!(fixed.points.iter().map(|point| point.pos).collect::<Vec<_>>(), visible.points.iter().map(|point| point.pos).collect::<Vec<_>>());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.result(id).unwrap().error.is_none());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn strict_anchor_timeline_copy_remaps_producer_and_refuses_external_translation_atomically() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"name":"Attached","plane":pick}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.copy", json!({"features":["Attached"]}));
    let before = s.doc.to_json();
    let pending = s.pending_moves.clone();
    let error = s.execute("timeline.paste", &json!({"translate":[30,0,0]})).unwrap_err();
    assert!(error.to_string().contains("external exact face"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.pending_moves, pending);
    run(&mut s, "timeline.copy", json!({"features":["BaseFeature","Attached"]}));
    let pasted = run(&mut s, "timeline.paste", json!({"translate":[30,0,0]}));
    assert!(pasted["errors"].as_array().unwrap().is_empty(), "{pasted}");
    let new_id = pasted["pasted"][1]["id"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(new_id).unwrap().kind else { panic!("not sketch") };
    let anchor = super::anchor(plane).unwrap();
    assert_ne!(anchor.target.origin_feature, s.doc.find_feature("BaseFeature").unwrap().id);
    assert_ne!(anchor.target.body, "Base");
    assert!(s.model.state().sketch(new_id).unwrap().sketch.links.iter().all(|link| !link.lost));
    assert!(s.model.state().sketch(id).unwrap().sketch.links.iter().all(|link| !link.lost));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.result(new_id).unwrap().error.is_none());
}

#[test]
fn strict_anchor_deep_clone_is_independent_and_rename_preserves_certified_projection() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":0}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"name":"Attached","plane":pick}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let height = s.doc.find_feature("BaseFeature").unwrap().param_names[2].clone();
    let pasted = run(&mut s, "component.paste_new", json!({"component":part["component"],"translate":[30,0,0]}));
    let owner = pasted["component"].as_u64().unwrap();
    let new_feature = s
        .doc
        .features
        .iter()
        .find(|feature| feature.component == owner && matches!(feature.kind, solidcraft_doc::FeatureKind::Sketch { .. }))
        .unwrap();
    let new_id = new_feature.id;
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &new_feature.kind else { panic!("not sketch") };
    let anchor = super::anchor(plane).unwrap();
    let body = anchor.target.body.clone();
    assert_eq!(anchor.component, owner);
    run(&mut s, "parameters.change", json!({"name":height,"expression":"20 mm"}));
    assert!((s.model.state().sketch(id).unwrap().plane.origin.z - 20.).abs() < 1e-6);
    assert!((s.model.state().sketch(new_id).unwrap().plane.origin.z - 10.).abs() < 1e-6);
    run(&mut s, "body.rename", json!({"body":body,"name":"Independent"}));
    assert!(s.model.result(new_id).unwrap().error.is_none());
    assert!(s.model.state().sketch(new_id).unwrap().sketch.links.iter().all(|link| !link.lost));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.result(new_id).unwrap().error.is_none());
}

#[test]
fn legacy_or_fixed_rebind_needs_explicit_author_path_for_repeated_owner() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":0}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    let mut pick = top_pick(&s, "Base");
    pick["fixed"] = json!(true);
    let id = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let second = run(&mut s, "occurrence.copy", json!({"occurrence":part["occurrence"],"translate":[20,0,0]}))["occurrence"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component":0}));
    let pick = top_pick(&s, "Base");
    let before = s.doc.to_json();
    let error = s.execute("sketch.redefine", &json!({"sketch":id,"plane":pick})).unwrap_err();
    assert!(error.to_string().contains("ambiguous"), "{error}");
    assert_eq!(s.doc.to_json(), before);
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":pick,"author_path":[second]}));
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not sketch") };
    assert_eq!(super::anchor(plane).unwrap().author_path, vec![second]);
    assert_eq!(s.active_component, 0);
}

#[test]
fn replacement_producer_with_same_body_name_cannot_heal_lost_anchor() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"Original"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "timeline.suppress", json!({"feature":"Original","suppressed":true}));
    run(&mut s, "timeline.rollback", json!({"position":1}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":30,"body_name":"Base","name":"Replacement"}));
    run(&mut s, "timeline.rollback", json!({}));
    assert!(s.model.state().body("Base").is_some());
    assert!(s.model.result(id).unwrap().error.is_some());
    let before = s.doc.to_json();
    let pick = top_pick(&s, "Base");
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":pick}));
    assert!((s.model.state().sketch(id).unwrap().plane.origin.z - 30.).abs() < 1e-6);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
    assert!(s.model.result(id).unwrap().error.is_some());
}

#[test]
fn freezing_rebuilt_arc_borders_keeps_authored_dimension_entity_indices() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"turn","expression":"270 deg","unit":"deg"}));
    let profile = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    let arc = run(
        &mut s,
        "sketch.draw.dimensioned",
        json!({"command":"sketch.arc.center_point","params":{"center":[0,0],"start":[10,0],"sweep":270},"dimensions":{"radius":10,"sweep":"turn"}}),
    )["curves"][0]
        .as_str()
        .unwrap()
        .to_owned();
    run(&mut s, "sketch.line", json!({"points":[format!("{arc}.end"),format!("{arc}.start")],"infer":false}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":profile,"distance":10,"operation":"new","body_name":"Sector"}));
    // A notch clear of the sector until `notch` moves it across the arc at 90°: then the top face's
    // arc border is rebuilt in two arcs and the notch's sides.
    run(&mut s, "parameters.add", json!({"name":"notch","expression":"30 mm"}));
    run(&mut s, "solid.box", json!({"corner":["-1 mm","notch","-1 mm"],"length":2,"width":2,"height":12,"operation":"cut","targets":["Sector"]}));
    let pick = top_pick(&s, "Sector");
    let id = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    let circle = run(&mut s, "sketch.circle.center", json!({"center":[20,20],"radius":2}))["curves"][0].as_str().unwrap().to_owned();
    run(&mut s, "sketch.dimension", json!({"entities":[circle],"type":"radius","value":"2 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    let before_count = s.model.state().sketch(id).unwrap().sketch.curves.len();
    run(&mut s, "parameters.change", json!({"name":"turn","expression":"300 deg"}));
    run(&mut s, "parameters.change", json!({"name":"notch","expression":"9 mm"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap().error);
    let visible = s.model.state().sketch(id).unwrap().sketch.clone();
    assert_ne!(visible.curves.len(), before_count, "fixture must rebuild projected topology");
    let mut pick = top_pick(&s, "Sector");
    pick["fixed"] = json!(true);
    let before = s.doc.to_json();
    run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":pick}));
    let frozen = s.doc.sketch(id).unwrap();
    let circle_index = frozen.curve_index(&circle).unwrap();
    let dimension = frozen
        .constraints
        .iter()
        .find(|constraint| matches!(constraint.kind, solidcraft_sketch::ConstraintKind::Radius { c, .. } if c == circle_index))
        .unwrap();
    assert!((solidcraft_sketch::measure_dimension(frozen, &dimension.kind).unwrap() - 2.).abs() < 1e-6);
    assert_eq!(frozen.curves.iter().map(|curve| &curve.id).collect::<Vec<_>>(), visible.curves.iter().map(|curve| &curve.id).collect::<Vec<_>>());
    assert!(s.model.result(id).unwrap().error.is_none());
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert!(reopened.model.result(id).unwrap().error.is_none());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn angled_attachment_tracks_source_plane_and_reopens() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let pick = top_pick(&s, "Base");
    let id = run(&mut s, "sketch.create", json!({"plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &mut s.doc_mut().feature_mut(id).unwrap().kind else { panic!("not sketch") };
    *plane = solidcraft_doc::PlaneRef::AtAngle {
        base: Box::new(plane.clone()),
        axis_origin: solidcraft_doc::point_expr(Vec3::ZERO),
        axis_dir: Vec3::X,
        angle: "90 deg".into(),
        line: None,
        direction_only: false,
        pivot: None,
        through_axis: false,
        auto_base: false,
        along_line: None,
    };
    s.refresh();
    let height = s.doc.find_feature("BaseFeature").unwrap().param_names[2].clone();
    run(&mut s, "parameters.change", json!({"name":height,"expression":"20 mm"}));
    let placed = s.model.state().sketch(id).unwrap().plane;
    assert!((placed.origin.y + 20.).abs() < 1e-6);
    assert!(placed.origin.z.abs() < 1e-6);
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    assert_eq!(reopened.model.state().sketch(id).unwrap().plane, placed);
}

#[test]
fn rounded_enclosure_shell_side_and_floor_attach_through_width_wall_and_reopen() {
    use solidcraft_doc::{FeatureKind, config::FaceCertificate, face_anchor::plane_face_anchor};
    let mut s = Session::default();
    for (name, expression) in [("width", "80 mm"), ("depth", "60 mm"), ("height", "30 mm"), ("wall", "2 mm")] {
        run(&mut s, "parameters.add", json!({"name":name,"expression":expression}));
    }
    let base = run(&mut s, "sketch.create", json!({"plane":"XY","name":"Outline"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[40,30]}));
    run(&mut s, "sketch.dimension", json!({"entities":["l1"],"value":"width"}));
    run(&mut s, "sketch.dimension", json!({"entities":["l2"],"value":"depth"}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":base,"distance":"height","operation":"new","body_name":"Case"}));
    run(&mut s, "solid.fillet", json!({"body":"Case","edges":[[40,30,15],[-40,30,15],[-40,-30,15],[40,-30,15]],"radius":6}));
    run(&mut s, "solid.shell", json!({"body":"Case","faces":[[0,0,30]],"thickness":"wall","name":"Hollow"}));
    assert_eq!(s.model.state().body("Case").unwrap().body.face_count(), 19, "rounded Shell has no separate base strips");
    let pick = |s: &Session, normal: Vec3, point: Vec3| {
        let state = s.model.state();
        let body = state.body("Case").unwrap();
        let face = body
            .body
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.dot(normal) > 0.999) && (f.centroid - point).dot(normal).abs() < 1e-6)
            .unwrap();
        json!({"body":"Case","index":face.index,"face":[point.x,point.y,point.z]})
    };
    let side_pick = pick(&s, Vec3::X, Vec3::new(40., 10., 20.));
    let side = run(&mut s, "sketch.create", json!({"name":"USB","plane":side_pick,"project_edges":true}))["sketch"].as_u64().unwrap();
    let port_plane = s.model.state().sketch(side).unwrap().plane;
    let p0 = port_plane.to_local(Vec3::new(40., -6., 8.5));
    let p1 = port_plane.to_local(Vec3::new(40., 6., 15.5));
    let port_curves = run(&mut s, "sketch.rectangle.two_point", json!({"p0":[p0.x,p0.y],"p1":[p1.x,p1.y]}))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":side,"profiles":[{"curves":port_curves}],"distance":"wall","direction":"negative","operation":"cut","targets":["Case"],"name":"USBcut"}),
    );
    let floor_pick = pick(&s, Vec3::Z, Vec3::new(6., -9., 2.));
    let floor = run(&mut s, "sketch.create", json!({"name":"Bosses","plane":floor_pick,"project_edges":true}))["sketch"].as_u64().unwrap();
    let boss_curves = run(&mut s, "sketch.circle.center", json!({"center":[30,20],"radius":3.5}))["curves"].clone();
    let centre = format!("{}.center", boss_curves[0].as_str().unwrap());
    run(&mut s, "sketch.dimension", json!({"entities":["origin",centre],"type":"horizontal","value":"width / 2 - 10 mm"}));
    run(&mut s, "sketch.dimension", json!({"entities":["origin",centre],"type":"vertical","value":"depth / 2 - 10 mm"}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch":floor,"profiles":[{"curves":boss_curves}],"distance":12,"operation":"join","targets":["Case"],"name":"Boss"}),
    );
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features":["Boss"],"dir1":[-1,0,0],"count1":2,"spacing1":"width - 20 mm","dir2":[0,-1,0],"count2":2,"spacing2":"depth - 20 mm","name":"BossPattern"}),
    );
    for id in [side, floor] {
        let FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!() };
        assert!(matches!(plane_face_anchor(plane).unwrap().target.certificate, Some(FaceCertificate::ShellPlanar { .. })));
    }
    run(&mut s, "parameters.change", json!({"name":"width","expression":"100 mm"}));
    run(&mut s, "parameters.change", json!({"name":"wall","expression":"3 mm"}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        for id in [side, floor] {
            let result = session.model.result(id).unwrap();
            assert!(result.error.is_none(), "{}: {:?}", result.name, result.error);
            assert!(result.warning.is_none(), "{}: {:?}", result.name, result.warning);
            assert!(
                session.model.state().sketch(id).unwrap().sketch.links.iter().all(|link| !link.lost),
                "projected boundary must resolve current geometry"
            );
        }
        let state = session.model.state();
        assert!(state.body("Case").is_some());
        assert!((state.sketch(side).unwrap().plane.origin.x - 50.).abs() < 1e-6);
        assert!((state.sketch(floor).unwrap().plane.origin.z - 3.).abs() < 1e-6);
        assert!(state.sketch(floor).unwrap().plane.normal().dot(Vec3::Z) > 0.999);
        let mesh = state.body("Case").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(1e-4)).unwrap();
        let case = &state.body("Case").unwrap().body;
        let corners: Vec<_> = (0..case.face_count()).filter(|i| matches!(solidcraft_kernel::face_surface(case, *i), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 6.).abs() < 1e-6)).collect();
        assert_eq!(corners.len(), 4, "later port/boss features must not subdivide untouched outer corners");
        for index in corners {
            let points: Vec<_> = mesh
                .edge_faces
                .iter()
                .enumerate()
                .filter(|(_, faces)| faces.contains(&(index as u32)))
                .flat_map(|(edge, _)| &mesh.edges[edge])
                .collect();
            assert!(points.iter().any(|p| p.z.abs() < 1e-8));
            assert!(points.iter().any(|p| (p.z - 30.).abs() < 1e-8));
        }

        assert!(!mesh.contains(Vec3::new(49., 0., 12.)), "USB must remain open after resize/reopen");
        assert!(mesh.contains(Vec3::new(49., 15., 12.)), "adjacent right wall remains solid");
        assert!(mesh.contains(Vec3::new(-49., 0., 12.)), "opposite wall must stay solid");
        let seed = state.sketch(floor).unwrap().plane.to_world(cad_values::Vec2::new(40., 20.)) + Vec3::Z * 6.;
        assert!(mesh.contains(seed), "seed boss starts on current floor");
        for shift in [Vec3::ZERO, Vec3::new(-80., 0., 0.), Vec3::new(0., -40., 0.), Vec3::new(-80., -40., 0.)] {
            assert!(mesh.contains(seed + shift), "each patterned boss must survive resize/reopen at {:?}", seed + shift);
        }
        assert!(!mesh.contains(Vec3::new(0., 0., 6.)), "the cavity remains hollow");
        let area = |w: f64, d: f64, r: f64| w * d - (4. - std::f64::consts::PI) * r * r;
        let expected = area(100., 60., 6.) * 30. - area(94., 54., 3.) * 27. - 12. * 7. * 3. + 4. * std::f64::consts::PI * 3.5 * 3.5 * 12.;
        assert!((mesh.measure().volume - expected).abs() < 0.1, "actual {}, analytic {expected}", mesh.measure().volume);
    }
    run(&mut s, "timeline.suppress", json!({"feature":"Hollow","suppressed":true}));
    assert!(s.model.result(side).unwrap().error.is_some());
    assert!(s.model.result(floor).unwrap().error.is_some());
}

#[cfg(feature = "solidcore")]
#[test]
fn offset_rectangle_pocket_has_one_logical_outer_wall_and_closed_face_projection() {
    let mut s = Session::default();
    let base = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.center", json!({"center":[0,0],"corner":[30,27]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":base,"distance":10,"operation":"new","body_name":"Stock"}));
    let control_sketch = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0":[100,100],"p1":[104,104]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":control_sketch,"distance":10,"operation":"new","body_name":"Control"}));
    let untouched = s.model.state().body("Control").unwrap().body.clone();
    let before_control = solidcraft_kernel::step_export(&[&untouched], "control snapshot").unwrap();
    let pick = top_pick(&s, "Stock");
    let pocket = run(&mut s, "sketch.create", json!({"plane":pick}))["sketch"].as_u64().unwrap();
    let side = {
        let state = s.model.state();
        let sk = &state.sketch(pocket).unwrap().sketch;
        let curve = sk.curves.iter().find(|c| c.id == "l1").unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = curve.kind else { panic!() };
        sk.point(a).unwrap() + sk.point(b).unwrap()
    };
    let outer = run(&mut s, "sketch.offset", json!({"curves":["l1"],"distance":0.3425231845240546,"side":[side.x,side.y]}))["curves"].clone();
    let inner = run(&mut s, "sketch.offset", json!({"curves":[outer[0]],"distance":5.609348914858092,"side":[0,0]}))["curves"].clone();
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":pocket,"profiles":[{"curves":inner}],"distance":-9,"operation":"cut"}));
    let control = s.model.state().body("Control").unwrap().body.clone();
    assert!(control.same(&untouched), "a separate body crossing the cutter end plane remains the exact same solid");
    assert_eq!(solidcraft_kernel::step_export(&[&control], "control snapshot").unwrap(), before_control);
    let state = s.model.state();
    let body = state.body("Stock").unwrap();
    let display = body.body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
    let face = body
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| face.plane_normal.is_some_and(|n| n.dot(Vec3::X) > 0.999) && (face.centroid.x - 30.).abs() < 1e-6)
        .unwrap();
    assert_eq!(body.body.faces(0.01).unwrap().len(), 11, "actual pocket topology has no outer floor-height strips");
    assert_eq!(display.surface_patch(face.index).len(), 1);
    let attached = run(&mut s, "sketch.create", json!({"plane":{"body":"Stock","index":face.index,"face":[30,0,0.5]}}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for session in [&s, &reopened] {
        let result = session.model.result(attached).unwrap();
        assert!(result.error.is_none(), "{:?}", result.error);
        assert!(result.warning.is_none(), "{:?}", result.warning);
        let state = session.model.state();
        let sketch = &state.sketch(attached).unwrap().sketch;
        assert!(sketch.links.iter().all(|link| !link.lost));
        assert_eq!(sketch.curves.len(), 4, "whole outer-wall rectangle has no floor-height stations");
        let mesh = state.body("Stock").unwrap().body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        assert!(mesh.contains(Vec3::new(0., 0., 0.5)));
        assert!(!mesh.contains(Vec3::new(0., 0., 5.)));
        assert!(mesh.contains(Vec3::new(28., 0., 5.)));
        let control = &state.body("Control").unwrap().body;
        assert_eq!(control.faces(0.01).unwrap().len(), 6);
        assert_eq!(control.edges(0.01).unwrap().len(), 12);
        let control_mesh = control.mesh(&solidcraft_kernel::MeshTolerance::chord(0.01)).unwrap();
        assert!((control_mesh.measure().volume - 160.).abs() < 1e-6);
        assert!(control_mesh.contains(Vec3::new(102., 102., 0.5)));
        assert!(control_mesh.contains(Vec3::new(102., 102., 5.)));
        let expected = 60. * 54. * 10. - 4. * 24.73317426966596 * 21.733174269665962 * 9.;
        assert!((mesh.measure().volume - expected).abs() < 1e-6, "actual {}, expected {expected}", mesh.measure().volume);
    }
}

/// Every flat face of every body: (body, face index, a point well inside it, its normal). The
/// middle of the face's largest triangle, so an L-shaped face is picked on itself.
fn flat_faces(s: &Session) -> Vec<(String, usize, Vec3, Vec3)> {
    let world = s.world_state().unwrap();
    let mut out = Vec::new();
    for body in &world.bodies {
        let mesh = body.mesh();
        let mut inside: std::collections::BTreeMap<usize, (Vec3, f64)> = std::collections::BTreeMap::new();
        for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
            if let Some([a, b, c]) = mesh.tri(triangle) {
                let area = (b - a).cross(c - a).len();
                let entry = inside.entry(*face as usize).or_insert(((a + b + c) * (1. / 3.), -1.));
                if area > entry.1 {
                    *entry = ((a + b + c) * (1. / 3.), area);
                }
            }
        }
        for (index, (point, _)) in inside {
            if let Some(plane) = body.body.planar_face(index) {
                out.push((body.name.clone(), index, point, plane.normal()));
            }
        }
    }
    out
}

fn timeline_errors(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| format!("{}: {e}", r.name))).collect()
}

fn save_and_reopen(s: &mut Session, dir: &std::path::Path, name: &str) -> Session {
    let path = dir.join(name);
    run(s, "file.save_as", json!({"path": path.to_string_lossy()}));
    let mut reopened = Session::default();
    run(&mut reopened, "doc.open", json!({"path": path.to_string_lossy()}));
    reopened
}

/// A sketch on every flat face of `s`'s bodies (as the desktop picks it: body, index, a point on
/// it) stays attached to that face, and a square drawn on it extrudes out of the face, fresh and
/// after the result is saved and opened again.
fn sketch_and_extrude_on_every_flat_face(s: &Session, dir: &std::path::Path, label: &str) -> usize {
    use solidcraft_doc::FaceAttachmentStatus;
    let faces = flat_faces(s);
    let before = timeline_errors(s);
    for (body, index, point, normal) in &faces {
        let what = format!("{label}: {body} face {index} at {point:?}");
        let mut t = s.scratch();
        let pick = json!({"body": body, "index": index, "face": [point.x, point.y, point.z]});
        let sketch =
            t.execute("sketch.create", &json!({"plane": pick, "project_edges": false})).unwrap_or_else(|error| panic!("{what}: {error}"))["sketch"]
                .as_u64()
                .unwrap();
        let plane = t.model.state().sketch(sketch).unwrap().plane;
        assert!(plane.normal().dot(*normal) > 1. - 1e-9, "{what}: the sketch faces out of the face");
        let local = [(*point - plane.origin).dot(plane.x), (*point - plane.origin).dot(plane.y)];
        run(&mut t, "sketch.rectangle.two_point", json!({"p0": [local[0] - 0.5, local[1] - 0.5], "p1": [local[0] + 0.5, local[1] + 0.5]}));
        run(&mut t, "sketch.finish", json!({}));
        t.execute("solid.extrude", &json!({"sketch": sketch, "distance": 1, "operation": "join"})).unwrap_or_else(|error| panic!("{what}: {error}"));
        let check = |t: &Session, when: &str| {
            assert!(
                matches!(t.placed_document().sketch_face_attachment(sketch, &t.model), FaceAttachmentStatus::Healthy { .. }),
                "{what} ({when}): the sketch must stay attached to its face"
            );
            assert_eq!(timeline_errors(t), before, "{what} ({when}): no new timeline errors");
        };
        check(&t, "fresh");
        let reopened = save_and_reopen(&mut t, dir, &format!("{label}-{index}.solidcraft"));
        check(&reopened, "after save and reopen");
    }
    faces.len()
}

/// The logo: one sketch extruded up and the same sketch extruded down, joined. Its side walls
/// are merged from both extrudes' sides, or run along two coincident sketch lines (squares drawn
/// edge to edge); each still takes a sketch that follows it, as the tops and bottoms do.
#[test]
fn every_flat_face_of_one_sketch_extruded_up_and_down_takes_an_attached_sketch() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/action_matrix/designs");
    let dir = std::env::temp_dir().join(format!("solidcraft-up-down-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script: Value = serde_json::from_str(&std::fs::read_to_string(root.join("up-down-join.json")).unwrap()).unwrap();
    let mut s = Session::default();
    s.run_script(&script).unwrap();
    assert_eq!(s.world_state().unwrap().bodies.len(), 1, "the two extrudes join into one body");
    assert_eq!(sketch_and_extrude_on_every_flat_face(&s, &dir, "synthetic"), 12, "8 side walls, top, bottom, 2 at the sketch plane");
    let reopened = save_and_reopen(&mut s, &dir, "synthetic.solidcraft");
    assert_eq!(sketch_and_extrude_on_every_flat_face(&reopened, &dir, "synthetic-reopened"), 12);
    // The logo design as it was reported (format 17, with a removed shelled body before it).
    let mut logo = Session::default();
    run(&mut logo, "doc.open", json!({"path": root.join("logo-up-down-join.sc").to_string_lossy()}));
    assert_eq!(sketch_and_extrude_on_every_flat_face(&logo, &dir, "logo"), 12);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A face given next to `plane` instead of inside it was ignored and the sketch went to XY:
/// it is refused, with where it belongs, and nothing is added. Inside `plane` it attaches.
#[test]
fn a_face_next_to_plane_is_refused_not_ignored() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
    let features = s.doc.features.len();
    for p in [
        json!({"face": [10, 10, 10]}),
        json!({"plane": "XY", "face": [10, 10, 10]}),
        json!({"origin": [0, 0, 5], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}),
    ] {
        let e = s.execute("sketch.create", &p).unwrap_err().to_string();
        assert!(e.contains("belongs inside `plane`"), "{p}: {e}");
    }
    assert_eq!(s.doc.features.len(), features);
    assert!(s.active_sketch.is_none());
    let r = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 10, 10]}}));
    assert_eq!(r["attachment"], "exact_face", "{r}");
}

/// #3248: a custom plane's `origin` that is present but not three numbers or length expressions
/// (too few values, a bare name, a null entry) became [0, 0, 0] without a word. It is refused,
/// like a bad `x_dir`, and nothing is added. A missing origin is still the world origin. (Length
/// expressions are accepted since #8192.)
#[test]
fn a_custom_plane_origin_that_is_not_numbers_is_refused_not_zeroed() {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "w", "expression": "40 mm"}));
    let features = s.doc.features.len();
    for origin in [json!([20, 0]), json!("w"), json!([20, 0, null]), json!(["w/2", "nope", 0])] {
        let p = json!({"plane": {"origin": origin, "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}});
        let e = s.execute("sketch.create", &p).unwrap_err().to_string();
        assert!(e.contains("origin"), "{p}: {e}");
    }
    assert_eq!(s.doc.features.len(), features);
    assert!(s.active_sketch.is_none());
    let origin_of = |s: &mut Session, plane: Value| {
        run(s, "sketch.create", json!({"plane": plane}));
        let r = run(s, "sketch.inspect", json!({}));
        run(s, "sketch.finish", json!({}));
        r["plane"]["origin"].clone()
    };
    assert_eq!(origin_of(&mut s, json!({"origin": [20, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]})), json!([20.0, 0.0, 0.0]));
    assert_eq!(origin_of(&mut s, json!({"x_dir": [0, 1, 0], "y_dir": [0, 0, 1]})), json!([0.0, 0.0, 0.0]));
    // Since #8192 the inputs this test once refused are evaluated: `w` is 40 mm, so "w/2" is 20 mm
    // and "20 mm" is 20 mm, and the sketch's plane sits there, not at the origin.
    for x in ["w/2", "20 mm"] {
        let o = origin_of(&mut s, json!({"origin": [x, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}));
        assert_eq!(o, json!([20.0, 0.0, 0.0]), "origin [{x}, 0, 0]");
    }
}
/// Capturing a sketch's face reads the body's exact faces and meshes nothing; the projection of the
/// face's edges then reads the model's own display mesh of the body. The body it projects from is
/// the model's own, not a copy that meshes it again: on a body whose curved edges are slow to
/// mesh, the copy's mesh was thrown away and the next feature meshed the body a second time, which
/// made a sketch on a face as slow as a cut.
#[test]
fn a_sketch_on_a_face_meshes_its_body_once() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    assert!(s.model.state().body("Base").unwrap().cached_mesh().is_none());
    let pick = top_pick(&s, "Base");
    run(&mut s, "sketch.create", json!({"name":"Attached","plane":pick}));
    run(&mut s, "sketch.finish", json!({}));
    assert!(s.model.state().body("Base").unwrap().cached_mesh().is_some(), "the sketch's projection meshed a copy of the body");
}
/// Issue 6720: a face picked by its point alone was refused on a body with many faces. The
/// search charged the whole mesh once per face, and the 5 000 facets a modelled thread left put a
/// plain block past the limit. The faces holding the point are asked of the exact body now, and
/// nothing is meshed. A modelled thread is a few exact helical faces on SMLib, so the many faces
/// are a block drilled with 256 holes.
#[test]
fn a_face_picked_by_point_on_a_block_with_many_faces_is_found() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner":[-20,-20,0],"length":40,"width":40,"height":20,"body_name":"Block"}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":20,"name":"Drills"}));
    for i in 0..16 {
        for j in 0..16 {
            run(&mut s, "sketch.point", json!({"point":[-15.0 + 2.0 * f64::from(i), -15.0 + 2.0 * f64::from(j)]}));
        }
    }
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.hole", json!({"sketch":"Drills","diameter":0.8}));
    let body = s.model.state().body("Block").unwrap().body.clone();
    assert!(body.face_count() > 256, "{} faces", body.face_count());
    run(&mut s, "sketch.create", json!({"plane":{"face":[19,19,20],"fixed":true}}));
    let plane = run(&mut s, "sketch.inspect", json!({}))["plane"].clone();
    assert!((plane["origin"][2].as_f64().unwrap() - 20.0).abs() < 1e-6, "{plane}");
}
/// A Mirror that combines with its source makes each face's twin from the same source face: a
/// sketch on the mirrored half sits on that half, not on its original (#5779).
#[test]
fn a_sketch_on_the_mirrored_half_of_a_combined_body_sits_on_that_half() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":30,"width":20,"height":10,"body_name":"Part","name":"Base"}));
    run(&mut s, "solid.mirror", json!({"bodies":["Part"],"plane":"XY","combine":true,"name":"Mirror1"}));
    assert_eq!(s.model.state().bodies.len(), 1, "the mirror combined");
    let pick = |s: &Session, normal: Vec3, point: Vec3| {
        let world = s.world_state().unwrap();
        let body = world.body("Part").unwrap();
        let face = body
            .body
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|f| f.plane_normal.is_some_and(|n| n.dot(normal) > 0.999) && (f.centroid - point).dot(normal).abs() < 1e-6)
            .unwrap_or_else(|| panic!("a face at {point:?}"));
        json!({"body":"Part","index":face.index,"face":[point.x,point.y,point.z]})
    };
    for (name, normal, point) in [
        ("Bottom", -Vec3::Z, Vec3::new(15., 10., -10.)),
        ("Top", Vec3::Z, Vec3::new(15., 10., 10.)),
        ("Front low", -Vec3::Y, Vec3::new(15., 0., -5.)),
        ("Front high", -Vec3::Y, Vec3::new(15., 0., 5.)),
    ] {
        let p = pick(&s, normal, point);
        let id = run(&mut s, "sketch.create", json!({"name":name,"plane":p,"project_edges":false}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        let plane = s.model.state().sketch(id).unwrap().plane;
        assert!(plane.normal().dot(normal) > 0.999, "{name}: normal {:?}", plane.normal());
        assert!((plane.origin - point).dot(normal).abs() < 1e-6, "{name}: origin {:?}", plane.origin);
    }
}
/// The sensor enclosure's lid rests on the case, and its lip, joined below it, parts its underside
/// into a ring and a panel. Where the join names the ring after the case's top it rests on, the
/// lid's cap certificate finds only the panel: the ring is another piece of the same face and takes
/// a sketch attached by that certificate, as it did before #8278 (#9465, nightly action matrix).
/// Where the join's history names it a piece of the lid's own start (SMLib), the certificate finds
/// it directly. Either way the ring is the underside piece under the pick, whatever its name.
#[test]
fn a_sketch_on_the_ring_of_a_lid_underside_parted_by_its_lip_keeps_the_cap() {
    let mut s = Session::default();
    let script: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/sensor_enclosure.json"))).unwrap();
    s.run_script(&script).unwrap();
    let world = s.world_state().unwrap();
    let lid = world.body("Lid").unwrap();
    let names = solidcraft_doc::naming::face_names(lid);
    let down: Vec<usize> = (0..names.len())
        .filter(|index| lid.body.planar_face(*index).is_some_and(|plane| plane.normal().dot(-Vec3::Z) > 0.999 && (plane.origin.z - 25.).abs() < 1e-6))
        .collect();
    assert!(down.len() > 1, "the lip parts the lid's underside: {down:?}");
    let at = Vec3::new(12.0, 29.266_666_666_665, 25.0);
    let under = solidcraft_doc::naming::face_name_at_body(lid, at);
    let ring = *down.iter().find(|index| under.as_ref() == Some(&names[**index])).unwrap_or_else(|| panic!("the ring ({under:?}), among {names:?}"));
    let pick = json!({"body":"Lid","index":ring,"face":[at.x, at.y, at.z]});
    drop(world);
    let id = run(&mut s, "sketch.create", json!({"name":"On ring","plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!(plane.normal().dot(-Vec3::Z) > 0.999 && (plane.origin.z - 25.).abs() < 1e-6, "{plane:?}");
    // The attachment survives an edit that widens the lid.
    run(&mut s, "parameters.change", json!({"name": "board_w", "expression": "(60 mm) * 1.1"}));
    assert!(timeline_errors(&s).is_empty(), "{:?}", timeline_errors(&s));
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!(plane.normal().dot(-Vec3::Z) > 0.999 && (plane.origin.z - 25.).abs() < 1e-6, "{plane:?}");
}

/// `activate_part` (#10215): a sketch on a face of another component's body is made in that
/// component, which stays active; without it the sketch belongs to the active component.
#[test]
fn activate_part_makes_the_sketch_in_the_faces_component() {
    for activate in [true, false] {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name":"Part","parent":0,"grounded":false}));
        let (component, occurrence) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
        run(&mut s, "occurrence.move", json!({"occurrence":occurrence,"translate":[30,0,0]}));
        run(&mut s, "component.activate", json!({"component":0}));
        let mut pick = top_pick(&s, "Base");
        pick["path"] = json!([occurrence]);
        let out = run(&mut s, "sketch.create", json!({"name":"OnFace","plane":pick,"activate_part":activate,"project_edges":false}));
        let id = out["sketch"].as_u64().unwrap();
        let owner = s.doc.feature(id).unwrap().component;
        if activate {
            assert_eq!(owner, component);
            assert_eq!((s.active_component, s.active_occurrence_path.clone()), (component, Some(vec![occurrence])));
            assert_eq!(out["activated"], json!({"component": component, "path": [occurrence]}));
            let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not sketch") };
            assert_eq!(super::anchor(plane).unwrap().author_path, vec![occurrence]);
        } else {
            assert_eq!(owner, 0);
            assert_eq!(s.active_component, 0);
            assert!(out.get("activated").is_none());
        }
        let world = s.world_state().unwrap();
        let plane = world.sketch(id).unwrap().plane;
        assert!((plane.origin.z - 10.).abs() < 1e-6 && plane.normal().z > 1. - 1e-9, "{activate}: {plane:?}");
        draw(&mut s);
        assert!(s.model.result(id).unwrap().error.is_none());
    }
}
/// #14346: a side of a loft through three sections, flat but built as a B-spline patch, is a
/// planar face a sketch can lie on and an extrude can start on. Its y− side is a trapezoid, 20
/// and 12 wide and √404 along its slope, so 5 mm out from it adds its area × 5.
#[test]
fn a_flat_side_of_a_three_section_loft_takes_a_sketch_and_an_extrude() {
    let mut s = Session::default();
    for (name, z, [x, y]) in [("S0", 0, [10, 6]), ("S1", 10, [8, 5]), ("S2", 20, [6, 4])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-x, -y], "p1": [x, y]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "body_name": "L3"}));
    let side = {
        let world = s.world_state().unwrap();
        let body = world.body("L3").unwrap();
        let face = body
            .body
            .faces(0.01)
            .unwrap()
            .into_iter()
            .find(|face| face.centroid.y < -4.0 && face.centroid.z > 1.0 && face.centroid.z < 19.0)
            .unwrap();
        json!({"body": "L3", "index": face.index, "face": [face.centroid.x, face.centroid.y, face.centroid.z]})
    };
    let sketch = run(&mut s, "sketch.create", json!({"plane": side.clone(), "name": "OnSide"}))["sketch"].as_u64().unwrap();
    let normal = s.model.state().sketch(sketch).unwrap().plane.normal();
    assert!(normal.dot(Vec3::new(0.0, -10.0, 1.0).normalized().unwrap()) > 1.0 - 1e-9, "{normal:?}");
    run(&mut s, "sketch.finish", json!({}));
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies": ["L3"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
    let before = volume(&mut s);
    run(&mut s, "solid.extrude", json!({"face": side["face"], "face_body": "L3", "distance": "5 mm", "direction": "positive", "operation": "join"}));
    let added = (volume(&mut s) - before) / 5.0;
    let area = (20.0 + 12.0) / 2.0 * 404f64.sqrt();
    assert!((added - area).abs() < 1e-6 * area, "{added} vs {area}");
}

/// #15084: a 100 × 50 rectangle patched as a surface and thickened 5 mm has flat side faces, 5
/// mm wide, that the thicken made. Pulling one with Extrude (join, 20 mm) was refused, "the
/// selected planar face no longer exists". Each side face now pulls, on XY and on a plane tilted
/// and far from the origin as in the report, and adds 20 × its area to the 100 · 50 · 5 slab:
/// 50 · 5 · 20 = 5000 for an end, 100 · 5 · 20 = 10000 for a long side.
#[test]
fn a_side_face_of_a_thickened_surface_takes_an_extrude() {
    let tilted = json!({"origin": [600, -10, 500], "x_dir": [0, 1, 0], "y_dir": [0.6, 0, 0.8]});
    // Points on side faces: the end x = 100 on XY; on the tilted plane, the long side v = 0 and
    // the ends u = 0 and u = 100 (the slab lies 0..5 along the plane's normal (0.8, 0, -0.6)).
    let cases = [
        (json!("XY"), json!([100, 25, 2.5]), 5000.0),
        (tilted.clone(), json!([601.95, -7.562, 498.537]), 10000.0),
        (tilted.clone(), json!([603.325, -10, 500.475]), 5000.0),
        (tilted, json!([630.475, 90, 536.675]), 5000.0),
    ];
    for (plane, face, added) in cases {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": plane}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [100, 0], [100, 50], [0, 50]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.patch", json!({"sketch": 1, "body_name": "Surf"}));
        run(&mut s, "surface.thicken", json!({"bodies": ["Surf"], "thickness": "5 mm"}));
        let slab = exact_volume(&s, "Body1");
        assert!((slab - 25000.0).abs() < 1e-6 * 25000.0, "{face}: slab {slab}");
        run(
            &mut s,
            "solid.extrude",
            json!({"face": face, "face_body": "Body1", "distance": "20 mm", "direction": "positive", "operation": "join", "targets": ["Body1"]}),
        );
        let pulled = exact_volume(&s, "Body1");
        assert!((pulled - 25000.0 - added).abs() < 1e-6 * 25000.0, "{face}: {pulled}");
        assert!(timeline_errors(&s).is_empty(), "{face}: {:?}", timeline_errors(&s));
    }
}

/// Attaching a sketch to a flat face of a large imported body with many B-spline faces meshed
/// the whole body twice, at a tenth of the chord the model meshes it at, to find where the point
/// lies: tens of seconds a click. The capture reads the model's own mesh of the body, which a
/// pick has already made, so it meshes nothing; with only a point, the exact flatness check runs
/// only for the face the point is on. Counted with the kernel's tessellation time on this thread,
/// which is exactly zero when nothing is meshed.
#[test]
fn a_sketch_on_a_face_of_an_imported_spline_body_meshes_nothing_more() {
    let dir = std::env::temp_dir().join(format!("solidcraft-attach-mesh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("lofted.step").to_string_lossy().to_string();
    let mut src = Session::default();
    // Sections that do not scale linearly with height, so every side is a curved B-spline patch.
    for (name, z, r) in [("S0", 0, 40.0), ("S1", 20, 28.0), ("S2", 40, 36.0)] {
        run(&mut src, "sketch.create", json!({"plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut src, "sketch.polygon.inscribed", json!({"center": [0, 0], "radius": r, "sides": 48}));
        run(&mut src, "sketch.finish", json!({}));
    }
    run(&mut src, "solid.loft", json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "body_name": "L"}));
    run(&mut src, "file.export", json!({"path": path}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path}));
    let _ = std::fs::remove_dir_all(&dir);
    let (name, bottom, curved) = {
        let world = s.world_state().unwrap();
        let body = &world.bodies[0];
        let faces = body.body.faces(0.01).unwrap();
        let bottom = faces.iter().find(|face| face.plane_normal.is_some_and(|n| n.z < -0.999)).unwrap().clone();
        let curved = (0..body.body.face_count()).filter(|i| body.body.planar_face(*i).is_none()).count();
        (body.name.clone(), bottom, curved)
    };
    assert!(curved >= 48, "the sides are curved B-spline faces: {curved}");
    // The model's mesh of the body, as the viewport's pick made it.
    for body in &s.model.state().bodies {
        body.mesh();
    }
    let at = [bottom.centroid.x + 5.0, bottom.centroid.y - 3.0, 0.0];
    let picks = [("exact", json!({"body": name, "index": bottom.index, "face": at})), ("point", json!({"face": at}))];
    for (kind, pick) in picks {
        let (made, times) = solidcraft_kernel::profile::capture(|| s.execute("sketch.create", &json!({"plane": pick, "name": kind})));
        let made = made.unwrap_or_else(|error| panic!("{kind}: {error}"));
        assert_eq!(times.tessellate_ms, 0.0, "{kind}: the body was meshed again");
        assert_eq!(made["attachment"], json!("exact_face"), "{kind}: {made}");
        let plane = s.model.state().sketch(made["sketch"].as_u64().unwrap()).unwrap().plane;
        assert!(plane.normal().z < -1.0 + 1e-9 && plane.origin.z.abs() < 1e-9, "{kind}: {plane:?}");
        run(&mut s, "sketch.finish", json!({}));
    }
    // A point on the cap's plane but off the cap is on no face.
    let off = s.execute("sketch.create", &json!({"plane": {"body": name, "index": bottom.index, "face": [100, 0, 0]}}));
    assert!(off.is_err(), "{off:?}");
}

#[test]
fn top_of_a_block_with_a_modeled_thread_and_rounded_corners_keeps_its_attachment() {
    // A modeled thread cuts thousands of facets into the bore. Its splitting planes must not
    // leave the block's walls and corner edges in pieces: a corner round of such an edge loses
    // the history that names the faces after it, and the top face can't be attached.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":20,"body_name":"Block","name":"BlockFeature"}));
    run(&mut s, "solid.hole", json!({"position":[10,10,20],"diameter":5,"depth":20}));
    run(&mut s, "solid.thread", json!({"face":[12.5,10,10],"designation":"M6","modeled":true}));
    run(&mut s, "solid.fillet", json!({"edges":[[0,0,10],[20,0,10],[0,20,10],[20,20,10]],"radius":2,"name":"Corners"}));
    let index = top_pick(&s, "Block")["index"].clone();
    let id =
        run(&mut s, "sketch.create", json!({"name":"Top","plane":{"face":[5,5,20],"body":"Block","index":index},"project_edges":false}))["sketch"]
            .as_u64()
            .unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not a sketch") };
    let anchor = super::anchor(plane).expect("a durable attachment");
    assert_eq!(anchor.target.name, "F1:+z");
    draw(&mut s);
    let radius = s.doc.find_feature("Corners").unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":radius,"expression":"3 mm"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap().error);
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!((plane.origin.z - 20.).abs() < 1e-6 && plane.normal().z > 1. - 1e-9, "{plane:?}");
}

#[test]
fn the_square_end_of_a_modeled_threads_groove_takes_a_sketch_that_follows_the_thread_length() {
    // A thread shorter than its shaft stops inside the face: its groove ends in a small flat face,
    // the groove's own end, which the groove's history names exactly (#6578).
    let groove_end = |s: &Session| {
        let world = s.world_state().unwrap();
        let body = world.body("Shaft").unwrap();
        body.body.faces(0.01).unwrap().into_iter().find(|face| face.plane_normal.is_some() && face.centroid.z > 1. && face.centroid.z < 29.).unwrap()
    };
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius":4,"height":30,"body_name":"Shaft"}));
    run(&mut s, "solid.thread", json!({"face":[4,0,15],"designation":"M8","length":12,"from":[4,0,30],"modeled":true,"name":"Thread"}));
    let face = groove_end(&s);
    assert!((face.centroid.z - 18.).abs() < 0.1, "{:?}", face.centroid);
    let pick = json!({"body":"Shaft","index":face.index,"face":[face.centroid.x,face.centroid.y,face.centroid.z]});
    let id = run(&mut s, "sketch.create", json!({"name":"GrooveEnd","plane":pick,"project_edges":false}))["sketch"].as_u64().unwrap();
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not a sketch") };
    let anchor = super::anchor(plane).expect("a durable attachment");
    // One of the sweep's caps, whichever end the screw sweep starts from.
    assert!(matches!(anchor.target.name.as_str(), "F2:start" | "F2:end"), "{}", anchor.target.name);
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!((face.centroid - plane.origin).dot(plane.normal()).abs() < 1e-6, "{plane:?} {:?}", face.centroid);
    // A shorter thread moves the groove's end up the shaft and round it: the sketch goes with it.
    let length = s.doc.find_feature("Thread").unwrap().param_names[0].clone();
    run(&mut s, "parameters.change", json!({"name":length,"expression":"10 mm"}));
    assert!(s.model.result(id).unwrap().error.is_none(), "{:?}", s.model.result(id).unwrap().error);
    let face = groove_end(&s);
    assert!((face.centroid.z - 20.).abs() < 0.1, "{:?}", face.centroid);
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!((face.centroid - plane.origin).dot(plane.normal()).abs() < 1e-6, "{plane:?} {:?}", face.centroid);
}

#[test]
fn redefining_onto_a_face_picked_in_the_finished_design_reads_it_before_the_sketch() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    // The sketch to redefine comes before the boss, so it sees the plain box.
    let id = run(&mut s, "sketch.create", json!({"plane":"XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.finish", json!({}));
    let top = top_pick(&s, "Base");
    let boss = run(&mut s, "sketch.create", json!({"plane":top,"project_edges":false}))["sketch"].as_u64().unwrap();
    draw(&mut s);
    run(&mut s, "solid.extrude", json!({"sketch":boss,"distance":2,"operation":"join","targets":["Base"]}));
    // The picker numbers the faces of the finished body: the box's top is now a face with the boss's footprint cut out.
    let finished = s.world_state().unwrap();
    let face = finished
        .body("Base")
        .unwrap()
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| face.plane_normal.is_some_and(|normal| normal.dot(Vec3::Z) > 0.999) && (face.centroid.z - 10.).abs() < 1e-6)
        .unwrap();
    let picked = json!({"body":"Base","index":face.index,"face":[7.0,7.0,10.0]});
    // A stale index, as when the faces were numbered differently, names the same face by its point.
    let stale = json!({"body":"Base","index":face.index + 50,"face":[7.0,7.0,10.0]});
    for pick in [picked, stale] {
        run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":pick}));
        let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not sketch") };
        assert!(super::anchor(plane).is_some());
        assert!((s.model.state().sketch(id).unwrap().plane.origin.z - 10.).abs() < 1e-6);
        run(&mut s, "sketch.redefine", json!({"sketch":id,"plane":"XY"}));
    }
}

/// The faces holding a picked point are the body's exact faces within the tolerance of it: a point
/// in the middle of the top is the top alone, a point on the edge it shares with a side is both,
/// and a point off every face is none.
#[test]
fn a_picked_point_names_the_exact_faces_that_hold_it() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let body = s.model.state().body("Base").unwrap().body.clone();
    assert_eq!(body.faces_within(Vec3::new(5.0, 5.0, 10.0), 1e-3).unwrap().len(), 1);
    assert_eq!(body.faces_within(Vec3::new(10.0, 5.0, 10.0), 1e-3).unwrap().len(), 2);
    assert!(body.faces_within(Vec3::new(5.0, 5.0, 12.0), 1e-3).unwrap().is_empty());
    let edge = s.execute("sketch.create", &json!({"plane": {"face": [10, 5, 10], "fixed": true}}));
    assert!(edge.is_err_and(|error| error.to_string().contains("ambiguous")));
}

/// A face pick no face holds was picked off every face: the refusal says so, with the point,
/// instead of "the selected planar face no longer exists", which blamed a face that was never
/// there. The middle of a top face with a hole through it is in the hole.
#[test]
fn a_face_pick_off_every_face_says_where_it_is() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base"}));
    run(&mut s, "solid.cylinder", json!({"base": [5, 5, 0], "axis": [0, 0, 1], "height": 10, "radius": 2, "operation": "cut"}));
    let error = s.execute("sketch.create", &json!({"plane": {"face": [5, 5, 10]}})).unwrap_err().to_string();
    assert!(error.contains("no face of a body is at [5, 5, 10]; pick a point on a flat face"), "{error}");
    assert!(!error.contains("no longer exists"), "{error}");
}

/// A face index names a face of the body where the sketch attaches: the index of another face of
/// that body, with the point on this one, is refused, not followed to the point. Only Redefine
/// Sketch Plane, which reads its pick off the finished design, retries by the point. The refusal
/// names the face the point is on, not a face that "no longer exists" (#29787).
#[test]
fn a_valid_index_of_another_face_is_refused_not_followed_to_the_point() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base","name":"BaseFeature"}));
    let top = top_pick(&s, "Base");
    let other =
        s.world_state().unwrap().body("Base").unwrap().body.faces(0.01).unwrap().into_iter().find(|face| json!(face.index) != top["index"]).unwrap();
    let wrong = json!({"body":"Base","index":other.index,"face":top["face"]});
    let error = s.execute("sketch.create", &json!({"plane":wrong})).unwrap_err().to_string();
    let named = format!("face index {} is not the face at", other.index);
    assert!(error.contains(&named) && error.contains(&format!("which is on face {} of Base", top["index"])), "{error}");
    assert!(!error.contains("no longer exists"), "{error}");
}

/// A point 0.3 mm from the edge two faces share, on a 100 mm block, is on its own face: the
/// faces holding a point are those within the model tolerance (0.01 mm here), not within a
/// hundredth of the body's size.
#[test]
fn a_point_near_an_edge_resolves_to_its_own_face() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":100,"width":100,"height":100,"body_name":"Block","name":"BlockFeature"}));
    for (point, normal) in [([99.7, 50.0, 100.0], Vec3::Z), ([100.0, 50.0, 99.7], Vec3::X)] {
        let id = run(&mut s, "sketch.create", json!({"plane":{"face":point,"fixed":true}}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        let plane = s.model.state().sketch(id).unwrap().plane;
        assert!(plane.normal().dot(normal) > 1.0 - 1e-9, "{point:?}: {plane:?}");
    }
}

/// A body in a component that is moved and turned is picked by a point in world coordinates.
#[test]
fn a_face_of_a_moved_and_turned_component_is_picked_by_its_world_point() {
    let mut s = Session::default();
    let part = run(&mut s, "component.create", json!({"name":"Part","parent":0,"grounded":false}));
    run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"}));
    run(&mut s, "occurrence.move", json!({"occurrence":part["occurrence"],"translate":[100,20,30],"axis":[0,0,1],"angle":"90 deg"}));
    run(&mut s, "component.activate", json!({"component":0}));
    let pick = top_pick(&s, "Base");
    assert!(pick["face"][2].as_f64().unwrap() > 39.0, "the pick is in world coordinates: {pick}");
    for plane in [json!({"face":pick["face"]}), pick] {
        let id = run(&mut s, "sketch.create", json!({"plane":plane,"project_edges":false}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.finish", json!({}));
        let plane = s.model.state().sketch(id).unwrap().plane;
        assert!((plane.origin.z - 40.0).abs() < 1e-6 && plane.normal().z > 1.0 - 1e-9, "{plane:?}");
    }
}

/// A sphere resting on a box's top touches it at one point, and the point is on both bodies. With
/// no body or index given, the box's plane face is the one chosen: the sphere's face is refused
/// (it is curved), and the search goes on to the box. The flat-needs-fixed refusal is not reached
/// here: no buildable face reaches it.
#[test]
fn a_point_where_bodies_touch_picks_the_flat_face_of_the_other_body() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0],"body_name":"B"}));
    run(&mut s, "solid.sphere", json!({"radius":2,"center":[10,10,12],"operation":"new","body_name":"A"}));
    let id = run(&mut s, "sketch.create", json!({"plane":{"face":[10,10,10]}}))["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    assert!((plane.origin.z - 10.0).abs() < 1e-6 && plane.normal().z > 1.0 - 1e-9, "{plane:?}");
}

/// #5054: a flat face of a surface body holds a sketch as a solid's flat face does. A Patch on a
/// sketch, a Boundary Surface through a loop of four lines, and a Patch over a loop of a box's
/// edges each lie at height `h`; a sketch picked by a point on the face attaches to it exactly, an
/// extrude of a circle of radius 4 from it is a cylinder of 16π × 6 mm³ standing on the face, and
/// when `h` moves the first two the sketch and the cylinder follow the face, after a reopen too.
#[test]
fn a_flat_face_of_a_surface_body_holds_a_sketch_that_follows_it() {
    type Build = fn(&mut Session);
    let on_plane = |s: &mut Session| {
        run(s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
        run(s, "construct.plane.offset", json!({"base": "XY", "offset": "h", "name": "P"}));
        run(s, "sketch.create", json!({"plane": "P", "name": "Loop"}));
    };
    let patch: Build = |s| {
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "Loop", "body_name": "Sheet"}));
    };
    let boundary: Build = |s| {
        let mut curves = Vec::new();
        for [a, b] in [[[0, 0], [20, 0]], [[20, 0], [20, 20]], [[20, 20], [0, 20]], [[0, 20], [0, 0]]] {
            curves.push(run(s, "sketch.line", json!({"points": [a, b]}))["created"]["curves"][0].clone());
        }
        run(s, "surface.boundary", json!({"curves": curves, "body_name": "Sheet"}));
    };
    let edges: Build = |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Box"}));
        run(s, "face.delete", json!({"faces": [[10, 10, 5]], "heal": false}));
        let rim = json!([[10, 0, 5], [20, 10, 5], [10, 20, 5], [0, 10, 5]]);
        run(s, "surface.patch", json!({"edges": rim, "body": "Box", "body_name": "Sheet"}));
    };
    for (kind, build, moves) in [("patch", patch, true), ("boundary", boundary, true), ("edges", edges, false)] {
        let mut s = Session::default();
        if moves {
            on_plane(&mut s);
        }
        build(&mut s);
        let made =
            s.execute("sketch.create", &json!({"plane": {"face": [10, 10, 5]}, "name": "OnSheet"})).unwrap_or_else(|error| panic!("{kind}: {error}"));
        assert_eq!(made["attachment"], json!("exact_face"), "{kind}: {made}");
        let id = made["sketch"].as_u64().unwrap();
        let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(id).unwrap().kind else { panic!("not a sketch") };
        assert!(super::anchor(plane).is_some(), "{kind}: a durable attachment");
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": id, "distance": 6, "operation": "new", "body_name": "Boss"}));
        let boss = |s: &mut Session| {
            let volume = run(s, "inspect.measure", json!({"bodies": ["Boss"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
            let bounds = s.world_state().unwrap().body("Boss").unwrap().mesh().bounds();
            (volume, bounds.min.z, bounds.max.z)
        };
        let want = 16.0 * std::f64::consts::PI * 6.0;
        // The loop of edges is picked by points at the box's first height: that patch stays where it is.
        let heights: &[(Option<&str>, f64)] = if moves { &[(None, 5.0), (Some("12 mm"), 12.0)] } else { &[(None, 5.0)] };
        let last = heights.last().map_or(5.0, |(_, at)| *at);
        for &(h, at) in heights {
            if let Some(h) = h {
                run(&mut s, "parameters.change", json!({"name": "h", "expression": h}));
            }
            assert_eq!(s.model.result(id).unwrap().error, None, "{kind} at {at}");
            let sketch = s.model.state().sketch(id).unwrap().plane;
            assert!((sketch.origin.z - at).abs() < 1e-6 && sketch.normal().z.abs() > 1. - 1e-9, "{kind} at {at}: {sketch:?}");
            let (volume, low, high) = boss(&mut s);
            assert!((volume - want).abs() < 1e-3 * want, "{kind} at {at}: {volume} vs {want}");
            let (below, above) = if sketch.normal().z > 0. { (at, at + 6.) } else { (at - 6., at) };
            assert!((low - below).abs() < 1e-6 && (high - above).abs() < 1e-6, "{kind} at {at}: {low}..{high}");
        }
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(reopened.model.result(id).unwrap().error.is_none(), "{kind}: reopened");
        let (volume, low, high) = boss(&mut reopened);
        assert!(
            (volume - want).abs() < 1e-3 * want && ((low - last).abs() < 1e-6 || (high - last).abs() < 1e-6),
            "{kind}: reopened {volume} {low}..{high}"
        );
    }
}

/// The volume of a body from its exact faces.
fn exact_volume(s: &Session, body: &str) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body(body).unwrap_or_else(|| panic!("no body {body}")).body).unwrap().volume
}

/// A sketch on `pick`, a circle of radius `r` about the world point `at` (on the face) on it,
/// extruded `distance` along the sketch's normal as `operation`. The sketch's attachment.
fn circle_on_face(s: &mut Session, pick: Value, at: Vec3, r: f64, distance: f64, operation: &str) -> Value {
    let made = run(s, "sketch.create", json!({"plane": pick, "project_edges": false}));
    let id = made["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    let local = [(at - plane.origin).dot(plane.x), (at - plane.origin).dot(plane.y)];
    run(s, "sketch.circle.center", json!({"center": local, "radius": r}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": id, "distance": distance, "operation": operation}));
    made["attachment"].clone()
}

/// A pick of the flat face of `body` with outward normal `normal` through `point` (by the point).
fn face_at(s: &Session, body: &str, normal: Vec3, point: Vec3) -> Value {
    assert!(
        flat_faces(s).iter().any(|(b, _, p, n)| b == body && n.dot(normal) > 1. - 1e-9 && (*p - point).dot(normal).abs() < 1e-6),
        "no flat face of {body} at {point:?} facing {normal:?}"
    );
    json!({"face": [point.x, point.y, point.z]})
}

/// A stepped profile with an edge on the axis, revolved a full turn about Z, gives one whole
/// planar face (a disc or an annulus) for each profile edge square to the axis. Create Sketch
/// refused the shoulder annulus, "the selected planar face no longer exists" (#4732, and #9944,
/// which the triage grouped with it: a non-rectangular profile revolved, then a sketch on a
/// flat face), because the revolve left it in three sectors that were not exact planes. After
/// one sketch and extrude on a flat face of the revolved body, another flat face still takes a
/// sketch (#10781: only the first face could be sketched on after a revolve).
///
/// Profiles on XZ, whose second axis points down (so the steps are at negative z):
/// - (0,0) (30,0) (30,15) (10,15) (10,25) (0,25): discs r 30 at z = 0 and r 10 at z = -25, the
///   annulus r 10..30 at z = -15; volume π (30² · 15 + 10² · 10) = 14500π.
/// - (0,0) (65,0) (65,-15) (50,-15) (50,-5) (0,-5), the reporter's ring: discs r 65 at z = 0
///   and r 50 at z = 5, the annulus r 50..65 at z = 15; volume π (65² · 5 + (65² - 50²) · 10) =
///   38375π.
///
/// The second part sketches a circle of radius 2 on the outer disc at r = 20 (inside every
/// face), joins it 5 mm out (+20π), then sketches on the annulus and cuts the same circle 5 mm in
/// (-20π): both attach to their faces, and the body changes by those exact volumes.
#[test]
fn every_flat_face_of_a_profile_revolved_about_an_edge_on_its_axis_takes_a_sketch() {
    use std::f64::consts::PI;
    let dir = std::env::temp_dir().join(format!("solidcraft-revolved-faces-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let profiles: [(&str, Value, f64, f64, f64, f64); 2] = [
        ("shoulder", json!([[0, 0], [30, 0], [30, 15], [10, 15], [10, 25], [0, 25]]), 14500.0 * PI, 0.0, -15.0, 20.0),
        ("ring", json!([[0, 0], [65, 0], [65, -15], [50, -15], [50, -5], [0, -5]]), 38375.0 * PI, 0.0, 15.0, 57.5),
    ];
    for (label, points, volume, disc_z, annulus_z, annulus_r) in profiles {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XZ"}));
        run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.revolve", json!({"axis": "Z", "body_name": "Turned"}));
        let got = exact_volume(&s, "Turned");
        assert!((got - volume).abs() < 1e-6 * volume, "{label}: {got} vs {volume}");
        assert_eq!(flat_faces(&s).len(), 3, "{label}: each square edge is one whole flat face: {:?}", flat_faces(&s));
        assert_eq!(sketch_and_extrude_on_every_flat_face(&s, &dir, label), 3, "{label}");

        // One face after another on the same body (#10781).
        let up = if annulus_z < disc_z { Vec3::Z } else { -Vec3::Z };
        let on_disc = Vec3::new(20.0, 0.0, disc_z);
        let pick = face_at(&s, "Turned", up, on_disc);
        let attached = circle_on_face(&mut s, pick, on_disc, 2.0, 5.0, "join");
        assert_eq!(attached, json!("exact_face"), "{label}: the outer disc");
        let joined = exact_volume(&s, "Turned");
        assert!((joined - volume - 20.0 * PI).abs() < 1e-6 * volume, "{label}: {joined}");
        let on_annulus = Vec3::new(annulus_r, 0.0, annulus_z);
        let pick = face_at(&s, "Turned", -up, on_annulus);
        let attached = circle_on_face(&mut s, pick, on_annulus, 2.0, -5.0, "cut");
        assert_eq!(attached, json!("exact_face"), "{label}: the annulus after the join");
        let cut = exact_volume(&s, "Turned");
        assert!((cut - volume).abs() < 1e-6 * volume, "{label}: {cut}");
        assert!(timeline_errors(&s).is_empty(), "{label}: {:?}", timeline_errors(&s));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #2505, as reported in inches: two concentric circles of 4.25 and 6.25 in, the ring between
/// them extruded 0.75 in; the centre disc of the same sketch extruded 0.125 in and joined; a
/// sketch on the bottom with a concentric 1.5 in circle cut through all (here 0.75 in deep, the
/// part's full height). Create Sketch on the top
/// of the centre portion (the annulus from 0.75 in to 2.125 in radius at z = 0.125 in) was
/// refused, "this face can't keep an attachment". Every flat face of the result (the bottom,
/// the ring's top and the centre's top) takes an attached sketch now. The body is
/// π ((79.375² - 53.975²) · 19.05 + (53.975² - 19.05²) · 3.175) mm³ (radii and heights in mm).
#[test]
fn the_top_of_a_ring_parts_thin_centre_takes_a_sketch_after_a_cut_through_all() {
    use std::f64::consts::PI;
    let inch = 25.4;
    let (outer, inner, hole) = (3.125 * inch, 2.125 * inch, 0.75 * inch);
    let (ring_h, centre_h) = (0.75 * inch, 0.125 * inch);
    let mut s = Session::default();
    let base = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": inner}));
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": outer}));
    run(&mut s, "sketch.finish", json!({}));
    let ring_at = (inner + outer) / 2.0;
    run(&mut s, "solid.extrude", json!({"sketch": base, "profiles": [{"point": [ring_at, 0]}], "distance": ring_h, "body_name": "Part"}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": base, "profiles": [{"point": [0, 0]}], "distance": centre_h, "operation": "join", "targets": ["Part"]}),
    );
    let pick = face_at(&s, "Part", -Vec3::Z, Vec3::new(0.0, 0.0, 0.0));
    let bottom = run(&mut s, "sketch.create", json!({"plane": pick, "project_edges": false}));
    let id = bottom["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    let centre = [(Vec3::ZERO - plane.origin).dot(plane.x), (Vec3::ZERO - plane.origin).dot(plane.y)];
    run(&mut s, "sketch.circle.center", json!({"center": centre, "radius": hole}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": id, "distance": ring_h, "direction": "negative", "operation": "cut", "targets": ["Part"]}));
    let volume = PI * ((outer * outer - inner * inner) * ring_h + (inner * inner - hole * hole) * centre_h);
    let got = exact_volume(&s, "Part");
    assert!((got - volume).abs() < 1e-6 * volume, "{got} vs {volume}");
    let top = face_at(&s, "Part", Vec3::Z, Vec3::new(1.5 * inch, 0.0, centre_h));
    let made = run(&mut s, "sketch.create", json!({"plane": top}));
    assert_eq!(made["attachment"], json!("exact_face"), "{made}");
    run(&mut s, "sketch.finish", json!({}));
    let dir = std::env::temp_dir().join(format!("solidcraft-2505-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The bottom, the ring's top and the centre's top (the bottom may stay in two coplanar pieces).
    assert!(sketch_and_extrude_on_every_flat_face(&s, &dir, "ring-part") >= 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// #13250: a 60 x 60 x 10 plate with a 4 mm hole cut from its top, the hole mirrored across XZ,
/// and a modeled M4 thread in each hole. Create Sketch on the plate's top was refused, "this face
/// can't keep an attachment". It attaches now, and a 1 mm square on it, well clear of the holes,
/// extrudes 1 mm out of it: the body grows by exactly 1 mm³.
#[test]
fn the_top_of_a_plate_with_two_modeled_threaded_holes_takes_a_sketch() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [-30, -30, 0], "length": 60, "width": 60, "height": 10, "body_name": "Plate"}));
    let hole = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 10}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.circle.center", json!({"center": [15, 15], "diameter": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(
        &mut s,
        "solid.extrude",
        json!({"sketch": hole, "distance": 10, "direction": "negative", "operation": "cut", "targets": ["Plate"], "name": "Hole"}),
    );
    run(&mut s, "solid.mirror", json!({"features": ["Hole"], "plane": "XZ"}));
    for y in [15.0, -15.0] {
        run(&mut s, "solid.thread", json!({"face": [17, y, 5], "designation": "M4", "modeled": true}));
    }
    assert!(timeline_errors(&s).is_empty(), "{:?}", timeline_errors(&s));
    let before = exact_volume(&s, "Plate");
    let pick = face_at(&s, "Plate", Vec3::Z, Vec3::new(-15.0, 0.0, 10.0));
    let made = run(&mut s, "sketch.create", json!({"plane": pick, "project_edges": false}));
    assert_eq!(made["attachment"], json!("exact_face"), "{made}");
    let id = made["sketch"].as_u64().unwrap();
    let plane = s.model.state().sketch(id).unwrap().plane;
    let at = [(Vec3::new(-15.0, 0.0, 10.0) - plane.origin).dot(plane.x), (Vec3::new(-15.0, 0.0, 10.0) - plane.origin).dot(plane.y)];
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [at[0] - 0.5, at[1] - 0.5], "p1": [at[0] + 0.5, at[1] + 0.5]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": id, "distance": 1, "operation": "join", "targets": ["Plate"]}));
    let after = exact_volume(&s, "Plate");
    assert!((after - before - 1.0).abs() < 1e-6, "{before} -> {after}");
    assert!(timeline_errors(&s).is_empty(), "{:?}", timeline_errors(&s));
}

/// #17638: a disc of radius 20 extruded 30, with a Hole at the centre of its top carrying a
/// modeled M8 thread (20 deep, or through all). Create Sketch on the top was refused, "this face
/// can't keep an attachment". It attaches now, and a 1 mm square on it, clear of the hole,
/// extrudes 1 mm out of it: the body grows by exactly 1 mm³.
#[test]
fn the_top_of_a_disc_with_a_modeled_threaded_hole_takes_a_sketch() {
    for extent in [json!({"depth": 20}), json!({"through_all": true})] {
        let mut s = Session::default();
        let disc = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": disc, "distance": 30, "body_name": "Disc"}));
        let mut hole = json!({"position": [0, 0, 30], "thread": "M8", "modeled": true});
        hole.as_object_mut().unwrap().extend(extent.as_object().unwrap().clone());
        run(&mut s, "solid.hole", hole);
        assert!(timeline_errors(&s).is_empty(), "{extent}: {:?}", timeline_errors(&s));
        let before = exact_volume(&s, "Disc");
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": [12, 0, 30]}, "project_edges": false}));
        assert_eq!(made["attachment"], json!("exact_face"), "{extent}: {made}");
        let id = made["sketch"].as_u64().unwrap();
        let plane = s.model.state().sketch(id).unwrap().plane;
        let at = [(Vec3::new(12.0, 0.0, 30.0) - plane.origin).dot(plane.x), (Vec3::new(12.0, 0.0, 30.0) - plane.origin).dot(plane.y)];
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [at[0] - 0.5, at[1] - 0.5], "p1": [at[0] + 0.5, at[1] + 0.5]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": id, "distance": 1, "operation": "join", "targets": ["Disc"]}));
        let after = exact_volume(&s, "Disc");
        assert!((after - before - 1.0).abs() < 1e-6, "{extent}: {before} -> {after}");
        assert!(timeline_errors(&s).is_empty(), "{extent}: {:?}", timeline_errors(&s));
    }
}

/// #29481: a block 60 x 40 x 30 with a notch 15 wide, 15 tall and 2 deep cut in its side, the
/// inside edge under the notch's ceiling chamfered wider than that ceiling is deep: by 2.5, and by
/// two distances. The chamfer is clipped at the block's side, and the whole body then forgot where
/// its faces came from: Create Sketch on the notch's faces and the chamfer was refused, "this face
/// can't keep an attachment". Every flat face takes an attached sketch now: the block's six, the
/// notch's back, floor and two ends, and the chamfer. The chamfer adds, over the notch's 15, its
/// triangle less the part past the block's side: `2.5^2 / 2 - 0.5^2 / 2 = 3` by 2.5.
#[test]
fn every_flat_face_takes_a_sketch_after_a_chamfer_wider_than_the_face_beside_it() {
    let dir = std::env::temp_dir().join(format!("solidcraft-29481-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (label, sizes) in [("equal", json!({"distance": 2.5})), ("two", json!({"distance": 2.5, "distance2": 4}))] {
        let mut s = Session::default();
        let block = run(&mut s, "sketch.create", json!({"plane": "XY"}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": block, "distance": 30, "body_name": "Part"}));
        let notch = run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 5}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [20, 38], "p1": [35, 50]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": notch, "distance": 15, "operation": "cut", "targets": ["Part"]}));
        let mut chamfer = json!({"edges": [[27.5, 38, 20]]});
        chamfer.as_object_mut().unwrap().extend(sizes.as_object().unwrap().clone());
        run(&mut s, "solid.chamfer", chamfer);
        assert!(timeline_errors(&s).is_empty(), "{label}: {:?}", timeline_errors(&s));
        if label == "equal" {
            let (got, want) = (exact_volume(&s, "Part"), 60.0 * 40.0 * 30.0 - 15.0 * 15.0 * 2.0 + 15.0 * 3.0);
            assert!((got - want).abs() < 1e-6, "{got} vs {want}");
        }
        assert_eq!(sketch_and_extrude_on_every_flat_face(&s, &dir, label), 11, "{label}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Refs #2351: after a boss splits the ring boundary, picks at other azimuths
/// must still find the same planar annulus (the comment's #4732 construction).
#[test]
fn raised_ring_accepts_sketches_around_its_circumference_after_a_boss() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane":"XZ","name":"Profile"}));
    run(&mut s, "sketch.line", json!({"points":[[0,0],[65,0],[65,-15],[50,-15],[50,-5],[0,-5]],"closed":true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.revolve", json!({"axis":"Z","body_name":"Body1"}));
    run(&mut s, "sketch.create", json!({"plane":{"face":[60,0,15]},"name":"OnRing"}));
    run(&mut s, "sketch.circle.center", json!({"center":[57.5,0],"radius":2}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch":"OnRing","distance":5,"operation":"join"}));
    for point in [[-30, 52, 15], [-30, -52, 15], [0, 60, 15], [-60, 0, 15], [0, -60, 15], [60, 0, 15]] {
        let made = run(&mut s, "sketch.create", json!({"plane":{"face":point}}));
        assert_eq!(made["attachment"], json!("exact_face"), "{point:?}: {made}");
        let id = made["sketch"].as_u64().unwrap();
        let plane = s.model.state().sketch(id).unwrap().plane;
        assert!((plane.origin.z - 15.0).abs() < 1e-6, "{point:?}: {plane:?}");
        assert!(plane.normal().dot(Vec3::Z) > 0.999, "{point:?}: {plane:?}");
        run(&mut s, "sketch.finish", json!({}));
    }
    // Disc r65 x 5 + annulus r50..65 x 10 + boss r2 x 5.
    let expected = std::f64::consts::PI
        * (cad_geom::det::powi(65.0_f64, 2) * 5.0 + (cad_geom::det::powi(65.0_f64, 2) - cad_geom::det::powi(50.0_f64, 2)) * 10.0 + 4.0 * 5.0);
    assert!((exact_volume(&s, "Body1") - expected).abs() < 1e-6 * expected);
    let measured = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(measured["bodies"][0]["closed"], json!(true));
    assert!(timeline_errors(&s).is_empty());
}

/// A face pick two flat faces hold names what holds it and the way out, instead of "face point is
/// ambiguous; pick an exact body and face index", which named neither. The halves of a split both
/// hold the cut face: the refusal names them, and the pick with `body` and `index` sketches on
/// one. A point on a box's edge is on two faces of one body: the refusal says to pick inside one.
#[test]
fn a_face_pick_two_faces_hold_names_them() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 27, "width": 35, "height": 11, "operation": "new"}));
    run(&mut s, "solid.split_body", json!({"body": "Body1", "plane": {"origin": [10, 0, 0], "normal": [1, 0, 0]}}));
    let error = s.execute("sketch.create", &json!({"plane": {"face": [10, 17.5, 5.5]}})).unwrap_err().to_string();
    assert!(
        error.contains("the face pick [10, 17.5, 5.5] is ambiguous: it is on a face of Body1")
            && error.contains("Body1 (1)")
            && error.contains("`body` and face `index`"),
        "{error}"
    );
    let world = s.world_state().unwrap();
    let half = world.body("Body1 (1)").unwrap();
    let cut = half.body.faces(0.01).unwrap().into_iter().find(|face| (face.centroid.x - 10.).abs() < 1e-6).unwrap().index;
    run(&mut s, "sketch.create", json!({"plane": {"face": [10, 17.5, 5.5], "body": "Body1 (1)", "index": cut}}));
    let error = s.execute("sketch.create", &json!({"plane": {"face": [27, 0, 5.5]}})).unwrap_err().to_string();
    assert!(
        error.contains("the face pick [27, 0, 5.5] is ambiguous: it is on two faces of Body1")
            && error.contains("where they meet; pick a point inside"),
        "{error}"
    );
}

/// A sketch on an extrude's end face kept its face when the extrude was drafted later: the
/// certificate it was attached with is made for straight extrudes only, so the draft lost it and
/// the sketch, its projected outline and everything built on it failed.
#[test]
fn a_sketch_on_an_extrudes_end_face_stays_when_the_extrude_gains_a_draft() {
    let (a, b, h) = (10.0_f64, 6.0_f64, 5.0_f64);
    let t = 0.176_326_980_708_464_97_f64; // tan 10 degrees
    // The drafted pad: the section grows by 2 * t each way along the height.
    let drafted = a * b * h + (a + b) * t * h * h + 4.0 * t * t * h * h * h / 3.0;
    for project_edges in [true, false] {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY","name":"Outline"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[a,b]}));
        run(&mut s, "sketch.finish", json!({}));
        let pad = json!({"sketch":"Outline","distance":h,"name":"Pad","body_name":"Block"});
        run(&mut s, "solid.extrude", pad.clone());
        let pick = top_pick(&s, "Block");
        let id = run(&mut s, "sketch.create", json!({"name":"Badge sketch","plane":pick,"project_edges":project_edges}))["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.rectangle.two_point", json!({"p0":[1,1],"p1":[3,3]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch":id,"distance":2,"operation":"join","name":"Badge"}));
        let mut drafted_pad = pad;
        drafted_pad["taper"] = json!("10 deg");
        run(&mut s, "timeline.redefine", json!({"feature":"Pad","command":"solid.extrude","params":drafted_pad}));
        let volume = |s: &Session| solidcraft_kernel::measure(&s.model.state().body("Block").unwrap().body).unwrap().volume;
        let failing = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
        assert!(failing(&s).is_empty(), "project_edges {project_edges}: {:?}", failing(&s));
        assert!((s.model.state().sketch(id).unwrap().plane.origin.z - h).abs() < 1e-6);
        // The 2 x 2 x 2 badge stands on the drafted pad's top face.
        assert!((volume(&s) - (drafted + 8.0)).abs() < 1e-6, "project_edges {project_edges}: {} against {}", volume(&s), drafted + 8.0);
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!(failing(&reopened).is_empty(), "reopened: {:?}", failing(&reopened));
    }
}

/// #3484: a rectangle swept along a path with a right-angle corner has flat side walls; a sketch
/// can be created on them (they are exact planes, like those of a straight sweep).
#[test]
fn sketch_on_a_flat_wall_of_a_cornered_sweep() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Q"}));
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [30, 15]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "P"}));
    // The XZ sketch's y runs down world Z: 100 up, then 100 along +X.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, -100], [100, -100]], "ids": ["up", "across"]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.sweep", json!({"sketch": "Q", "path_sketch": "P", "path": ["up", "across"], "operation": "new", "body_name": "Tube"}));
    // Walls of the first leg (normal -Y, +X) and of the second (underside, -Y), one point each.
    for point in [[0.0, -15.0, 50.0], [30.0, 0.0, 50.0], [60.0, -15.0, 85.0]] {
        let r = s.execute("sketch.create", &json!({"plane": {"face": point}})).unwrap_or_else(|e| panic!("{point:?}: {e}"));
        assert_eq!(r["attachment"], "exact_face", "{point:?}: {r}");
        run(&mut s, "sketch.finish", json!({}));
    }
    // A fixed plane on the same wall is accepted by index as well.
    let world = s.world_state().unwrap();
    let body = world.body("Tube").unwrap();
    let wall = body.body.faces(0.01).unwrap().into_iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(-Vec3::Y) > 0.999)).unwrap();
    let pick =
        |fixed: bool| json!({"body": "Tube", "index": wall.index, "face": [wall.centroid.x, wall.centroid.y, wall.centroid.z], "fixed": fixed});
    let (fixed, exact) = (pick(true), pick(false));
    drop(world);
    assert_eq!(run(&mut s, "sketch.create", json!({"plane": fixed}))["attachment"], "fixed");
    run(&mut s, "sketch.finish", json!({}));
    assert_eq!(run(&mut s, "sketch.create", json!({"plane": exact}))["attachment"], "exact_face");
}

/// Checks that a peg 3 mm long stands on the plane through `at` with the outward normal `out`, and
/// that nothing failed; else says what is wrong, with the names of the edges of the sheet `sheet`.
fn peg_stands_on(s: &Session, sheet: &str, at: Vec3, out: Vec3) -> std::result::Result<(), String> {
    let state = s.model.state();
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
    let off = match state.body("Peg").and_then(|peg| peg.body.exact_bounds().ok()) {
        // A round peg's box is centred on the peg, whichever way it leans.
        Some(b) => ((b.min + b.max) * 0.5 - at).dot(out) - 1.5,
        None => f64::INFINITY,
    };
    if failed.is_empty() && off.abs() < 1e-6 {
        return Ok(());
    }
    let sheet = state.body(sheet).unwrap();
    let edges: Vec<_> = solidcraft_doc::naming::edge_names(sheet)
        .into_iter()
        .zip(sheet.body.edge_faces_and_points())
        .map(|(n, (_, p))| (n, p[p.len() / 2]))
        .collect();
    Err(format!("{off} mm off its end, {failed:?}, the sheet's edges {edges:?}"))
}

/// A sheet turned by the parameter `a` about the line y = -10, thickened 2 mm to `Wall`, and a peg
/// on the face at `pick`, `None` when no face is there. `moved`: the sheet is moved 5 mm along the
/// axis first.
fn turned_sheet_with_a_peg(curve: &str, angle: Value, pick: Vec3, moved: bool) -> Option<Session> {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "a", "expression": "90 deg"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[-80, -10], [80, -10]], "construction": true}));
    match curve {
        "c1" => run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 4})),
        _ => run(&mut s, "sketch.line", json!({"points": [[20, 15], [40, 15]]})),
    };
    run(&mut s, "sketch.finish", json!({}));
    let mut turn = json!({"sketch": "Profile", "curves": [curve], "axis": "l1", "body_name": "Tube"});
    for (k, v) in angle.as_object().unwrap() {
        turn[k.as_str()] = v.clone();
    }
    run(&mut s, "surface.revolve", turn);
    let x = if moved { 5.0 } else { 0.0 };
    if moved {
        run(&mut s, "solid.move", json!({"bodies": ["Tube"], "translate": [x, 0, 0]}));
    }
    run(&mut s, "surface.thicken", json!({"bodies": ["Tube"], "thickness": 2, "operation": "new_body", "body_name": "Wall"}));
    let on_face = json!({"plane": {"face": [pick.x + x, pick.y, pick.z]}, "name": "OnEnd", "project_edges": false});
    let made = s.execute("sketch.create", &on_face).ok()?;
    assert_eq!(made["attachment"], "exact_face", "{made}");
    let plane = s.model.state().sketches.iter().find(|k| k.name == "OnEnd").unwrap().plane;
    let at = plane.to_local(Vec3::new(pick.x + x, pick.y, pick.z));
    run(&mut s, "sketch.circle.center", json!({"center": [at.x, at.y], "radius": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnEnd", "distance": 3, "operation": "new", "body_name": "Peg"}));
    Some(s)
}

/// #43236: a circle turned 90° as a surface and thickened has two flat ends. Set to 120° (or 60°,
/// 200°), a sketch on the end the angle turns went to the plane of the other, and one on the end
/// that stays failed. Both stay on their end: for a circle and a line, turned to one side, the other,
/// both or evenly, the sheet moved before it is thickened, and after the design is saved and opened
/// again, with its model or without.
///
/// Not a circle's end that is turned to a slant (120°, -30°): the kernel does not find that flat
/// ring flat, so no sketch goes on it, by whatever name (#43497). A circle is tested only where
/// the end with the sketch is square to an axis.
#[test]
fn a_sketch_on_an_end_of_a_thickened_turned_sheet_stays_on_that_end() {
    use cad_geom::det::DetMath;
    let axis = Vec3::new(0.0, -10.0, 0.0);
    // On the sheet's end at `turn` degrees; its outward normal, `sign` being the way it is turned to.
    let on = |x: f64, r: f64, turn: f64| {
        let t = turn.to_radians();
        Vec3::new(x, -10.0 + r * t.det_cos(), r * t.det_sin())
    };
    let out = |turn: f64, sign: f64| {
        let t = turn.to_radians();
        Vec3::new(0.0, -t.det_sin(), t.det_cos()) * sign
    };
    // The angle's settings, and where its two ends lie when `a` is that many degrees.
    type Ends = fn(f64) -> [f64; 2];
    let settings: [(Value, Ends); 4] = [
        (json!({"angle": "a"}), |a| [0.0, a]),
        (json!({"angle": "-a"}), |a| [0.0, -a]),
        (json!({"angle": "a", "angle2": "30 deg"}), |a| [-30.0, a]),
        (json!({"angle": "a", "symmetric": true}), |a| [-a / 2.0, a / 2.0]),
    ];
    let mut wrong = Vec::new();
    // In the wall of the thickened tube (outside radius 6 at x = 30) or plate (2 mm off the line).
    for (curve, x, radii) in [("c1", 35.0, [25.0, 25.0]), ("l2", 30.0, [26.0, 24.0])] {
        for (angle, ends) in &settings {
            for end in [0, 1] {
                let square = |a: f64| curve != "c1" || ends(a)[end] % 90.0 == 0.0;
                if !square(90.0) {
                    continue;
                }
                for moved in [false, true] {
                    let start = ends(90.0);
                    let sign = if (start[1] > start[0]) == (end == 1) { 1.0 } else { -1.0 };
                    // The side a line's wall thickens to is not what is tested: take the one that has a face.
                    let mut built = radii.iter().find_map(|r| turned_sheet_with_a_peg(curve, angle.clone(), on(x, *r, start[end]), moved));
                    let what = format!("{curve} {angle} end {end} moved {moved}");
                    let s = built.as_mut().unwrap_or_else(|| panic!("{what}: no face on the end"));
                    if let Err(e) = peg_stands_on(s, "Tube", axis, out(start[end], sign)) {
                        wrong.push(format!("{what}, as made: {e}"));
                    }
                    let saved = s.model.saved(&s.doc).unwrap();
                    let file =
                        solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
                    let (doc, cache) = solidcraft_io::read_design_with_model(&file).unwrap();
                    let mut opened = Session::new(doc.clone());
                    opened.model = solidcraft_doc::Model::adopt(&doc, &cache.unwrap()).unwrap();
                    let mut rebuilt = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
                    for (how, s) in [("edited", s), ("opened with its model", &mut opened), ("opened without", &mut rebuilt)] {
                        for a in [120.0, 60.0, 200.0, 180.0, 270.0, 90.0].into_iter().filter(|a| square(*a)) {
                            run(s, "parameters.change", json!({"name": "a", "expression": format!("{a} deg")}));
                            if let Err(e) = peg_stands_on(s, "Tube", axis, out(ends(a)[end], sign)) {
                                wrong.push(format!("{what}, {how}, a = {a}: {e}"));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// #43236: a line extruded as a surface 30 mm up and thickened, a sketch on its far end. With the
/// direction reversed the far end is at z = -30, and the sketch is there, not on the sketch plane. In
/// a design saved before, the edges keep the numbers they had, by where they lie.
#[test]
fn a_sketch_on_the_far_end_of_a_thickened_extruded_sheet_follows_its_direction() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[-40, 25], [50, 30]]}));
    run(&mut s, "sketch.finish", json!({}));
    let sheet = json!({"sketch": "Profile", "curves": ["l1"], "distance": 30, "body_name": "Sheet", "name": "Up"});
    run(&mut s, "surface.extrude", sheet.clone());
    let edges = |s: &Session| -> Vec<(String, f64)> {
        let state = s.model.state();
        let sheet = state.body("Sheet").unwrap();
        let mut at: Vec<(String, f64)> = solidcraft_doc::naming::edge_names(sheet)
            .into_iter()
            .zip(sheet.body.edge_faces_and_points())
            .map(|(name, (_, p))| (name, (p[0].z + p[p.len() - 1].z) * 0.5))
            .collect();
        at.sort_by(|a, b| a.0.cmp(&b.0));
        at
    };
    let numbers = |s: &Session| edges(s).into_iter().map(|(n, z)| (n.rsplit_once('~').unwrap().1.to_string(), z.round())).collect::<Vec<_>>();
    let named = |z: [f64; 4]| ["1", "2", "3", "4"].iter().map(|n| n.to_string()).zip(z).collect::<Vec<_>>();
    assert_eq!(numbers(&s), named([0.0, 30.0, 15.0, 15.0]), "its start, its end, the lines of its two ends");
    let mut older = solidcraft_doc::Document::clone(&s.doc);
    for feature in &mut older.features {
        feature.sheet_end_order = false;
    }
    let older = Session::new(solidcraft_doc::Document::from_json(&older.to_json()).unwrap());
    // Along x, the longest spread of their middles: one end's line, the two level ones, the other's.
    assert_eq!(numbers(&older), named([15.0, 0.0, 30.0, 15.0]), "saved before");

    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 5, "operation": "new_body", "body_name": "Wall"}));
    let top = s.model.state().body("Wall").unwrap().body.faces(0.01).unwrap();
    let top = top.iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Z) > 0.999)).unwrap().centroid;
    let made = run(&mut s, "sketch.create", json!({"plane": {"face": [top.x, top.y, top.z]}, "name": "OnEnd", "project_edges": false}));
    assert_eq!(made["attachment"], "exact_face", "{made}");
    run(&mut s, "sketch.circle.center", json!({"center": [top.x, top.y], "radius": 1}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnEnd", "distance": 3, "operation": "new", "body_name": "Peg"}));
    assert_eq!(peg_stands_on(&s, "Sheet", Vec3::new(0.0, 0.0, 30.0), Vec3::Z), Ok(()));
    let mut down = sheet;
    down["direction"] = json!("negative");
    run(&mut s, "timeline.redefine", json!({"feature": "Up", "command": "surface.extrude", "params": down}));
    assert_eq!(numbers(&s), named([0.0, -30.0, -15.0, -15.0]), "reversed");
    assert_eq!(peg_stands_on(&s, "Sheet", Vec3::new(0.0, 0.0, -30.0), -Vec3::Z), Ok(()));
}

/// #43236: the numbers of a wall's free edges are the same whichever way the sheet runs, also where
/// the feature doesn't say where it ends: a tapered circle and a circle swept along a line have
/// their start first, their end second and the seam of the round wall last (the end and the seam
/// swapped), and so have the sides of a rectangle tapered with round corners, whose corner walls
/// start at a point. Along a path with a corner, the wall on the first piece has its start first;
/// the one on the second doesn't start at the profile and is numbered by where its edges lie.
#[test]
fn a_tapered_or_swept_sheets_edges_are_numbered_by_what_they_are_in_it() {
    // The number of each free edge of the walls named `stem`, and the height of its ends' middle.
    let numbers = |s: &Session, stem: &str| -> Vec<(String, f64)> {
        let state = s.model.state();
        let sheet = state.body("Sheet").unwrap();
        let names = solidcraft_doc::naming::edge_names(sheet).into_iter().zip(sheet.body.edge_faces_and_points());
        let mut found: Vec<_> = names
            .filter_map(|(name, (_, p))| {
                let number = name.strip_prefix(stem)?.strip_prefix('~')?;
                Some((number.to_string(), ((p[0].z + p[p.len() - 1].z) * 0.5).round()))
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    };
    let at = |z: &[f64]| z.iter().enumerate().map(|(i, z)| ((i + 1).to_string(), *z)).collect::<Vec<_>>();
    let profile = |circle: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        if circle {
            run(&mut s, "sketch.circle.center", json!({"center": [30, 15], "radius": 4}));
        } else {
            run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0], [20, 14], [0, 14]], "closed": true}));
        }
        run(&mut s, "sketch.finish", json!({}));
        s
    };
    // Swept along `path`, drawn on XZ, whose y runs down world Z.
    let swept = |path: Value, pieces: &[&str], turned: Value| {
        let mut s = profile(true);
        run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Path"}));
        run(&mut s, "sketch.line", json!({"points": path}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Profile", "path_sketch": "Path", "path": pieces, "body_name": "Sheet"});
        for (k, v) in turned.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        run(&mut s, "surface.sweep", p);
        s
    };
    for (direction, z) in [("positive", 30.0), ("negative", -30.0)] {
        let mut s = profile(true);
        run(&mut s, "surface.extrude", json!({"sketch": "Profile", "distance": 30, "taper": "5 deg", "direction": direction, "body_name": "Sheet"}));
        assert_eq!(numbers(&s, "F2:side:c1"), at(&[0.0, z, z / 2.0]), "tapered circle, {direction}");

        let mut s = profile(false);
        let walls = json!({"sketch": "Profile", "distance": 30, "taper": "5 deg", "corner": "round", "direction": direction, "body_name": "Sheet"});
        run(&mut s, "surface.extrude", walls);
        for side in ["l1", "l2", "l3", "l4"] {
            assert_eq!(numbers(&s, &format!("F2:side:{side}")), at(&[0.0, z]), "tapered rectangle's {side}, {direction}");
        }

        for turned in [json!({}), json!({"twist": "40 deg"}), json!({"scale": "1.5"})] {
            let s = swept(json!([[30, 0], [30, -z]]), &["l1"], turned.clone());
            assert_eq!(numbers(&s, "F3:side:c1"), at(&[0.0, z, z / 2.0]), "swept to {z}, {turned}");
        }
    }
    let s = swept(json!([[30, 0], [30, -30], [60, -30]]), &["l1", "l2"], json!({}));
    // The corner cuts the first wall's seam at 26 (the circle's radius below the path).
    assert_eq!(numbers(&s, "F3:side:c1#1"), at(&[0.0, 13.0]), "the first piece of a path");
    assert_eq!(numbers(&s, "F3:side:c1#2"), at(&[26.0, 26.0]), "the second piece of a path");

    // Trimmed, the second piece is still numbered by place: its new edge at x = 40 is the first.
    let mut s = s;
    run(&mut s, "surface.trim", json!({"body": "Sheet", "plane": {"origin": [40, 0, 0], "normal": [1, 0, 0]}, "keep": [55, 11, 30]}));
    let state = s.model.state();
    let sheet = state.body("Sheet").unwrap();
    let mut along: Vec<(String, f64)> = solidcraft_doc::naming::edge_names(sheet)
        .into_iter()
        .zip(sheet.body.edge_faces_and_points())
        .map(|(name, (_, p))| (name.rsplit_once('~').unwrap().1.to_string(), ((p[0].x + p[p.len() - 1].x) * 0.5).round()))
        .collect();
    along.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(along, at(&[40.0, 50.0, 60.0]), "the second piece of a path, trimmed");
}

/// #43236: a sheet of two lines run to a point, to the next body or to a slanted face has its start
/// first, its end second and the lines of its two ends last, whichever way it runs. With a second
/// side it starts where that side ends, so a sketch on the end at the object goes along when the
/// object moves (at 10 mm that end was the third by place, at 40 mm the fourth). A trim cuts the
/// line of one end away: the new edge is the last, the others keep their numbers. Pasted, a sheet
/// numbers its edges as the original does.
#[test]
fn a_sheet_run_to_an_object_trimmed_or_pasted_numbers_its_edges_by_what_they_are() {
    let sheet_beside = |others: &dyn Fn(&mut Session), extent: Value| {
        let mut s = Session::default();
        others(&mut s);
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Profile"}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 0], [10, 0]]}));
        run(&mut s, "sketch.line", json!({"points": [[-10, 8], [10, 8]]}));
        run(&mut s, "sketch.finish", json!({}));
        let mut p = json!({"sketch": "Profile", "curves": ["l1", "l2"], "body_name": "Sheet", "name": "Run"});
        for (k, v) in extent.as_object().unwrap() {
            p[k.as_str()] = v.clone();
        }
        run(&mut s, "surface.extrude", p);
        s
    };
    let sheet = |extent: Value| sheet_beside(&|_| {}, extent);
    // The middles (x and z) of the free edges of each wall, in the order of their numbers. A wall
    // that a body cut to length has no curve in its name (`F5:face:0`).
    let middles = |s: &Session| -> Vec<Vec<[f64; 2]>> {
        let state = s.model.state();
        let sheet = state.body("Sheet").unwrap();
        let mut walls = std::collections::BTreeMap::<String, std::collections::BTreeMap<u32, [f64; 2]>>::new();
        for (name, (_, p)) in solidcraft_doc::naming::edge_names(sheet).into_iter().zip(sheet.body.edge_faces_and_points()) {
            let (wall, number) = name.rsplit_once('~').unwrap();
            let middle = (p[0] + p[p.len() - 1]) * 0.5;
            walls.entry(wall.to_string()).or_default().insert(number.parse().unwrap(), [middle.x.round(), middle.z.round()]);
        }
        walls.into_values().map(|wall| wall.into_values().collect()).collect()
    };
    let heights = |s: &Session| -> Vec<Vec<f64>> { middles(s).iter().map(|wall| wall.iter().map(|m| m[1]).collect()).collect() };
    let both = |z: [f64; 4]| vec![z.to_vec(), z.to_vec()];
    for z in [30.0, -30.0] {
        let s = sheet(json!({"to": [0, 0, z]}));
        assert_eq!(heights(&s), both([0.0, z, z / 2.0, z / 2.0]), "to a point at {z}");
    }
    // The second side runs 6 mm the other way.
    for (z, start) in [(10.0, -6.0), (40.0, -6.0), (-20.0, 6.0)] {
        let s = sheet(json!({"to": [0, 0, z], "distance2": 6}));
        let middle = (z + start) / 2.0;
        assert_eq!(heights(&s), both([start, z, middle, middle]), "to a point at {z} and a second side");
    }

    let between = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-20, -20, 30], "length": 40, "width": 40, "height": 2, "body_name": "Lid"}));
        run(s, "solid.box", json!({"corner": [-20, -20, -32], "length": 40, "width": 40, "height": 2, "body_name": "Floor"}));
    };
    for (direction, z) in [("positive", 30.0), ("negative", -30.0)] {
        let s = sheet_beside(&between, json!({"to_next": true, "direction": direction}));
        assert_eq!(heights(&s), both([0.0, z, z / 2.0, z / 2.0]), "to next, {direction}");
    }
    // A cube turned 45 degrees about Y, its upper face on the plane z = x + 70 - sqrt 2.
    let tilted = |s: &mut Session| {
        run(s, "solid.box", json!({"center": [0, 40, 70], "length": 2, "width": 2, "height": 2, "body_name": "Tilted"}));
        run(s, "solid.move", json!({"bodies": ["Tilted"], "axis": [0, 1, 0], "angle": "45 deg", "origin": [0, 40, 70]}));
    };
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let s = sheet_beside(&tilted, json!({"to": [h, 40, 70.0 - h]}));
    let wall = vec![[0.0, 0.0], [0.0, 69.0], [-10.0, 29.0], [10.0, 39.0]];
    assert_eq!(middles(&s), [wall.clone(), wall], "to a slanted face");

    let mut s = sheet(json!({"distance": 30}));
    run(&mut s, "surface.trim", json!({"body": "Sheet", "plane": {"origin": [4, 0, 0], "normal": [1, 0, 0]}, "keep": [0, 0, 15]}));
    let wall = vec![[-3.0, 0.0], [-3.0, 30.0], [-10.0, 15.0], [4.0, 15.0]];
    assert_eq!(middles(&s), [wall.clone(), wall], "trimmed");

    for mark in [true, false] {
        let mut s = sheet(json!({"distance": 30}));
        let mut doc = solidcraft_doc::Document::clone(&s.doc);
        for feature in doc.features.iter_mut().filter(|f| f.name == "Run") {
            assert!(feature.sheet_end_order, "a new sheet has the mark");
            feature.sheet_end_order = mark;
        }
        s = Session::new(solidcraft_doc::Document::from_json(&doc.to_json()).unwrap());
        run(&mut s, "timeline.copy", json!({"features": ["Run"]}));
        let reply = run(&mut s, "timeline.paste", json!({}));
        let pasted = reply["pasted"][0]["name"].as_str().unwrap_or_default().to_string();
        let copy = s.doc.features.iter().find(|f| f.name == pasted).map(|f| f.sheet_end_order);
        assert_eq!(copy, Some(mark), "{reply}");
    }

    let mut s = sheet(json!({"to": [0, 0, 10], "distance2": 5}));
    run(&mut s, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 2, "operation": "new_body", "body_name": "Wall"}));
    let top = s.model.state().body("Wall").unwrap().body.faces(0.01).unwrap();
    let top = top.iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(Vec3::Z) > 0.999)).unwrap().centroid;
    let made = run(&mut s, "sketch.create", json!({"plane": {"face": [top.x, top.y, top.z]}, "name": "OnEnd", "project_edges": false}));
    assert_eq!(made["attachment"], "exact_face", "{made}");
    run(&mut s, "sketch.circle.center", json!({"center": [top.x, top.y], "radius": 0.5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "OnEnd", "distance": 3, "operation": "new", "body_name": "Peg"}));
    assert_eq!(peg_stands_on(&s, "Sheet", Vec3::new(0.0, 0.0, 10.0), Vec3::Z), Ok(()));
    let farther = json!({"sketch": "Profile", "curves": ["l1", "l2"], "to": [0, 0, 40], "distance2": 5, "body_name": "Sheet"});
    run(&mut s, "timeline.redefine", json!({"feature": "Run", "command": "surface.extrude", "params": farther}));
    assert_eq!(peg_stands_on(&s, "Sheet", Vec3::new(0.0, 0.0, 40.0), Vec3::Z), Ok(()));
}
