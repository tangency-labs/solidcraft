use crate::Session;
use cad_geom::det::DetMath;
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

/// Extruding a surface's face with Join to the side the face points to lost that face without a
/// word, and left an open body with no volume (#11296); to the other side it gave the solid. Both
/// give the same block now, 30 x 20 x 11. On a surface with a second wall, square to the first, the
/// block keeps its own faces too: 2300 mm² of block, and of the wall what the block doesn't cover,
/// all 25 x 20 of it on one side and 14 x 20 on the other.
#[test]
fn a_surface_face_extruded_with_join_keeps_its_wall_on_either_side() {
    let extruded = |points: serde_json::Value, curves: serde_json::Value, distance: &str| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.line", json!({"points": points, "ids": curves}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "surface.extrude", json!({"sketch": 1, "curves": curves, "distance": 20}));
        run(
            &mut s,
            "solid.extrude",
            json!({"face": [15, 0, 10], "face_body": "Body1", "distance": distance, "direction": "positive", "operation": "join"}),
        );
        assert!(timeline_errors(&s).is_empty(), "{distance}: {:?}", timeline_errors(&s));
        let r = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(r["bodies"].as_array().unwrap().len(), 1, "{distance}: {r}");
        r["bodies"][0].clone()
    };
    for distance in ["11 mm", "-11 mm"] {
        let block = extruded(json!([[0, 0], [30, 0]]), json!(["l1"]), distance);
        assert_eq!(block["faces"], 6, "{distance}: {block}");
        assert_eq!(block["closed"], true, "{distance}: {block}");
        assert!((block["volume_mm3"].as_f64().unwrap() - 6600.0).abs() < 1e-6, "{distance}: {block}");
    }
    for (distance, area) in [("11 mm", 2300.0 + 500.0), ("-11 mm", 2300.0 + 280.0)] {
        let bent = extruded(json!([[0, 0], [30, 0], [30, 25]]), json!(["l1", "l2"]), distance);
        assert!((bent["area_mm2"].as_f64().unwrap() - area).abs() < 1e-6, "{distance}: {bent}");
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

/// A flat face of a Boundary Surface through a curve network holds a sketch as a Patch's does. Its
/// face was named from geometry, so Create Sketch refused it ("its history can't tell it apart from
/// other faces"). Three networks lie at height `h` over the square 0..20: four lines of a loop
/// (two each way), two parallel lines the same way (the surface between them), and the four
/// edges round a box's open top. Each face keeps the name it had, `F<feature>:face:0`, now exact; a
/// sketch picked by a point on it attaches to it, an extrude of a circle of radius 4 from it is a
/// cylinder of 16π × 6 mm³ standing on the face, and when `h` moves from 5 to 12 mm the sketch
/// and the cylinder follow the face, after a reopen too. The box's edges are picked by points at
/// its first height, so that network is checked where it is.
#[test]
fn a_flat_face_of_a_boundary_surface_through_a_curve_network_holds_a_sketch_that_follows_it() {
    type Build = fn(&mut Session) -> Value;
    fn loop_of_four(s: &mut Session) {
        for [a, b] in [[[0, 0], [20, 0]], [[20, 0], [20, 20]], [[20, 20], [0, 20]], [[0, 20], [0, 0]]] {
            run(s, "sketch.line", json!({"points": [a, b]}));
        }
        run(s, "sketch.finish", json!({}));
    }
    let four: Build = |s| {
        loop_of_four(s);
        run(s, "surface.boundary", json!({"sketch": "Loop", "u": ["l1", "l3"], "v": ["l2", "l4"], "body_name": "Sheet"}))
    };
    let two: Build = |s| {
        run(s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
        run(s, "sketch.line", json!({"points": [[0, 20], [20, 20]]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.boundary", json!({"sketch": "Loop", "u": ["l1", "l2"], "body_name": "Sheet"}))
    };
    let edges: Build = |s| {
        run(s, "solid.box", json!({"length": 20, "width": 20, "height": 5, "body_name": "Box"}));
        run(s, "face.delete", json!({"faces": [[10, 10, 5]], "heal": false}));
        let side = |at: [i32; 3]| json!({"body": "Box", "edges": [at]});
        let (u, v) = ([side([10, 0, 5]), side([10, 20, 5])], [side([0, 10, 5]), side([20, 10, 5])]);
        run(s, "surface.boundary", json!({"u": u, "v": v, "body_name": "Sheet"}))
    };
    for (kind, build, moves) in [("four curves", four, true), ("two curves", two, true), ("box edges", edges, false)] {
        let mut s = Session::default();
        if moves {
            run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
            run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "h", "name": "P"}));
            run(&mut s, "sketch.create", json!({"plane": "P", "name": "Loop"}));
        }
        let network = build(&mut s)["feature"].as_u64().unwrap();
        let faces = run(&mut s, "model.faces", json!({"body": "Sheet"}));
        assert_eq!(faces["faces"][0]["name"], json!(format!("F{network}:face:0")), "{kind}: {faces}");
        assert_eq!(faces["faces"][0]["exact"], json!(true), "{kind}: {faces}");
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

/// #20633: the faces of a stitched body keep the names they had on the surfaces it was sewn from,
/// so its flat top (z = `h`) holds a sketch. A tube of 20 x 30 walls and its two ends are sewn, as a
/// solid and kept a surface; an extrude of a circle of radius 4 from the top is a cylinder of
/// 16π × 6 mm³ standing on it, and both follow when `h` goes from 5 to 12, after a reopen too.
#[test]
fn a_flat_face_of_a_stitched_body_holds_a_sketch_that_follows_it() {
    for stays_surface in [false, true] {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "h", "expression": "5 mm"}));
        run(&mut s, "construct.plane.offset", json!({"base": "XY", "offset": "h", "name": "P"}));
        for (plane, name) in [("XY", "Low"), ("P", "High")] {
            run(&mut s, "sketch.create", json!({"plane": plane, "name": name}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 30]}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "surface.extrude", json!({"sketch": "Low", "distance": "h", "body_name": "Walls"}));
        run(&mut s, "surface.patch", json!({"sketch": "Low", "body_name": "Floor"}));
        run(&mut s, "surface.patch", json!({"sketch": "High", "body_name": "Roof"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["Walls", "Floor", "Roof"], "stays_surface": stays_surface}));
        let faces = run(&mut s, "model.faces", json!({"body": "Walls"}));
        let faces = faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().clone();
        assert_eq!(faces.len(), 6, "{faces:?}");
        assert!(faces.iter().all(|f| f["exact"] == json!(true)), "stays_surface {stays_surface}: {faces:?}");
        let made = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 15, 5]}, "name": "OnTop", "project_edges": false}));
        assert_eq!(made["attachment"], json!("exact_face"), "stays_surface {stays_surface}: {made}");
        let id = made["sketch"].as_u64().unwrap();
        run(&mut s, "sketch.circle.center", json!({"center": [10, 10], "radius": 4}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": id, "distance": 6, "operation": "new", "body_name": "Boss"}));
        let check = |s: &Session, at: f64, when: &str| {
            let when = format!("stays_surface {stays_surface}, {when}");
            assert_eq!(s.model.result(id).unwrap().error, None, "{when}");
            let plane = s.model.state().sketch(id).unwrap().plane;
            assert!((plane.origin.z - at).abs() < 1e-6 && plane.normal().z.abs() > 1.0 - 1e-9, "{when}: {plane:?}");
            let want = 16.0 * std::f64::consts::PI * 6.0;
            assert!((exact_volume(s, "Boss") - want).abs() < 1e-6 * want, "{when}: {}", exact_volume(s, "Boss"));
            let bounds = s.world_state().unwrap().body("Boss").unwrap().mesh().bounds();
            assert!((bounds.min.z - at).abs() < 1e-6 || (bounds.max.z - at).abs() < 1e-6, "{when}: {bounds:?}");
        };
        check(&s, 5.0, "h = 5");
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "12 mm"}));
        check(&s, 12.0, "h = 12");
        let reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check(&reopened, 12.0, "reopened");
    }
}

/// #20633: before a Stitch kept its history, a curved face it could not trace by geometry was named
/// by its place in the result (`F<stitch>:face:<k>`). A design saved with such names builds as it
/// did: a tube of radius 10 and height 10 sewn to its two ends, its wall moved out by 2 (radius
/// 12: 1440π mm³), or hollowed to a wall of 1 with the top open (1000π - 81 · 9π = 271π) and its
/// inner and outer bottom edges chamfered, both named after the round wall.
#[test]
fn a_stitched_face_is_still_found_by_the_name_an_older_design_saved() {
    let pi = std::f64::consts::PI;
    let offset = [("solid.offset_face", json!({"faces": [[10, 0, 5]], "distance": 2, "body": "Walls"}))].to_vec();
    let edges = [
        ("solid.shell", json!({"faces": [[0, 0, 10]], "thickness": 1, "body": "Walls"})),
        ("solid.chamfer", json!({"edges": [[9, 0, 1]], "distance": 0.5, "body": "Walls"})),
        ("solid.chamfer", json!({"edges": [[10, 0, 0]], "distance": 0.5, "body": "Walls"})),
    ]
    .to_vec();
    // A ring of a right triangle with legs d = 0.5 has its centroid d / 3 inside the edge's radius r:
    // 2π (r - d / 3) · d² / 2. The inner one is added, the outer one taken away.
    let ring = |r: f64| 2.0 * pi * (r - 0.5 / 3.0) * 0.125;
    for (steps, want) in [(offset, 1440.0 * pi), (edges, 271.0 * pi + ring(9.0) - ring(10.0))] {
        let mut s = Session::default();
        for (z, name) in [(0, "Low"), (10, "High")] {
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 10}));
            run(&mut s, "sketch.finish", json!({}));
        }
        run(&mut s, "surface.extrude", json!({"sketch": "Low", "distance": 10, "body_name": "Walls"}));
        run(&mut s, "surface.patch", json!({"sketch": "Low", "body_name": "Floor"}));
        run(&mut s, "surface.patch", json!({"sketch": "High", "body_name": "Roof"}));
        let stitch = run(&mut s, "surface.stitch", json!({"bodies": ["Walls", "Floor", "Roof"]}))["feature"].as_u64().unwrap();
        let faces = run(&mut s, "model.faces", json!({"body": "Walls"}));
        let faces = faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().clone();
        let wall = faces.iter().position(|f| f["surface_type"] == json!("cylinder")).unwrap();
        let name = faces[wall]["name"].as_str().unwrap().to_string();
        for (command, params) in steps {
            run(&mut s, command, params);
        }
        let volume = exact_volume(&s, "Walls");
        assert!((volume - want).abs() < 1e-6 * want, "{volume} vs {want}");
        let saved = s.doc.to_json();
        assert!(saved.contains(&name), "a feature holds the face's name {name}");
        let old = saved.replace(&name, &format!("F{stitch}:face:{wall}"));
        let reopened = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
        assert!(timeline_errors(&reopened).is_empty(), "as saved by an older build: {:?}", timeline_errors(&reopened));
        let volume = exact_volume(&reopened, "Walls");
        assert!((volume - want).abs() < 1e-6 * want, "as saved by an older build: {volume} vs {want}");
    }
}

/// #20633: the same where the top end is kept in a component placed 10 up: the builds before named
/// even its flat face by its place. The sewn 20 x 30 x 10 box takes a sketch on that face, and an
/// Offset Face of it by 2 saved with the old name still makes 20 · 30 · 12 = 7200 mm³.
#[test]
fn a_face_stitched_from_a_placed_component_keeps_its_name_and_answers_to_the_old_one() {
    let mut s = Session::default();
    let rectangle = |s: &mut Session, name: &str| {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 30]}));
        run(s, "sketch.finish", json!({}));
    };
    rectangle(&mut s, "Low");
    run(&mut s, "surface.extrude", json!({"sketch": "Low", "distance": 10, "body_name": "Walls"}));
    run(&mut s, "surface.patch", json!({"sketch": "Low", "body_name": "Floor"}));
    run(&mut s, "component.create", json!({"name": "Lid"}));
    rectangle(&mut s, "High");
    run(&mut s, "surface.patch", json!({"sketch": "High", "body_name": "Roof"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Lid:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Lid:1", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 10]}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let stitch = run(&mut s, "surface.stitch", json!({"bodies": ["Walls", "Floor", "Roof"]}))["feature"].as_u64().unwrap();
    let faces = run(&mut s, "model.faces", json!({"body": "Walls"}));
    let faces = faces.as_array().or_else(|| faces["faces"].as_array()).unwrap().clone();
    assert!(faces.iter().all(|f| f["exact"] == json!(true)), "{faces:?}");
    let top = faces.iter().position(|f| f["point"][2].as_f64().is_some_and(|z| (z - 10.0).abs() < 1e-6)).unwrap();
    let name = faces[top]["name"].as_str().unwrap().to_string();
    let made = run(&mut s, "sketch.create", json!({"plane": {"face": [10, 15, 10]}, "project_edges": false}));
    assert_eq!(made["attachment"], json!("exact_face"), "{made}");
    run(&mut s, "sketch.cancel", json!({}));
    run(&mut s, "solid.offset_face", json!({"faces": [[10, 15, 10]], "distance": 2, "body": "Walls"}));
    let saved = s.doc.to_json();
    assert!(saved.contains(&name), "the feature holds the face's name {name}");
    let old = saved.replace(&name, &format!("F{stitch}:face:{top}"));
    let reopened = Session::new(solidcraft_doc::Document::from_json(&old).unwrap());
    assert!(timeline_errors(&reopened).is_empty(), "{:?}", timeline_errors(&reopened));
    let volume = exact_volume(&reopened, "Walls");
    assert!((volume - 7200.0).abs() < 1e-6 * 7200.0, "{volume}");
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

/// The angle a quarter round leaves out of a square corner of side 1: 1 - π / 4.
const CORNER: f64 = 1.0 - std::f64::consts::FRAC_PI_4;

/// A block of 26.5 x 38 x 23 with its edge at y = 38, z = 0 rounded by `Round` (3.5), hollowed by
/// `Hollow` to walls of 2.5 and open below: a flat wall 2.5 high closes the cavity at the round's
/// end, at y = 38 - 3.5.
fn hollow_rounded_block() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 26.5, "width": 38, "height": 23}));
    run(&mut s, "solid.fillet", json!({"edges": [[13.25, 38, 0]], "radius": 3.5, "name": "Round"}));
    run(&mut s, "solid.shell", json!({"faces": [[5, 20, 0]], "thickness": 2.5, "name": "Hollow"}));
    s
}

/// What [`hollow_rounded_block`] holds with a round of `r` and walls of `t`, `t < r`: the block less
/// what the round takes off, less the cavity, whose corner over the round has the radius r - t and
/// which is t high under that, as far as the round's end.
fn hollow_rounded_volume(r: f64, t: f64) -> f64 {
    let cavity = (38. - 2. * t) * (23. - 2. * t) - (r - t) * (r - t) * CORNER + t * (38. - r - t);
    26.5 * (38. * 23. - r * r * CORNER) - (26.5 - 2. * t) * cavity
}

/// Sets the first size of feature `feature` to `value` mm.
fn resize(s: &mut Session, feature: &str, value: f64) {
    let name = s.doc.find_feature(feature).unwrap().param_names[0].clone();
    run(s, "parameters.change", json!({"name": name, "expression": format!("{value} mm")}));
}

/// Sketch `sketch` stands on its face, in the plane through `at` with normal `normal`, and no
/// feature fails.
fn assert_sketch_stands_at(s: &Session, sketch: u64, at: Vec3, normal: Vec3, what: &str) {
    use solidcraft_doc::FaceAttachmentStatus;
    assert!(timeline_errors(s).is_empty(), "{what}: {:?}", timeline_errors(s));
    let status = s.placed_document().sketch_face_attachment(sketch, &s.model);
    assert!(matches!(status, FaceAttachmentStatus::Healthy { .. }), "{what}: {status:?}");
    let plane = s.model.state().sketch(sketch).unwrap().plane;
    assert!(plane.normal().dot(normal) > 1. - 1e-9 && (plane.origin - at).dot(normal).abs() < 1e-6, "{what}: {plane:?}");
}

/// #3438: the flat wall a shell leaves across the end of a round takes a sketch that follows it. It
/// was refused, as only its place told it from the round's own inside. The sketch stays on that wall
/// when the round or the shell changes size, and after the design is saved and opened. Where the edit
/// leaves no such wall (walls thicker than the round, or no round at all) the sketch says that its
/// face is gone, on no other face, and has it again once the edit is undone.
#[test]
fn the_wall_a_shell_leaves_across_the_end_of_a_round_takes_a_sketch_that_follows_it() {
    let pi = std::f64::consts::PI;
    let mut s = hollow_rounded_block();
    assert!((exact_volume(&s, "Body1") - hollow_rounded_volume(3.5, 2.5)).abs() < 1e-3);
    let at = Vec3::new(13., 34.5, 1.2);
    let pick = face_at(&s, "Body1", -Vec3::Y, at);
    // A peg of radius 0.5 that stands 1 mm out of the wall, into the cavity.
    assert_eq!(circle_on_face(&mut s, pick, at, 0.5, 1., "join"), json!("exact_face"));
    let sketch = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let check = |s: &Session, r: f64, t: f64, what: &str| {
        assert_sketch_stands_at(s, sketch, Vec3::new(0., 38. - r, 0.), -Vec3::Y, what);
        let want = hollow_rounded_volume(r, t) + pi * 0.25;
        let got = exact_volume(s, "Body1");
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got} vs {want}");
    };
    check(&s, 3.5, 2.5, "as drawn");
    resize(&mut s, "Round", 5.);
    check(&s, 5., 2.5, "a larger round");
    resize(&mut s, "Hollow", 2.);
    check(&s, 5., 2., "thinner walls");
    let dir = tempfile::tempdir().unwrap();
    check(&save_and_reopen(&mut s, dir.path(), "wall.solidcraft"), 5., 2., "opened again");
    // (walls of 5 meet the rounded block's own corner: the cavity has no wall across there)
    let gone = |s: &mut Session, what: &str, edit: &dyn Fn(&mut Session)| {
        edit(s);
        let error = s.model.result(sketch).unwrap().error.clone();
        assert!(error.is_some(), "{what}: the sketch must say that its face is gone");
        run(s, "edit.undo", json!({}));
        check(s, 5., 2., &format!("{what}, undone"));
    };
    gone(&mut s, "walls thicker than the round", &|s| resize(s, "Hollow", 6.));
    gone(&mut s, "no round", &|s| {
        run(s, "timeline.suppress", json!({"feature": "Round", "suppressed": true}));
    });
}

/// A colour on the wall a shell leaves at a round's end, or on the inside of that round, is on that
/// face alone and stays there when the round changes size (#3438). The two had one name between them,
/// told apart by the faces around, and a look goes to each piece of a name: either painted both.
#[test]
fn a_colour_on_the_wall_at_a_rounds_end_or_on_the_rounds_inside_paints_that_face_alone() {
    let half = 0.5f64.sqrt();
    let (wall, inside) = (([13., 34.5, 1.], "#ff0000", true), ([13., 34.5 + half, 3.5 - half], "#00ff00", false));
    for looks in [vec![wall], vec![inside], vec![inside, wall]] {
        let mut s = hollow_rounded_block();
        for (at, color, _) in &looks {
            run(&mut s, "appearance.assign", json!({"body": "Body1", "faces": [at], "color": color}));
        }
        for radius in [3.5, 5., 3.] {
            resize(&mut s, "Round", radius);
            let reply = run(&mut s, "appearance.list", json!({"body": "Body1"}));
            let faces = s.model.state().body("Body1").unwrap().body.faces(0.01).unwrap();
            // each coloured face: its colour, and whether it is flat
            let mut worn: Vec<(String, bool)> = Vec::new();
            for look in reply["body"]["faces"].as_array().unwrap() {
                let face = look["face"].as_u64().unwrap();
                let flat = faces.iter().find(|f| f.index as u64 == face).unwrap().plane_normal.is_some();
                worn.push((look["appearance"]["color"].as_str().unwrap().to_lowercase(), flat));
            }
            worn.sort();
            let want: Vec<(String, bool)> = looks.iter().map(|(_, color, flat)| (color.to_string(), *flat)).collect();
            assert_eq!(worn, want, "round {radius}");
        }
    }
}

/// A block of 40 x 24 x 30 with a ledge `floor` (20) high cut into its front corner, x 5 to 25 and
/// 6 deep, and the blind hole `Bore` of 6.5 into the ledge, 4 from the front and 10 deep: it reaches
/// 1.25 in under the wall behind the ledge, which ends over it in a flat face.
fn bored_ledge() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "ledge", "expression": "20 mm"}));
    run(&mut s, "solid.box", json!({"length": 40, "width": 24, "height": 30}));
    let notch = json!({"corner": [5, 0, "ledge"], "length": 20, "width": 6, "height": "30 mm - ledge", "operation": "cut", "targets": ["Body1"]});
    run(&mut s, "solid.box", notch);
    run(&mut s, "solid.hole", json!({"position": [15, 4, "ledge"], "diameter": 6.5, "depth": 10, "direction": [0, 0, -1], "name": "Bore"}));
    s
}

/// #3438: the flat face over a hole that reaches in under a wall takes a sketch that follows it. It
/// was refused, as nothing but its place said what it is. The sketch stays on it when the ledge moves
/// or the hole grows, and after the design is saved and opened. A hole that reaches no wall has no
/// such face: the sketch says that it is gone, and has it again once that is undone.
#[test]
fn the_face_over_a_hole_under_a_wall_takes_a_sketch_that_follows_it() {
    let pi = std::f64::consts::PI;
    let holds = |ledge: f64, d: f64| 40. * 24. * 30. - 20. * 6. * (30. - ledge) - pi * d * d / 4. * 10.;
    let mut s = bored_ledge();
    assert!((exact_volume(&s, "Body1") - holds(20., 6.5)).abs() < 1e-3);
    let at = Vec3::new(15., 6.6, 20.);
    let pick = face_at(&s, "Body1", -Vec3::Z, at);
    // A pin of radius 0.2 that hangs 2 mm down into the hole.
    assert_eq!(circle_on_face(&mut s, pick, at, 0.2, 2., "join"), json!("exact_face"));
    let sketch = s.doc.features.iter().find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. })).unwrap().id;
    let check = |s: &Session, ledge: f64, d: f64, what: &str| {
        assert_sketch_stands_at(s, sketch, Vec3::new(0., 0., ledge), -Vec3::Z, what);
        let want = holds(ledge, d) + pi * 0.04 * 2.;
        let got = exact_volume(s, "Body1");
        assert!((got - want).abs() < 1e-6 * want, "{what}: {got} vs {want}");
    };
    check(&s, 20., 6.5, "as drawn");
    run(&mut s, "parameters.change", json!({"name": "ledge", "expression": "17 mm"}));
    check(&s, 17., 6.5, "a lower ledge");
    resize(&mut s, "Bore", 7.5);
    check(&s, 17., 7.5, "a wider hole");
    let dir = tempfile::tempdir().unwrap();
    check(&save_and_reopen(&mut s, dir.path(), "ledge.solidcraft"), 17., 7.5, "opened again");
    resize(&mut s, "Bore", 3.5);
    assert!(s.model.result(sketch).unwrap().error.is_some(), "a hole clear of the wall has no face over it");
    run(&mut s, "edit.undo", json!({}));
    check(&s, 17., 7.5, "undone");
    run(&mut s, "timeline.suppress", json!({"feature": "Bore", "suppressed": true}));
    assert!(s.model.result(sketch).unwrap().error.is_some(), "no hole, no face over it");
    run(&mut s, "timeline.suppress", json!({"feature": "Bore", "suppressed": false}));
    check(&s, 17., 7.5, "the hole back");
}

/// #3438: every flat face takes an attached sketch whatever makes the two kinds: a shell outside,
/// inside or to both sides of the block, one with a round on each side of its opening, and a hole
/// with a recess, drilled at a sketch's point, in a corner between two walls, through to a wall under
/// the part, or copied by a pattern or a mirror.
#[test]
fn every_flat_face_of_a_shelled_round_or_a_hole_under_a_wall_takes_a_sketch() {
    let ledge = [
        ("solid.box", json!({"length": 40, "width": 24, "height": 30})),
        ("solid.box", json!({"corner": [5, 0, 20], "length": 20, "width": 6, "height": 10, "operation": "cut", "targets": ["Body1"]})),
    ];
    let rounded = |edges: Value| {
        [("solid.box", json!({"length": 30, "width": 38, "height": 23})), ("solid.fillet", json!({"edges": edges, "radius": 3.5}))].to_vec()
    };
    let shell = |way: &str| ("solid.shell", json!({"faces": [[15, 20, 0]], "thickness": 2.5, "direction": way}));
    let hole = |x: f64, d: f64| json!({"position": [x, 4, 20], "diameter": d, "depth": 10, "direction": [0, 0, -1], "name": "Bore"});
    let with = |mut params: Value, more: Value| {
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ("solid.hole", params)
    };
    let on_ledge = |steps: Vec<(&'static str, Value)>| ledge.iter().cloned().chain(steps).collect::<Vec<_>>();
    let one = json!([[15, 38, 0]]);
    let round = json!([[15, 38, 0], [15, 0, 0], [0, 19, 0], [30, 19, 0]]);
    let cases: Vec<(&str, Vec<(&'static str, Value)>, usize)> = vec![
        ("shell outside", [rounded(one.clone()), vec![shell("outside")]].concat(), 11),
        ("shell to both sides", [rounded(one), vec![shell("both")]].concat(), 12),
        ("a round on every side", [rounded(round), vec![shell("inside")]].concat(), 14),
        ("counterbore", on_ledge(vec![with(hole(15., 5.), json!({"type": "counterbore", "cb_diameter": 7, "cb_depth": 3}))]), 13),
        ("countersink", on_ledge(vec![with(hole(15., 4.), json!({"type": "countersink", "cs_diameter": 7}))]), 12),
        ("in a corner", on_ledge(vec![with(hole(7., 6.5), json!({}))]), 12),
        (
            "pattern",
            {
                let copies = json!({"features": ["Bore"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 10});
                on_ledge(vec![with(hole(9., 5.), json!({})), ("solid.pattern.rectangular", copies)])
            },
            14,
        ),
        (
            "mirror",
            {
                let twin = json!({"features": ["Bore"], "plane": {"origin": [15, 0, 0], "normal": [1, 0, 0]}});
                on_ledge(vec![with(hole(9., 5.), json!({})), ("solid.mirror", twin)])
            },
            14,
        ),
        (
            "far seat",
            vec![
                ("solid.box", json!({"length": 40, "width": 24, "height": 20})),
                ("solid.box", json!({"corner": [0, 6, -10], "length": 40, "width": 18, "height": 10, "operation": "join", "targets": ["Body1"]})),
                (
                    "solid.hole",
                    json!({"position": [15, 3, 20], "diameter": 4, "direction": [0, 0, -1], "far": {"type": "counterbore", "cb_diameter": 7, "cb_depth": 4}}),
                ),
            ],
            11,
        ),
        (
            "sketch point",
            on_ledge(vec![
                ("sketch.create", json!({"plane": {"origin": [15, 4, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Spot"})),
                ("sketch.point", json!({"point": [0, 0]})),
                ("sketch.finish", json!({})),
                ("solid.hole", json!({"sketch": "Spot", "diameter": 6.5, "depth": 10})),
            ]),
            12,
        ),
    ];
    for (what, steps, flat) in cases {
        let mut s = Session::default();
        for (command, params) in steps {
            run(&mut s, command, params);
        }
        let faces = flat_faces(&s);
        assert_eq!(faces.len(), flat, "{what}: {faces:?}");
        for (body, index, point, normal) in faces {
            let mut t = s.scratch();
            let pick = json!({"body": body, "index": index, "face": [point.x, point.y, point.z]});
            let made =
                t.execute("sketch.create", &json!({"plane": pick, "project_edges": false})).unwrap_or_else(|e| panic!("{what}, {point:?}: {e}"));
            assert_eq!(made["attachment"], json!("exact_face"), "{what}, {point:?}: {made}");
            let plane = t.model.state().sketch(made["sketch"].as_u64().unwrap()).unwrap().plane;
            assert!(plane.normal().dot(normal) > 1. - 1e-9 && (plane.origin - point).dot(normal).abs() < 1e-6, "{what}, {point:?}: {plane:?}");
        }
    }
}

/// #3438: a design saved by a build before finds the two kinds of face by the names that build gave
/// them, and builds as it did: the wall across a round's end as a piece of the round's inside, told
/// from it by its neighbours, the face over a hole by its place in the result, and the same for a
/// pattern's copy of it. The round's inside, no longer one of two pieces, is found by the name it had
/// as one as well. Each is held by a feature on it: an Extrude, an Offset Face, a chamfer of its edge.
#[test]
fn the_wall_at_a_rounds_end_and_the_face_over_a_hole_answer_to_the_names_older_designs_hold() {
    let pi = std::f64::consts::PI;
    let wall = hollow_rounded_volume(3.5, 2.5);
    let inside = "F3:inner(F2:blend(F1:+y|F1:-z))";
    let ledge = 40. * 24. * 30. - 20. * 6. * 10.;
    // The part of a circle of radius r past a line at distance d from its centre.
    let past = |r: f64, d: f64| r * r * (d / r).det_acos() - d * (r * r - d * d).sqrt();
    let bored = |copies: bool| {
        let mut s = bored_ledge();
        if copies {
            resize(&mut s, "Bore", 5.);
            run(&mut s, "solid.pattern.rectangular", json!({"features": ["Bore"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 6}));
        }
        s
    };
    let offset = |at: [f64; 3]| ("solid.offset_face", json!({"faces": [at], "distance": 0.5, "body": "Body1"}));
    let chamfer = |at: [f64; 3]| ("solid.chamfer", json!({"edges": [at], "distance": 0.5, "body": "Body1"}));
    let pull = ("solid.extrude", json!({"face": [13, 34.5, 1], "face_body": "Body1", "distance": 1, "operation": "join"}));
    let cases = [
        // The wall, 21.5 wide and 2.5 high, 1 mm into the cavity.
        (hollow_rounded_block(), pull, [13., 34.5, 1.], format!("{inside}#[F2:blend(F1:+y|F1:-z)]"), Some(wall + 21.5 * 2.5)),
        // Its edge with the opened side, and the round's own inside: moved as with the name of today.
        (hollow_rounded_block(), chamfer([13., 34.5, 0.]), [13., 34.5, 1.], format!("{inside}#[F2:blend(F1:+y|F1:-z)]"), None),
        (
            hollow_rounded_block(),
            offset([13., 34.5 + 0.5f64.sqrt(), 3.5 - 0.5f64.sqrt()]),
            [13., 34.5 + 0.5f64.sqrt(), 3.5 - 0.5f64.sqrt()],
            format!("{inside}#[F3:inner(F1:+y)]"),
            None,
        ),
        (bored(false), offset([15., 6.6, 20.]), [15., 6.6, 20.], "F3:face:12".into(), Some(ledge - pi * 3.25 * 3.25 * 10. + past(3.25, 2.) * 0.5)),
        (bored(true), offset([21., 6.2, 20.]), [21., 6.2, 20.], "F4:face:15".into(), Some(ledge - 2. * pi * 2.5 * 2.5 * 10. + past(2.5, 2.) * 0.5)),
    ];
    for (mut s, (command, params), at, old, want) in cases {
        let at = Vec3::new(at[0], at[1], at[2]);
        let name = solidcraft_doc::naming::face_names_at(&s.model.state(), &[at]).pop().unwrap();
        assert_ne!(name, old);
        run(&mut s, command, params);
        let volume = exact_volume(&s, "Body1");
        assert!(want.is_none_or(|want| (volume - want).abs() < 1e-6 * want), "{old}: {volume} vs {want:?}");
        let saved = s.doc.to_json();
        assert!(saved.contains(&name), "a feature holds the name {name}");
        // (those builds had no exact face there, so a sketch on it holds no anchor)
        let mut older: serde_json::Value = serde_json::from_str(&saved.replace(&name, &old)).unwrap();
        for plane in older["features"].as_array_mut().unwrap().iter_mut().filter_map(|f| f.get_mut("plane")?.as_object_mut()) {
            plane.remove("anchor");
        }
        let reopened = Session::new(solidcraft_doc::Document::from_json(&older.to_string()).unwrap());
        assert!(timeline_errors(&reopened).is_empty(), "{old}: {:?}", timeline_errors(&reopened));
        assert!(reopened.doc.to_json().contains(&old), "{old} is still what the feature holds");
        let found = exact_volume(&reopened, "Body1");
        assert!((found - volume).abs() < 1e-9 * volume, "{old}: {found} vs {volume}");
    }
}

/// #3438: a design a build before saved with a chamfer on an edge of the wall across a round's end and
/// a sketch on that chamfer. The chamfer, and so the sketch's plane, has in its name the one that wall
/// had then. It opens with its peg on the chamfer, and the peg stays on it when the shell's walls
/// become thinner. The chamfer ends on the round's inside, so it fills, a depth s in from the wall, a
/// width of 1 - s and a height of 3.5 - sqrt(r^2 - s^2) for the round's inside of radius r.
#[test]
fn a_sketch_on_the_chamfer_of_a_wall_at_a_rounds_end_opens_as_an_older_design_saved_it() {
    let edge = "F3:inner(F1:-x)|F3:inner(F2:blend(F1:+y|F1:-z))#[F2:blend(F1:+y|F1:-z)]";
    let sketch = json!({
        "points": [{"id": "origin", "pos": [0.0, 0.0], "fixed": true}, {"id": "c1.center", "pos": [25.986, 1.25], "fixed": true}],
        "curves": [{"id": "c1", "type": "circle", "c": 1, "r": 0.3, "construction": false}],
        "constraints": [],
        "counters": {"c": 1},
    });
    let along = 0.5f64.sqrt();
    let doc = json!({"format": "solidcraft/110", "units": "mm", "name": "tray", "next_id": 7, "params": [], "features": [
        {"id": 1, "name": "Box1", "type": "box", "operation": "new_body", "body_names": ["Body1"],
         "corner": [0.0, 0.0, 0.0], "length": "26.5", "width": "38", "height": "23"},
        {"id": 2, "name": "Round", "type": "fillet", "edge_names": ["F1:+y|F1:-z"], "edges": [[13.25, 38.0, 0.0]], "radius": "3.5"},
        {"id": 3, "name": "Hollow", "type": "shell", "face_names": ["F1:-z"], "faces": [[5.0, 20.0, 0.0]], "thickness": "2.5"},
        {"id": 4, "name": "Corner", "type": "chamfer", "edge_names": [edge], "edges": [[2.5, 34.5, 1.25]], "distance": "1"},
        {"id": 5, "name": "Sketch1", "type": "sketch", "sketch": sketch, "plane": {"type": "face", "name": format!("F4:blend({edge})"),
         "at": [3.0, 34.0, 1.25], "plane": {"origin": [-15.5, 15.5, 0.0], "x_dir": [along, along, 0.0], "y_dir": [0.0, 0.0, 1.0]}}},
        {"id": 6, "name": "Peg", "type": "extrude", "sketch": 5, "profiles": {"type": "all"}, "operation": "join", "targets": ["Body1"],
         "extent": {"convention": "total_distance", "direction": "positive", "distance": "2"}},
    ]});
    let mut s = Session::new(solidcraft_doc::Document::from_json(&doc.to_string()).unwrap());
    for t in [2.5, 2.] {
        if t != 2.5 {
            run(&mut s, "timeline.edit", json!({"feature": "Hollow", "set": {"thickness": t}}));
        }
        assert!(timeline_errors(&s).is_empty(), "walls of {t}: {:?}", timeline_errors(&s));
        let r: f64 = 3.5 - t;
        let end = (r * r - 1.).sqrt();
        let under = (end + r * r * (1. / r).det_asin()) / 2. + (end * end * end - r * r * r) / 3.;
        let want = hollow_rounded_volume(3.5, t) + 3.5 / 2. - under + 2. * 0.09 * std::f64::consts::PI;
        let volume = exact_volume(&s, "Body1");
        assert!((volume - want).abs() < 1e-6 * want, "walls of {t}: {volume} vs {want}");
    }
}

/// The wall a shell or a Thicken raises on an edge has that edge in its name, as a round has (#3438).
/// Press Pull took the wall of a thickened sheet for a round it could not resize and refused it. It
/// moves such a wall as any flat face: the sheet's, 10 x 3, by 2, and the one across the round's end
/// in [`hollow_rounded_block`], 21.5 x 2.5, by 1. A round's own size it still changes: from 3.5 to 4.5.
#[test]
fn press_pull_moves_the_walls_a_thicken_or_a_shell_raises_on_an_edge() {
    let mut sheet = Session::default();
    run(&mut sheet, "sketch.create", json!({"plane": "XY"}));
    run(&mut sheet, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 10]}));
    run(&mut sheet, "sketch.finish", json!({}));
    run(&mut sheet, "surface.patch", json!({"sketch": 1, "body_name": "Sheet"}));
    run(&mut sheet, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 3}));
    let end = flat_faces(&sheet).into_iter().find(|(_, _, _, normal)| normal.x > 0.999).unwrap();
    run(&mut sheet, "solid.press_pull", json!({"face": [end.2.x, end.2.y, end.2.z], "body": end.0, "distance": 2}));
    let volume = exact_volume(&sheet, &end.0);
    assert!((volume - 22. * 10. * 3.).abs() < 1e-6, "{volume}");
    let mut s = hollow_rounded_block();
    run(&mut s, "solid.press_pull", json!({"face": [13, 34.5, 1], "body": "Body1", "distance": 1}));
    let want = hollow_rounded_volume(3.5, 2.5) + 21.5 * 2.5;
    assert!((exact_volume(&s, "Body1") - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s, "Body1"));
    let mut s = hollow_rounded_block();
    let on_round = 3.5 * (1. - 0.5f64.sqrt());
    run(&mut s, "solid.press_pull", json!({"face": [13, 38. - on_round, on_round], "body": "Body1", "distance": 1}));
    let want = hollow_rounded_volume(4.5, 2.5);
    assert!((exact_volume(&s, "Body1") - want).abs() < 1e-6 * want, "{} vs {want}", exact_volume(&s, "Body1"));
    assert!(timeline_errors(&s).is_empty(), "{:?}", timeline_errors(&s));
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

/// A block of 40 by 10 by 20 mm with blind holes of radius 3 from its top at `xs`, their axes at
/// `y`. At y = 3 a hole just touches the front face at y = 0: the kernel keeps the line of touch as
/// an edge with that face on both its sides, which is no part of the face's outline (#24939).
fn block_with_holes(xs: &[i32], y: i32) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 10, "height": 20, "body_name": "Block"}));
    for (i, x) in xs.iter().enumerate() {
        let hole = json!({"radius": 3, "height": 20, "base": [x, y, 8], "operation": "cut", "targets": ["Block"], "name": format!("Hole{i}")});
        run(&mut s, "solid.cylinder", hole);
    }
    s
}

/// A sketch `S` on the front face of [`block_with_holes`].
fn sketch_on_front(s: &mut Session) {
    let world = s.world_state().unwrap();
    let faces = world.body("Block").unwrap().body.faces(0.01).unwrap();
    let front = faces.into_iter().find(|f| f.plane_normal.is_some_and(|n| n.dot(-Vec3::Y) > 0.999)).unwrap();
    let pick = json!({"body": "Block", "index": front.index, "face": [5, 0, 5]});
    drop(world);
    run(s, "sketch.create", json!({"plane": pick, "name": "S"}));
    run(s, "sketch.finish", json!({}));
}

/// The ids of the curves of sketch `S`, which are the block's front outline, 40 by 20 mm, and
/// nothing else, with no link lost.
#[track_caller]
fn front_outline(s: &Session, what: &str) -> Vec<String> {
    let id = s.doc.find_feature("S").unwrap().id;
    let error = &s.model.result(id).unwrap().error;
    assert!(error.is_none(), "{what}: {error:?}");
    let st = s.model.state();
    let on = st.sketch(id).unwrap();
    assert!(!on.sketch.links.is_empty() && on.sketch.links.iter().all(|l| !l.lost), "{what}: a link is lost");
    let mut length = 0.0;
    for i in 0..on.sketch.curves.len() {
        let Some(solidcraft_sketch::LinkGeom::Line(a, b)) = on.sketch.curve_link_geom(i) else { panic!("{what}: curve {i} is no line") };
        let (p, q) = (on.plane.to_world(a), on.plane.to_world(b));
        let along = |v: f64, w: f64, ends: [f64; 2]| ends.iter().any(|e| (v - e).abs() < 1e-6 && (w - e).abs() < 1e-6);
        assert!(p.y.abs() < 1e-6 && q.y.abs() < 1e-6, "{what}: {p:?} to {q:?} is off the face");
        assert!(along(p.x, q.x, [0.0, 40.0]) || along(p.z, q.z, [0.0, 20.0]), "{what}: {p:?} to {q:?} is not on the outline");
        length += p.dist(q);
    }
    assert!((length - 120.0).abs() < 1e-6, "{what}: {length} mm of outline");
    on.sketch.curves.iter().map(|c| c.id.clone()).collect()
}

#[test]
fn a_face_that_a_hole_behind_it_touches_takes_a_sketch() {
    for xs in [&[20][..], &[12, 28][..]] {
        let mut s = block_with_holes(xs, 3);
        sketch_on_front(&mut s);
        front_outline(&s, &format!("{} holes", xs.len()));
    }
}

#[test]
fn a_sketch_on_a_face_stays_when_a_hole_behind_comes_to_touch_the_face() {
    let mut s = block_with_holes(&[20], 4);
    sketch_on_front(&mut s);
    let before = front_outline(&s, "beside the hole");
    for y in [3, 4] {
        run(&mut s, "timeline.edit", json!({"feature": "Hole0", "set": {"base": [20, y, 8]}}));
        assert_eq!(front_outline(&s, &format!("hole at y = {y}")), before, "hole at y = {y}");
    }
}

/// Project and Include take the outline of such a face, and keep one they took before a hole came to
/// touch it.
#[test]
fn a_projected_face_is_followed_when_a_hole_behind_it_touches_it() {
    for command in ["sketch.project", "sketch.include_3d"] {
        for first in [4, 3] {
            let mut s = block_with_holes(&[20], first);
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            run(&mut s, command, json!({"refs": [{"face": [5, 0, 5], "body": "Block"}]}));
            run(&mut s, "sketch.finish", json!({}));
            let before = front_outline(&s, command);
            for y in [7 - first, first] {
                run(&mut s, "timeline.edit", json!({"feature": "Hole0", "set": {"base": [20, y, 8]}}));
                assert_eq!(front_outline(&s, &format!("{command}, from y = {first} to {y}")), before, "{command}, from y = {first} to {y}");
            }
        }
    }
}
