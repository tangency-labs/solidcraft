use crate::scenario::Harness;
use serde_json::{Value, json};
use solidcraft_engine::doc::{FaceAttachmentStatus, FeatureKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

fn picked_sketch() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.session.auto_project = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"BaseBox","name":"Original"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,20],"body_name":"ControlBox","name":"Control"})).unwrap();
    h.app.run("browser.visibility", json!({"items":["ControlBox"],"visible":false})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.step(&json!({"click":{"world":[3,4,10]}})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.expect("actual picked face creates the sketch");
    let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else {
        panic!("picked face must create a certified attachment");
    };
    assert_eq!(anchor.target.body, "BaseBox");
    assert!(anchor.path.is_empty());
    h.app.run("parameters.add", json!({"name":"badge_diameter","expression":"2 mm"})).unwrap();
    h.step(&json!({"start":"sketch.circle.center"})).unwrap();
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    h.step(&json!({"move":{"world":[7,5,10]}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"badge_diameter"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.app.finish_sketch();
    h.app.run("browser.visibility", json!({"items":["ControlBox"],"visible":true})).unwrap();
    assert!(!h.app.session.doc.sketch(sketch).unwrap().constraints.is_empty());
    (h, sketch)
}

fn raw_sketch(h: &Harness, id: u64) -> Value {
    serde_json::to_value(h.app.session.doc.sketch(id).unwrap()).unwrap()
}

#[test]
fn shared_attachment_sketch_waits_for_picks_and_redefines_without_replacing_the_face() {
    use crate::scenario;
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.session.auto_project = false;
    h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:attachment_enabled"}})).unwrap();
    h.step(&json!({"click":{"world":[12,12,10]}})).unwrap();
    h.frames(3);
    assert!(h.app.session.active_sketch.is_none());
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.));
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 1);
    h.step(&json!({"click":{"world":[0,30,10]}})).unwrap();
    h.step(&json!({"click":{"world":[40,30,10]}})).unwrap();
    h.frames(3);
    let params = &crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap()[0].1;
    assert!(params["attachment"]["origin"]["vertex"].is_array(), "{params}");
    assert!(params["attachment"]["toward"]["vertex"].is_array(), "{params}");
    h.step(&json!({"click":{"handle":"dialog:attachment_y"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    h.settle();
    let sketch = h.app.session.active_sketch.unwrap();
    let plane = h.app.session.model.state().sketch(sketch).unwrap().plane;
    assert!(plane.origin.dist(cad_values::Vec3::new(0., 30., 10.)) < 1e-8 && plane.y.dist(cad_values::Vec3::X) < 1e-8);
    h.app.run("sketch.rectangle.two_point", json!({"p0":[1,1],"p1":[5,6]})).unwrap();
    h.app.finish_sketch();
    let FeatureKind::Sketch { plane, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else { panic!("missing sketch") };
    let PlaneRef::Attached { base, .. } = plane else { panic!("missing local frame") };
    assert_eq!(
        crate::sketch_attachment_ui::plane_description(&h.app.session.doc, plane),
        crate::sketch_attachment_ui::plane_description(&h.app.session.doc, base)
    );
    let before = h.app.session.doc.to_json();
    for apply in [false, true] {
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frames(4);
        assert!(crate::sketch_attachment_ui::commands(&h.app).is_none());
        h.step(&json!({"click":{"handle":"dialog:attachment_enabled"}})).unwrap();
        h.frames(3);
        let params = &crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1;
        assert_eq!(params["sketch"], sketch);
        assert!(params.get("plane").is_none());
        assert_eq!(params.get("attachment"), Some(&Value::Null));
        h.step(&json!({"click":{"handle":if apply { "dialog:ok" } else { "dialog:cancel" }}})).unwrap();
        if apply {
            assert!(matches!(
                h.app.session.doc.feature(sketch).unwrap().kind,
                FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(_), .. }, .. }
            ));
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(before, h.app.session.doc.to_json());
    }
}

#[test]
fn shared_attachment_offset_plane_direction_does_not_replace_the_distance() {
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.start("construct.plane.offset");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:attachment_enabled"}})).unwrap();
    let mut dialog = h.app.dialog.take().unwrap();
    dialog.pick(&h.app.session, Sel::Plane { name: "XY".into(), feature: None });
    dialog.pick(&h.app.session, Sel::Vertex { body: String::new(), point: cad_values::Vec3::ZERO });
    dialog.pick(&h.app.session, Sel::Axis { name: "X".into(), feature: None });
    let params = &crate::dialogs::apply_commands(&h.app, &dialog).unwrap()[0].1;
    assert!(params["through"].is_null() && !params["offset"].is_null(), "{params}");
    assert_eq!(params["attachment"], json!({"origin":{"type":"origin"},"along":{"axis":"X"}}));
}

#[test]
fn shared_attachment_plane_edit_restores_expressions_and_named_picks() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name":"turn","expression":"15 deg"})).unwrap();
    h.app
        .run(
            "construct.plane.offset",
            json!({"base":"XY","offset":4,"reverse":true,"name":"Support",
        "attachment":{"origin":{"point":[2,3,8]},"along":{"axis":"X"},"axis":"y","offset":[1,2,3],"rotation":[0,0,"turn"]}}),
        )
        .unwrap();
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    let id = h.app.session.doc.find_feature("Support").unwrap().id;
    let dialog = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    assert!(dialog.reverse && dialog.attachment.is_some());
    assert!(dialog.previews(), "an attached plane needs the evaluated frame for the outline and arrow");
    let initial = crate::dialogs::apply_commands(&h.app, &dialog).unwrap();
    assert_eq!(initial[0].0, "timeline.redefine");
    let params = &initial[0].1["params"];
    assert_eq!(params["attachment"]["rotation"][2], "turn", "{params}");
    let x = params["attachment"]["offset"][0].as_str().unwrap();
    assert_eq!(h.app.session.doc.eval(x, solidcraft_engine::doc::expr::Kind::Length).unwrap(), 1.);
    assert_eq!(params["attachment"]["axis"], "y");
    assert!(params["attachment"]["along"].is_object());
    assert!(params["attachment"]["origin"].is_object());
    h.app.dialog = Some(dialog);
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:attachment_enabled"}})).unwrap();
    assert!(!h.app.dialog.as_ref().unwrap().previews(), "ordinary offset returns to its distance handle");
    let cleared = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cleared[0].1["params"].get("attachment"), Some(&Value::Null));
    assert_eq!(cleared[0].1["params"]["reverse"], true);
}

#[test]
fn actual_picked_face_and_noop_edit_preserve_exact_anchor_and_dimensions() {
    let (mut h, sketch) = picked_sketch();
    let before = serde_json::to_value(&h.app.session.doc.feature(sketch).unwrap().kind).unwrap();
    h.app.edit_sketch(sketch);
    h.settle();
    h.app.finish_sketch();
    assert_eq!(serde_json::to_value(&h.app.session.doc.feature(sketch).unwrap().kind).unwrap(), before);
    let path = h.dir.join("picked-face.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    assert_eq!(serde_json::to_value(&h.app.session.doc.feature(sketch).unwrap().kind).unwrap(), before);
    assert!(matches!(h.app.session.doc.sketch_face_attachment(sketch, &h.app.session.model), FaceAttachmentStatus::Healthy { .. }));
}

#[test]
fn lost_attachment_ghost_rebind_preview_cancel_apply_and_undo_preserve_sketch() {
    let (mut h, sketch) = picked_sketch();
    h.app.run("solid.extrude", json!({"sketch":sketch,"distance":2,"operation":"new_body","body_name":"Boss"})).unwrap();
    h.app.run("timeline.suppress", json!({"feature":"Original","suppressed":true})).unwrap();
    assert!(h.app.session.model.result(sketch).unwrap().error.is_some());
    assert!(h.app.session.world_state().unwrap().body("Boss").is_none(), "lost attachment cannot produce a Boss on ControlBox");
    assert!(h.app.session.world_state().unwrap().sketch(sketch).is_none(), "saved repair guides are not solved sketch geometry");
    let raw = raw_sketch(&h, sketch);
    let before = h.app.session.doc.to_json();
    h.app.edit_sketch(sketch);
    h.frames(4);
    assert_eq!(h.app.tree.redefine, Some(sketch));
    assert!(h.widget("Face attachment lost").is_some());
    let guides = crate::sketch_attachment_ui::guide_lines(&h.app);
    assert!(!guides.is_empty());
    assert!(guides.iter().flatten().all(|point| (point.z - 10.0).abs() < 1e-8));
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.app.run("browser.visibility", json!({"items":["ControlBox"],"visible":false})).unwrap();
    h.app.session.selection.clear();
    h.frames(4);
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    assert!(h.app.session.selection.is_empty(), "saved lost-plane guides must not be selectable geometry");
    assert!(h.app.session.active_sketch.is_none());
    h.app.run("browser.visibility", json!({"items":["ControlBox"],"visible":true})).unwrap();
    // After the setup's two hide/show commands: each is an undo step of its own now (#2219).
    let undo = h.app.session.undo.len();
    let redo = h.app.session.redo.len();
    h.frames(4);
    h.step(&json!({"click":{"world":[3,4,30]}})).unwrap();
    assert!(matches!(h.app.session.selection.first(), Some(solidcraft_engine::Sel::Face { body, .. }) if body=="ControlBox"));
    h.frames(2);
    h.step(&json!({"widget":"Reattach selected face"})).unwrap();
    let commands = crate::sketch_attachment_ui::commands(&h.app)
        .unwrap_or_else(|| panic!("repair draft {:?}, selection {:?}", h.app.tree.redefine_draft, h.app.session.selection));
    assert_eq!(commands[0].1["plane"]["body"], "ControlBox");
    assert!(commands[0].1["plane"]["index"].as_u64().is_some());
    let preview = h.app.session.preview_visible_world(&commands).unwrap();
    let boss = preview.after.body("Boss").unwrap().mesh().bounds();
    assert!((boss.min.z - 30.0).abs() < 1e-7 && (boss.max.z - 32.0).abs() < 1e-7);
    assert_eq!(h.app.session.doc.to_json(), before, "preview is scratch only");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.redo.len(), redo);
    assert!(crate::sketch_attachment_ui::guide_lines(&h.app).is_empty());

    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(4);
    h.step(&json!({"widget":"Reattach selected face"})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.tree.redefine.is_none(), "{:?}", h.app.tree.redefine_draft);
    assert_eq!(raw_sketch(&h, sketch), raw, "curves, dimensions and expressions remain exact");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert!(h.app.session.model.result(sketch).unwrap().error.is_none());
    let boss = h.app.session.world_state().unwrap().body("Boss").unwrap().mesh().bounds();
    assert!((boss.min.z - 30.0).abs() < 1e-7 && (boss.max.z - 32.0).abs() < 1e-7);
    let repaired = h.app.session.doc.to_json();
    let path = h.dir.join("rebound-face.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();
    // Saving the untitled design names it after its file; everything else is exact.
    let named = |doc: &str| {
        let mut doc = solidcraft_engine::doc::Document::from_json(doc).unwrap();
        doc.name = "rebound-face".into();
        doc.to_json()
    };
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), named(&before));
    h.app.run("doc.open", json!({"path":path})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), named(&repaired));
    assert_eq!(raw_sketch(&h, sketch), raw);
    assert!(h.app.session.model.result(sketch).unwrap().error.is_none());
}

#[test]
fn attachment_drafts_leave_on_document_replacement_but_survive_failed_open() {
    let (mut h, sketch) = picked_sketch();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(2);
    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    assert!(crate::sketch_attachment_ui::commands(&h.app).is_some());
    assert!(h.app.run("doc.open", json!({"path":h.dir.join("missing.solidcraft")})).is_err());
    assert!(crate::sketch_attachment_ui::commands(&h.app).is_some());
    h.app.run("file.new", json!({})).unwrap();
    assert!(h.app.tree.redefine.is_none());
    assert!(h.app.tree.redefine_draft.is_none());
}

#[test]
fn unsupported_modified_face_offers_explicit_fixed_plane_without_live_links() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Modified"})).unwrap();
    // A notch makes the top a C; a split across its arms leaves two pieces on one side of the
    // plane, told apart only by place. A strict attachment cannot claim either by exact history.
    h.app.run("solid.box", json!({"length":6,"width":4,"height":5,"corner":[4,3,5],"operation":"cut","targets":["Modified"]})).unwrap();
    h.app.run("solid.split_face", json!({"body":"Modified","faces":[[2,5,10]],"plane":{"origin":[7,0,0],"normal":[1,0,0]}})).unwrap();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.step(&json!({"click":{"world":[8.5,1.5,10]}})).unwrap();
    assert!(h.app.session.active_sketch.is_none());
    assert!(h.app.dialog.as_ref().unwrap().error.is_some());
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    h.frames(4);
    assert!(h.widget("Use fixed plane").is_some());
    h.step(&json!({"widget":"Use fixed plane"})).unwrap();
    let sketch = h.app.session.active_sketch.expect("explicit fixed choice succeeds for the actual planar surface");
    let FeatureKind::Sketch { plane: PlaneRef::Custom { plane }, sketch: geometry } = &h.app.session.doc.feature(sketch).unwrap().kind else {
        panic!("fixed choice must never create a durable-looking Face reference");
    };
    assert!((plane.origin.z - 10.0).abs() < 1e-7);
    assert!(geometry.links.is_empty(), "a fixed snapshot cannot carry live source projections");
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

/// Offset Plane on the same face is refused the same way, and its panel offers the same way out:
/// "Use fixed plane" under the refusal, then a plane offset from the face's plane as it is now,
/// with no attachment that could claim the wrong face (#29494).
#[test]
fn offset_plane_on_unsupported_modified_face_offers_explicit_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Modified"})).unwrap();
    h.app.run("solid.box", json!({"length":6,"width":4,"height":5,"corner":[4,3,5],"operation":"cut","targets":["Modified"]})).unwrap();
    h.app.run("solid.split_face", json!({"body":"Modified","faces":[[2,5,10]],"plane":{"origin":[7,0,0],"normal":[1,0,0]}})).unwrap();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"construct.plane.offset"})).unwrap();
    h.step(&json!({"click":{"world":[8.5,1.5,10]}})).unwrap();
    h.frames(2);
    let picked = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()).cloned();
    assert!(matches!(picked(&h), Some(solidcraft_engine::Sel::Face { .. })), "the split piece of the top is the Plane pick");
    if let Some(crate::dialogs::Kind::OffsetPlane { offset }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = "5 mm".into();
    }
    assert!(h.widget("Use fixed plane").is_none(), "nothing refused yet");
    // Offset Plane has no live preview: OK is refused, and the dialog stays open on the refusal.
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(4);
    let refusal = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone()).or_else(|| h.app.preview.error.clone());
    let refused = refusal(&h).expect("the face can't keep an attachment");
    assert!(refused.contains("can't keep an attachment"), "{refused}");
    assert!(h.widget("Use fixed plane").is_some(), "the refusal offers its way out");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"widget":"Use fixed plane"})).unwrap();
    h.frames(4);
    assert_eq!(refusal(&h), None, "chosen: the refusal is answered");
    assert!(h.widget("Use fixed plane").is_none(), "chosen: the button goes, its explanation stays");
    assert!(matches!(picked(&h), Some(solidcraft_engine::Sel::Face { .. })), "the face stays picked");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK makes the plane");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let made = h.app.session.doc.features.last().unwrap();
    let FeatureKind::ConstructionPlane { plane } = &made.kind else { panic!("Offset Plane makes a construction plane") };
    let PlaneRef::Offset { base, .. } = plane else { panic!("an offset from the face's plane: {plane:?}") };
    let PlaneRef::Custom { plane: fixed } = &**base else {
        panic!("fixed choice must never create a durable-looking Face reference: {plane:?}");
    };
    assert!((fixed.origin.z - 10.0).abs() < 1e-7, "the face's plane as it is now");
    assert!(h.app.session.model.result(made.id).unwrap().error.is_none());
}

/// Another refusal with a face picked (no attachment problem) offers no fixed plane: the button
/// answers only the refusal that names it.
#[test]
fn offset_plane_on_a_good_face_offers_no_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plain"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"construct.plane.offset"})).unwrap();
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    h.frames(4);
    let picked = h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()).cloned();
    assert!(matches!(picked, Some(solidcraft_engine::Sel::Face { .. })), "a face is the Plane pick");
    if let Some(d) = h.app.dialog.as_mut() {
        d.error = Some("the distance is out of range".into());
    }
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.error.is_some()), "the refusal is shown");
    assert!(h.widget("Use fixed plane").is_none());
}

/// Decal has no window of its own: refused on the same face, its panel offers the same "Use fixed
/// plane", which places the decal where it was clicked, on the face's plane as it is now. The same
/// refusal of a command that was run, not clicked, opens and offers nothing (#37893).
#[test]
fn decal_on_unsupported_modified_face_offers_explicit_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Modified"})).unwrap();
    h.app.run("solid.box", json!({"length":6,"width":4,"height":5,"corner":[4,3,5],"operation":"cut","targets":["Modified"]})).unwrap();
    h.app.run("solid.split_face", json!({"body":"Modified","faces":[[2,5,10]],"plane":{"origin":[7,0,0],"normal":[1,0,0]}})).unwrap();
    let image = crate::scenario::image_file(&solidcraft_viewport::png(1, 1, vec![255, 0, 0, 255]).unwrap());
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let refused = h.app.run("canvas.decal", json!({"path":&image,"face":[8.5,1.5,10]})).unwrap_err();
    assert!(refused.contains("can't keep an attachment"), "{refused}");
    h.frames(4);
    assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "a command that was run opens nothing");
    assert!(h.widget("Use fixed plane").is_none(), "a command that was run offers nothing");

    crate::sketch_tools::start_image_placement(&mut h.app, "canvas.decal", image);
    h.settle();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    assert!(h.widget("Use fixed plane").is_none(), "nothing refused yet");
    h.app.status = None;
    h.step(&json!({"click":{"world":[8.5,1.5,10]}})).unwrap();
    h.frames(4);
    let said = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
    assert!(said.contains("can't keep an attachment"), "the refusal is shown: {said}");
    assert!(h.widget("Use fixed plane").is_some(), "the refusal offers its way out");
    assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("canvas.decal"), "another face can still be clicked");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    // While a save runs nothing can be placed: that is said, and the offer stays.
    let (_save, done) = std::sync::mpsc::channel();
    h.app.saving = Some(crate::save_job::Saving::single("file.save", done, Default::default()));
    crate::sketch_tools::place_on_fixed_plane(&mut h.app);
    let said = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
    assert!(said.contains("file operation is in progress"), "{said}");
    h.app.saving = None;
    assert!(crate::sketch_tools::fixed_plane_offered(&h.app), "it can be used again");
    assert_eq!(h.app.session.doc.to_json(), before);
    h.frames(2);
    h.step(&json!({"widget":"Use fixed plane"})).unwrap();
    h.frames(4);
    assert!(h.app.tool.is_none(), "placing it ends the tool");
    assert!(h.widget("Use fixed plane").is_none());
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let [decal] = h.app.session.doc.canvases.as_slice() else { panic!("one decal: {:?}", h.app.status) };
    let PlaneRef::Custom { plane } = &decal.plane else {
        panic!("fixed choice must never create a durable-looking Face reference: {:?}", decal.plane);
    };
    // The box is 10 high, so its top is the plane z = 10, and the image is centred on the click at
    // (8.5, 1.5): a pixel of the fitted view is about 0.02 mm.
    let centre = plane.to_world(decal.center);
    assert!((centre.x - 8.5).abs() < 0.05 && (centre.y - 1.5).abs() < 0.05 && (centre.z - 10.0).abs() < 1e-7, "{centre:?}");
    assert!((plane.normal().z - 1.0).abs() < 1e-9, "it faces out of the box");
}

/// A decal on a face that keeps an attachment is placed by the click and follows the face.
#[test]
fn decal_on_a_good_face_offers_no_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plain"})).unwrap();
    let image = crate::scenario::image_file(&solidcraft_viewport::png(1, 1, vec![255, 0, 0, 255]).unwrap());
    crate::sketch_tools::start_image_placement(&mut h.app, "canvas.decal", image);
    h.settle();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    h.frames(4);
    assert!(h.widget("Use fixed plane").is_none());
    let [decal] = h.app.session.doc.canvases.as_slice() else { panic!("one decal: {:?}", h.app.status) };
    assert!(matches!(&decal.plane, PlaneRef::Face { anchor: Some(_), .. }), "it follows the face: {:?}", decal.plane);
}

fn occurrence_click(h: &mut Harness, path: &[u64], control: &str) {
    h.step(&json!({"click":{"occurrence":path,"control":control}})).unwrap();
}

#[test]
fn actual_nested_second_placement_face_pick_keeps_target_and_author_paths() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.session.auto_project = false;
    let parent = h.app.run("component.create", json!({"name":"Parent"})).unwrap();
    let parent_component = parent["component"].as_u64().unwrap();
    let first_parent = parent["occurrence"].as_u64().unwrap();
    let child = h.app.run("component.create", json!({"name":"Child","parent":parent_component,"parent_path":[first_parent]})).unwrap();
    let child_component = child["component"].as_u64().unwrap();
    let child_occurrence = child["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"NestedBase"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let second_parent =
        h.app.run("occurrence.copy", json!({"occurrence":first_parent,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.frames(4);
    let path = vec![second_parent, child_occurrence];
    if !crate::browser::drawn_occurrences().iter().any(|(drawn, _, _, _)| drawn == &path) {
        occurrence_click(&mut h, &[second_parent], "fold");
    }
    occurrence_click(&mut h, &path, "activate");
    assert_eq!(h.app.session.active_component, child_component);
    assert_eq!(h.app.session.active_occurrence_path.as_ref(), Some(&path));
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"sketch.create"})).unwrap();
    h.step(&json!({"click":{"world":[43,4,10]}})).unwrap();
    let sketch = h.app.session.active_sketch.expect("actual second nested face pick");
    let kind = h.app.session.doc.feature(sketch).unwrap().kind.clone();
    let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(anchor), .. }, .. } = &kind else {
        panic!("strict face attachment");
    };
    assert_eq!(anchor.target.body, "NestedBase");
    assert_eq!(anchor.path, path);
    assert_eq!(anchor.author_path, path);
    assert_eq!(anchor.component, child_component);
    let FaceAttachmentStatus::Healthy { plane, .. } = h.app.session.placed_document().sketch_face_attachment(sketch, &h.app.session.model) else {
        panic!("selected saved placement resolves");
    };
    assert!((plane.origin.x - 40.0).abs() < 1e-7 && (plane.origin.z - 10.0).abs() < 1e-7);
    h.app.run("sketch.rectangle.two_point", json!({"p0":[1,1],"p1":[3,3]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":2})).unwrap();
    h.app.finish_sketch();
    let kind = h.app.session.doc.feature(sketch).unwrap().kind.clone();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    h.app.edit_sketch(sketch);
    assert_eq!(h.app.session.active_component, child_component);
    assert_eq!(h.app.session.active_occurrence_path.as_ref(), Some(&path));
    h.app.finish_sketch();
    assert_eq!((h.app.session.active_component, h.app.session.active_occurrence_path.as_ref()), (0, None), "the design is active again (#8127)");
    assert_eq!(h.app.session.doc.feature(sketch).unwrap().kind, kind);
    let file = h.dir.join("nested-face.solidcraft");
    h.app.run("file.save", json!({"path":file})).unwrap();
    h.app.run("doc.open", json!({"path":file})).unwrap();
    assert_eq!(h.app.session.doc.feature(sketch).unwrap().kind, kind);
    h.app.run("selection.delete", json!({"occurrences":[second_parent]})).unwrap();
    assert!(h.app.session.model.result(sketch).unwrap().error.is_some());
    let FaceAttachmentStatus::Lost { repair_plane, .. } = h.app.session.placed_document().sketch_face_attachment(sketch, &h.app.session.model) else {
        panic!("deleted second placement must not substitute first");
    };
    assert!(repair_plane.is_none(), "a missing saved author placement cannot be drawn at its sibling");
    h.app.edit_sketch(sketch);
    h.frames(4);
    assert!(crate::sketch_attachment_ui::guide_lines(&h.app).is_empty());
    assert_eq!(h.app.tree.redefine, Some(sketch));
}

#[test]
fn nested_anchor_saved_fixed_conversion_preserves_rotated_second_author_plane() {
    use cad_values::Plane;
    use cad_values::Vec3;
    use solidcraft_engine::doc::{EmbossFace, apply_point, apply_vector};
    let mut h = Harness::new();
    h.app.session.auto_project = false;
    let created = h.app.run("component.create", json!({"name":"Author"})).unwrap();
    let component = created["component"].as_u64().unwrap();
    let first = created["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Base"})).unwrap();
    let second = h.app.run("occurrence.copy", json!({"occurrence":first,"translate":[40,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    h.app.run("occurrence.move", json!({"occurrence":second,"axis":[0,1,0],"angle":"90 deg","capture":true})).unwrap();
    h.app.run("component.activate", json!({"component":component,"path":[second],"occurrence":second})).unwrap();
    let doc = h.app.session.placed_document();
    let body_name = doc.body_frames_with_source(&h.app.session.model.state()).into_iter().find(|(_, _, _, path, _)| path == &[second]).unwrap().0;
    let world = h.app.session.world_state().unwrap();
    let face = world
        .body(&body_name)
        .unwrap()
        .body
        .faces(0.01)
        .unwrap()
        .into_iter()
        .find(|face| world.body(&body_name).unwrap().body.face_plane(face.index).is_some_and(|plane| plane.normal().dot(Vec3::X) > 0.999))
        .unwrap();
    let id = h
        .app
        .run("sketch.create", json!({"plane":{"body":body_name,"index":face.index,"face":face.centroid,"path":[second]},"project_edges":false}))
        .unwrap()["sketch"]
        .as_u64()
        .unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[1,1],"p1":[3,3]})).unwrap();
    h.app.finish_sketch();
    // Exercise a durable anchor under both public plane wrappers, as imported
    // documents can contain these without an interactive wrapper editor.
    let mut document = (*h.app.session.doc).clone();
    let FeatureKind::Sketch { plane, .. } = &mut document.feature_mut(id).unwrap().kind else {
        panic!("sketch");
    };
    *plane = PlaneRef::AtAngle {
        base: Box::new(PlaneRef::Offset { base: Box::new(plane.clone()), distance: "2 mm".into() }),
        axis_origin: solidcraft_engine::doc::point_expr(Vec3::ZERO),
        axis_dir: Vec3::X,
        angle: "15 deg".into(),
        line: None,
        direction_only: false,
        pivot: None,
        through_axis: false,
        auto_base: false,
        along_line: None,
    };
    h.app.session = solidcraft_engine::Session::new(document);
    let raw = h.app.session.doc.sketch(id).unwrap().clone();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    let FaceAttachmentStatus::Healthy { plane: expected, .. } = h.app.session.placed_document().sketch_face_attachment(id, &h.app.session.model)
    else {
        panic!("wrapped anchor must resolve");
    };
    crate::browser::redefine_sketch(&mut h.app, id);
    h.frames(4);
    assert_eq!(h.app.tree.redefine_draft.as_ref().unwrap().author_path, Some(vec![second]));
    h.step(&json!({"widget":"Use saved fixed plane"})).unwrap();
    let commands = crate::sketch_attachment_ui::commands(&h.app).unwrap();
    let preview = h.app.session.preview_visible_world(&commands).unwrap();
    // The shared sketch's primary world entry belongs to the untransformed
    // first placement. Verify that local plane at the specifically chosen
    // second placement, rather than treating the primary entry as that path.
    let frame = EmbossFace::component_frame(&h.app.session.placed_document(), component, &[second]).unwrap();
    let selected_plane =
        |local: Plane| Plane::new(apply_point(&frame, local.origin), apply_vector(&frame, local.x), apply_vector(&frame, local.y)).unwrap();
    let shown = selected_plane(preview.after.sketch(id).unwrap().plane);
    assert!(
        shown.origin.dist(expected.origin) < 1e-7,
        "expected {expected:?}, shown {shown:?}, primary {:?}, commands {commands:?}",
        preview.after.sketch(id).unwrap().plane
    );
    assert!(shown.x.dist(expected.x) < 1e-7 && shown.y.dist(expected.y) < 1e-7);
    assert_eq!(h.app.session.doc.to_json(), before);
    h.frames(6);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.tree.redefine.is_none());
    assert_eq!(h.app.session.doc.sketch(id).unwrap(), &raw);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let shown = selected_plane(h.app.session.model.state().sketch(id).unwrap().plane);
    assert!(shown.origin.dist(expected.origin) < 1e-7);
    assert!(shown.x.dist(expected.x) < 1e-7 && shown.y.dist(expected.y) < 1e-7);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.to_json(), before);
}

/// Issue #489: extrude, sketch a rectangle over the whole top face (its corners snap to the
/// face's projected boundary), extrude it up as a Join, then pick the new top face for a sketch.
#[test]
fn picked_top_face_of_a_stacked_join_extrude_takes_a_sketch() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[40,40]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"distance":10,"name":"First"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    let pick_face = |h: &mut Harness, z: f64| {
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.step(&json!({"click":{"world":[20,20,z]}})).unwrap();
        h.settle();
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone());
        let sketch = h.app.session.active_sketch.unwrap_or_else(|| panic!("top face at z={z} must take a sketch: {error:?}"));
        let FeatureKind::Sketch { plane: PlaneRef::Face { anchor: Some(_), .. }, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else {
            panic!("the top face at z={z} must give a certified attachment");
        };
        sketch
    };
    pick_face(&mut h, 10.);
    h.step(&json!({"start":"sketch.rectangle.two_point"})).unwrap();
    h.step(&json!({"click":{"world":[0,0,10]}})).unwrap();
    h.step(&json!({"click":{"world":[40,40,10]}})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"distance":10,"operation":"join","name":"Second"})).unwrap();
    assert_eq!(h.app.session.model.state().bodies.len(), 1);
    h.settle();
    let top = pick_face(&mut h, 20.);
    let FaceAttachmentStatus::Healthy { plane, .. } = h.app.session.placed_document().sketch_face_attachment(top, &h.app.session.model) else {
        panic!("attachment must be healthy");
    };
    assert!((plane.origin.z - 20.).abs() < 1e-9);
}

#[test]
fn live_redefine_editor_survives_host_toggles_and_reserves_only_its_current_visible_footprint() {
    fn assert_live(h: &Harness, sketch: u64, commands: &[(String, Value)]) -> egui::Rect {
        assert_eq!(h.app.tree.redefine, Some(sketch));
        assert_eq!(crate::sketch_attachment_ui::commands(&h.app).as_deref(), Some(commands));
        let rect = h.app.viewport.dialog_rect.expect("the live redefine editor must actually paint");
        assert!(rect.is_positive() && rect.is_finite());
        assert_eq!(crate::scenario::rect_of("dialog:outer"), Some(rect));
        if h.app.universal_panel_host_enabled() {
            let usable = crate::shell::host_usable(&h.app).unwrap();
            assert!(usable.obstacles.contains(&crate::panel_runtime::logical_rect(rect)));
            assert!(usable.free.iter().all(|piece| !crate::panel_runtime::egui_rect(*piece).intersect(rect).is_positive()));
        }
        rect
    }
    for scale in [1.0, 2.0] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1400,"height":1000}));
        let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
        h.app.finish_sketch();
        h.settle();
        h.ctx.set_pixels_per_point(scale);
        crate::panel_runtime::enable_host_specimen(&mut h.app, "docks").unwrap();
        h.frames(3);
        h.ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        let document = h.app.session.doc.clone();
        let revision = h.app.session.revision;
        let undo = h.app.session.undo.len();
        let before = crate::shell::host_usable(&h.app).unwrap();
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frame();
        assert_eq!(h.app.tree.redefine, Some(sketch));
        assert!(h.app.tree.redefine_draft.is_some());
        assert!(h.app.viewport.dialog_rect.is_none(), "the first invisible sizing pass cannot reserve a dialog footprint");
        assert!(crate::scenario::rect_of("dialog:outer").is_none());
        assert_eq!(crate::shell::host_usable(&h.app).unwrap(), before);
        h.frame();
        let initial = h.app.viewport.dialog_rect.expect("the next pass paints the actual editor");
        assert_eq!(crate::scenario::rect_of("dialog:outer"), Some(initial));
        h.step(&json!({"widget":"Use XZ plane"})).unwrap();
        let commands = crate::sketch_attachment_ui::commands(&h.app).unwrap();
        assert_eq!(commands, vec![("sketch.redefine".into(), json!({"sketch":sketch,"plane":"XZ"}))]);
        assert_live(&h, sketch, &commands);

        h.app.disable_universal_panel_host().unwrap();
        h.frames(3);
        assert_live(&h, sketch, &commands);
        h.app.enable_universal_panel_host(crate::panel_runtime::HostOptions::default()).unwrap();
        h.frame();
        assert_live(&h, sketch, &commands);
        h.frames(3);
        let mounted = assert_live(&h, sketch, &commands);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &document));
        assert_eq!(h.app.session.revision, revision);
        assert_eq!(h.app.session.undo.len(), undo, "host toggles cannot apply or cancel the pending redefine command");
        let cancel = crate::scenario::handle_at("dialog:cancel").unwrap();
        assert!(mounted.contains(cancel));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.tree.redefine.is_none() && h.app.tree.redefine_draft.is_none());
        assert!(h.app.viewport.dialog_rect.is_none());
        assert!(crate::scenario::rect_of("dialog:outer").is_none());
        assert!(
            !crate::shell::host_usable(&h.app).unwrap().obstacles.contains(&crate::panel_runtime::logical_rect(mounted)),
            "a producer that no longer paints cannot leave a phantom dialog reservation"
        );
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &document));
        assert_eq!(h.app.session.revision, revision);
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

#[test]
fn plane_redefinition_uses_dense_card_and_keeps_command_preview_cancel_and_ok() {
    use crate::scenario;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    let before = h.app.session.doc.to_json();
    for apply in [false, true] {
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frames(5);
        for rect in ["dialog:header", "dialog:hint:tool", "dialog:field:Plane", "dialog:footer"] {
            assert!(scenario::rect_of(rect).is_some(), "{rect}");
        }
        assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
        h.step(&json!({"widget":"Use XZ plane"})).unwrap();
        h.frames(3);
        assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap(), vec![("sketch.redefine".into(), json!({"sketch":sketch,"plane":"XZ"}))]);
        assert_eq!(h.app.session.doc.to_json(), before, "candidate is scratch preview only");
        h.step(&json!({"click":{"handle":if apply { "dialog:ok" } else { "dialog:cancel" }}})).unwrap();
        assert!(h.app.tree.redefine.is_none());
        if apply {
            assert_ne!(h.app.session.doc.to_json(), before);
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert_eq!(h.app.session.doc.to_json(), before);
    }
}

/// #25157: a sketch moved from XY to XZ stands upside down there (XZ runs the sketch's y axis
/// along -Z), and the panel had no way to turn it. Its Flip row sends `sketch.redefine`'s `flip`:
/// Vertical puts the sketch upright, and Auto leaves the command's choice as before.
#[test]
fn redefine_panel_flip_turns_a_sketch_moved_onto_xz_upright() {
    use crate::scenario;
    use crate::sketch_attachment_ui::Flip;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("solid.extrude", json!({"distance":5})).unwrap();
    let z_range = |h: &mut Harness| {
        let m = h.app.run("inspect.measure", json!({})).unwrap();
        let b = &m["bodies"][0]["bbox"];
        [b["min"][2].as_f64().unwrap(), b["max"][2].as_f64().unwrap()]
    };
    let near = |a: [f64; 2], b: [f64; 2]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
    for (flip, option, sent, z) in
        [(Flip::Auto, "dialog:Flip:Auto", None, [-20.0, -10.0]), (Flip::Vertical, "dialog:Flip:Vertical", Some(json!("x")), [10.0, 20.0])]
    {
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frames(5);
        // The row is there from the start, and a choice made before the plane applies to it.
        let plane_buttons = scenario::rect_of("dialog:button::Reattach selected face");
        h.step(&json!({"click":{"handle":"dialog:Flip"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":option}})).unwrap();
        h.frames(3);
        h.step(&json!({"widget":"Use XZ plane"})).unwrap();
        h.frames(3);
        assert_eq!(scenario::rect_of("dialog:button::Reattach selected face"), plane_buttons, "choosing a plane moves no button");
        let draft = h.app.tree.redefine_draft.as_ref().unwrap();
        assert_eq!(draft.flip, flip);
        let params = &crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1;
        assert_eq!(params.get("flip"), sent.as_ref(), "{params}");
        assert_eq!(h.app.preview.error, None);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert!(h.app.tree.redefine.is_none(), "applied");
        let got = z_range(&mut h);
        assert!(near(got, z), "{flip:?}: z {got:?}, expected {z:?}");
        h.app.run("edit.undo", json!({})).unwrap();
    }
    // A face already faces outward and the command refuses a flip there: the panel sends none.
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    let draft = h.app.tree.redefine_draft.as_mut().unwrap();
    draft.candidate = Some(json!({"face":[20,0,15],"body":"Body1","index":0,"path":[]}));
    draft.flip = Flip::Vertical;
    assert!(draft.commands(&h.app.session.doc).unwrap()[0].1.get("flip").is_none());
}

/// #25157: every Flip choice shows whole in the dropdown at 1280x720, in each language the panel
/// is translated into: its text, the arrow and the padding fit the control.
#[test]
fn redefine_panel_flip_choices_fit_their_dropdown_in_every_language() {
    use crate::scenario;
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1280,"height":720}));
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    let t = solidcraft_theme::Tokens::get();
    let font = egui::FontId::proportional(t.font_label);
    for language in ["en", "ar", "de", "he", "ja", "ko", "pl", "vi", "zh"] {
        h.app.preferences.language = language.into();
        crate::browser::redefine_sketch(&mut h.app, sketch);
        h.frames(5);
        // The buttons' text is translated: pick the plane as a pick in the view does.
        h.app.run("select.set", json!({"items":[{"type":"plane","name":"XZ"}]})).unwrap();
        h.frames(3);
        let _scope = solidcraft_ui_text::scope(language);
        // The row's rects are named by its label as shown, in this language.
        let name = tr!("sketch_panel.flip");
        let control =
            scenario::rect_of(&format!("dialog:control:{name}")).unwrap_or_else(|| panic!("{language}: the Flip row is in view at 1280x720"));
        let label = scenario::rect_of(&format!("dialog:label:{name}")).unwrap_or_else(|| panic!("{language}: the Flip row has its label"));
        let width = h.ctx.debug_painter().layout_no_wrap(name.to_owned(), font.clone(), t.form_ink).size().x;
        assert!(width <= label.width(), "{language}: the label `{name}` needs {width:.1} pt, its column has {:.1}", label.width());
        for text in
            [tr!("sketch_panel.flip_auto"), tr!("sketch_panel.flip_vertical"), tr!("sketch_panel.flip_horizontal"), tr!("sketch_panel.flip_off")]
        {
            let width = h.ctx.debug_painter().layout_no_wrap(text.to_owned(), font.clone(), t.form_ink).size().x;
            let need = width + t.space_24 + t.space_8;
            assert!(need <= control.width(), "{language}: `{text}` needs {need:.1} pt, the dropdown has {:.1}", control.width());
        }
        crate::sketch_attachment_ui::clear(&mut h.app);
        h.frames(2);
    }
}

/// #14675: a construction plane built from a sketch made after this one. The panel says the
/// sketch moves after the plane, the preview has no error, and OK moves it there and redefines it.
#[test]
fn redefine_panel_moves_the_sketch_after_a_later_plane_and_says_so() {
    use crate::scenario;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Sketch4"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("sketch.create", json!({"plane":"XZ","name":"Sketch5"})).unwrap();
    let line = h.app.run("sketch.line", json!({"points":[[0,0],[0,40]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
    h.app.finish_sketch();
    h.app.run("construct.plane.along_path", json!({"path":{"sketch":"Sketch5","curve":line},"t":0.5,"name":"Plane5"})).unwrap();
    let order = |h: &Harness| h.app.session.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
    assert_eq!(order(&h), ["Sketch4", "Sketch5", "Plane5"]);
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(5);
    assert!(scenario::rect_of("dialog:hint:moves_sketch").is_none(), "no hint before a plane is chosen");
    h.step(&json!({"widget":"Plane5"})).unwrap();
    h.settle();
    h.frames(3);
    assert!(scenario::rect_of("dialog:hint:moves_sketch").is_some(), "the panel says the sketch moves");
    assert_eq!(h.app.preview.error, None);
    assert_eq!(order(&h), ["Sketch4", "Sketch5", "Plane5"], "the preview moves nothing");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.tree.redefine.is_none(), "applied");
    assert_eq!(order(&h), ["Sketch5", "Plane5", "Sketch4"]);
}

/// #5103: Redefine Sketch Plane names the plane a sketch is on now, not only "no body-face
/// attachment": an origin plane, a construction plane, and planes built from them.
#[test]
fn redefine_panel_names_the_plane_a_sketch_is_on() {
    use crate::sketch_attachment_ui::plane_description;
    let mut h = Harness::new();
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"})).unwrap();
    for (plane, expected) in [("XZ", "The XZ plane"), ("Shelf", "Shelf")] {
        let id = h.app.run("sketch.create", json!({"plane": plane})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let FeatureKind::Sketch { plane: on, .. } = &h.app.session.doc.feature(id).unwrap().kind else { panic!("a sketch") };
        assert_eq!(plane_description(&h.app.session.doc, on), expected, "{plane}");
    }
    let xy = Box::new(PlaneRef::Origin { name: "XY".into() });
    let offset = PlaneRef::Offset { base: xy.clone(), distance: "12 mm".into() };
    assert_eq!(plane_description(&h.app.session.doc, &offset), "The XY plane, offset by 12 mm");
    assert_eq!(plane_description(&h.app.session.doc, &PlaneRef::Flipped { base: xy, about_y: false }), "The XY plane, from its other side");
}

/// The panel's "Current plane" value wraps and its row grows: a name longer than the control
/// column is shown on every line it takes, not clipped to the first.
#[test]
fn redefine_panel_current_plane_row_grows_for_a_long_plane_name() {
    use crate::scenario;
    let mut h = Harness::new();
    let name = "Bracket mounting plane offset above the base plate";
    h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": name})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane": name})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(5);
    let row = scenario::rect_of("dialog:row:Current plane").expect("the panel names the current plane");
    let control = scenario::rect_of("dialog:control:Current plane").unwrap();
    assert!(row.height() > solidcraft_theme::Tokens::get().control_height, "the long name wraps and the row grows: {row:?}");
    assert!(row.contains_rect(control));
    assert!(scenario::rect_of("dialog:field:Plane").unwrap().top() >= row.bottom(), "the Plane field sits below the grown row");
}

/// Preferences › Sketch › "Sketching on a part's face makes that part active" (#10215): a face of
/// a part's body picked for Create Sketch while the design is active puts the sketch in the part,
/// which stays active; off, the sketch belongs to the design.
#[test]
fn face_pick_makes_its_part_active_only_with_the_preference() {
    for on in [true, false] {
        let mut h = Harness::new();
        h.app.set_origin_shown(false);
        h.app.session.auto_project = false;
        h.app.preferences.sketch_face_activates_part = on;
        let part = h.app.run("component.create", json!({"name":"Part"})).unwrap();
        let (component, occurrence) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"PartBox"})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.settle();
        h.step(&json!({"start":"sketch.create"})).unwrap();
        h.step(&json!({"click":{"world":[3,4,10]}})).unwrap();
        let sketch = h.app.session.active_sketch.expect("the picked face takes a sketch");
        let owner = h.app.session.doc.feature(sketch).unwrap().component;
        if on {
            assert_eq!(owner, component);
            assert_eq!((h.app.session.active_component, h.app.session.active_occurrence_path.clone()), (component, Some(vec![occurrence])));
        } else {
            assert_eq!((owner, h.app.session.active_component), (0, 0));
        }
        h.app.finish_sketch();
        assert_eq!(h.app.session.active_component, if on { component } else { 0 }, "the part stays active as after Activate");
    }
}

/// #12540: a plane or a flat face picked in the view while Redefine Sketch Plane is open fills
/// its Plane field; a pick that was already there when the panel opened does not.
#[test]
fn redefine_panel_takes_a_plane_or_face_picked_in_the_view() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.session.auto_project = false;
    h.app.preferences.origin_plane_names = crate::prefs::OriginPlaneNames::TopFrontRight;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0],"body_name":"Block"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XZ","offset":30,"name":"Front30"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[20,20],"p1":[30,25]})).unwrap();
    h.app.finish_sketch();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    assert!(crate::viewport::origin_planes(&h.app).is_empty());
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    assert!(crate::sketch_attachment_ui::commands(&h.app).is_none(), "a selection from before the panel opened is not a pick");

    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "Front30".into(), feature: None }];
    h.frames(2);
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap(), vec![("sketch.redefine".into(), json!({"sketch":sketch,"plane":"Front30"}))]);

    // Only the open panel reveals the hidden origin. Its XY plane is under the box's top face.
    let origin = crate::viewport::origin_planes(&h.app);
    assert_eq!(origin.len(), 3);
    let (_, _, quad) = origin.into_iter().find(|(name, _, _)| *name == "XY").unwrap();
    let at = (quad[2].x * 0.5).min(5.0);
    h.step(&json!({"click":{"world":[at,at,0]}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.session.selection.first(), Some(solidcraft_engine::Sel::Plane { name, .. }) if name == "XY"));
    let draft = h.app.tree.redefine_draft.as_ref().unwrap();
    assert_eq!(draft.label, "Top");
    assert_eq!(draft.commands(&h.app.session.doc).unwrap()[0].1["plane"], "XY");

    h.app.session.selection.clear();
    h.frames(2);
    h.step(&json!({"click":{"world":[-7,-6,10]}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.session.selection.first(), Some(solidcraft_engine::Sel::Face { body, .. }) if body == "Block"));
    let commands = crate::sketch_attachment_ui::commands(&h.app).expect("the picked face fills the Plane field");
    assert_eq!(commands[0].1["plane"]["body"], "Block", "{commands:?}");
    // A plane selected ahead of the face does not take the field from the face.
    let face = h.app.session.selection.first().cloned().unwrap();
    h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "Front30".into(), feature: None }, face];
    h.frames(2);
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1["plane"]["body"], "Block");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.tree.redefine.is_none());
    assert!(crate::viewport::origin_planes(&h.app).is_empty());
    assert!(h.app.session.model.result(sketch).unwrap().error.is_none());
}

#[test]
fn redefine_panel_takes_repeated_explicit_plane_picks() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("select.set", json!({"items":[{"type":"plane","name":"YZ"}]})).unwrap();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    assert!(crate::sketch_attachment_ui::commands(&h.app).is_none(), "opening the panel does not consume its preselection");

    // Viewport clicks use select.set even when the selected plane has not changed.
    crate::viewport::select(&mut h.app, Some(solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }), false, false);
    h.frames(2);
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1["plane"], "YZ");

    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    h.frames(2);
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1["plane"], "XZ");
    crate::viewport::select(&mut h.app, Some(solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }), false, false);
    h.frames(2);
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1["plane"], "YZ", "a repeated pick replaces the panel button's candidate");
}

#[test]
fn plane_redefinition_takes_an_offset_from_the_chosen_plane() {
    use crate::scenario;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(5);
    assert!(scenario::rect_of("dialog:widget:Offset").is_some(), "the panel draws the Offset field");
    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    h.app.tree.redefine_draft.as_mut().unwrap().offset = " 10 mm ".into();
    h.frames(3);
    assert_eq!(
        crate::sketch_attachment_ui::commands(&h.app).unwrap(),
        vec![("sketch.redefine".into(), json!({"sketch":sketch,"plane":"XZ","offset":"10 mm"}))]
    );
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.tree.redefine.is_none());
    let on = h.app.session.doc.feature(sketch).map(|feature| format!("{:?}", feature.kind)).unwrap();
    assert!(on.contains("Offset"), "{on}");

    // In an inch design a bare number is inches.
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    h.step(&json!({"widget":"Use XY plane"})).unwrap();
    h.app.tree.redefine_draft.as_mut().unwrap().offset = "2".into();
    let sent = crate::sketch_attachment_ui::commands(&h.app).unwrap()[0].1["offset"].as_str().unwrap().to_string();
    let mm = h.app.session.doc.eval(&sent, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((mm - 50.8).abs() < 1e-9, "{sent} is {mm} mm");
}

#[test]
fn plane_redefinition_offset_hints_zero_in_the_designs_unit_and_stays_empty() {
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","offset":"7 mm"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    let hint = |h: &Harness| crate::sketch_attachment_ui::offset_hint(&h.app.session.doc);

    // The field stays empty, which is no offset: only its hint shows zero with the unit.
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    assert!(crate::scenario::rect_of("dialog:widget:Offset").is_some(), "the panel draws the Offset field");
    assert_eq!(h.app.tree.redefine_draft.as_ref().unwrap().offset, "");
    assert_eq!(hint(&h), "0 mm");
    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    assert_eq!(crate::sketch_attachment_ui::commands(&h.app).unwrap(), vec![("sketch.redefine".into(), json!({"sketch":sketch,"plane":"XZ"}))]);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();

    // In an inch design the hint is in inches.
    h.app.run("document.units", json!({"units":"in"})).unwrap();
    assert_eq!(hint(&h), "0 in");
}

/// #30297: with no new plane chosen, a typed offset moves the sketch along the plane it is on.
/// The view keeps that plane lit, the preview shows the sketch there, and OK applies it.
#[test]
fn plane_redefinition_takes_an_offset_alone_and_keeps_the_plane() {
    use crate::sketch_attachment_ui::{commands, highlighted};
    let mut h = Harness::new();
    h.app.session.auto_project = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0],"body_name":"Block"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":{"face":[2,3,10]},"offset":"10"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[5,5]})).unwrap();
    h.app.finish_sketch();
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    assert!(commands(&h.app).is_none(), "nothing is changed yet");
    h.app.tree.redefine_draft.as_mut().unwrap().offset = "-50".into();
    h.app.tree.redefine_draft.as_mut().unwrap().flip = crate::sketch_attachment_ui::Flip::Vertical;
    h.settle();
    assert_eq!(commands(&h.app).unwrap(), vec![("sketch.redefine".into(), json!({"sketch":sketch,"offset":"-50","author_path":[]}))]);
    assert!(h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
    assert_eq!(highlighted(&h.app).len(), 1, "the face it stays on is still lit");
    h.step(&json!({"until":{"count":{"name":"sketch_preview_curves","value":4}}})).unwrap();
    let shown: Vec<f64> = h.app.preview.sketches.iter().map(|s| s.sketch.plane.origin.z).collect();
    assert!(matches!(shown[..], [z] if (z + 40.0).abs() < 1e-9), "the view draws the sketch where it will land: {shown:?}");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.tree.redefine.is_none(), "OK applies the offset");
    let at = h.app.session.model.state().sketch(sketch).unwrap().plane;
    assert!((at.origin.z + 40.0).abs() < 1e-9, "50 mm below the face at 10 mm: {at:?}");
    let FeatureKind::Sketch { plane: on, .. } = &h.app.session.doc.feature(sketch).unwrap().kind else { panic!("a sketch") };
    assert!(matches!(on, PlaneRef::Offset { base, .. } if matches!(**base, PlaneRef::Face { anchor: Some(_), .. })), "still on the face: {on:?}");
    // Flip is not sent for a sketch that stays on its face, so it is grey there and says why; a
    // plane it can be turned on enables it.
    let flip_disabled = |h: &Harness| {
        let tree = h.output.accesskit_update.as_ref().unwrap();
        let flip = tree.nodes.iter().find(|(_, node)| node.role() == egui::accesskit::Role::ComboBox && node.label() == Some("Flip"));
        flip.expect("the Flip choice").1.is_disabled()
    };
    let why = crate::tr!("sketch_panel.flip_on_face");
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.app.tree.redefine_draft.as_mut().unwrap().offset = "-20".into();
    h.settle();
    assert!(flip_disabled(&h), "no plane is picked: the sketch stays on its face");
    assert!(h.widget(why).is_some(), "the panel says why Flip is grey");
    h.step(&json!({"widget":"Use XY plane"})).unwrap();
    h.settle();
    assert!(!flip_disabled(&h), "XY is picked");
    assert!(h.widget(why).is_none(), "and Flip has its usual hint");
}

/// Plane at Angle on a face whose history can't name it is refused as Create Sketch is, and its
/// panel offers the same way out: "Use fixed plane" under the refusal, then a plane turned from
/// the face's plane as it is now, with no attachment that could claim the wrong face (#29494).
#[test]
fn plane_at_angle_on_unsupported_modified_face_offers_explicit_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Modified"})).unwrap();
    h.app.run("solid.box", json!({"length":6,"width":4,"height":5,"corner":[4,3,5],"operation":"cut","targets":["Modified"]})).unwrap();
    h.app.run("solid.split_face", json!({"body":"Modified","faces":[[2,5,10]],"plane":{"origin":[7,0,0],"normal":[1,0,0]}})).unwrap();
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"construct.plane.at_angle"})).unwrap();
    h.step(&json!({"click":{"world":[8.5,1.5,10]}})).unwrap();
    h.frames(2);
    let picked = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()).cloned();
    assert!(matches!(picked(&h), Some(solidcraft_engine::Sel::Face { .. })), "the split piece of the top is the Plane pick");
    assert!(h.widget("Use fixed plane").is_none(), "nothing refused yet");
    if let Some(d) = h.app.dialog.as_mut() {
        d.inputs[1].items = vec![solidcraft_engine::Sel::Axis { name: "X".into(), feature: None }];
        if let crate::dialogs::Kind::AnglePlane { angle, .. } = &mut d.kind {
            *angle = "30 deg".into();
        }
    }
    // Plane at Angle previews as it goes: the preview is refused, and the panel offers the way out.
    h.frames_after_preview(4);
    let refusal = |h: &Harness| h.app.dialog.as_ref().and_then(|d| d.error.clone()).or_else(|| h.app.preview.error.clone());
    let refused = refusal(&h).expect("the face can't keep an attachment");
    assert!(refused.contains("can't keep an attachment"), "{refused}");
    assert!(h.widget("Use fixed plane").is_some(), "the refusal offers its way out");
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
    h.step(&json!({"widget":"Use fixed plane"})).unwrap();
    h.frames_after_preview(4);
    assert_eq!(refusal(&h), None, "chosen: the refusal is answered");
    assert_eq!(h.app.preview.answer(), Some(Ok(())), "the fixed plane previews");
    assert!(h.widget("Use fixed plane").is_none(), "chosen: the button goes, its explanation stays");
    let picked_face = picked(&h);
    assert!(matches!(picked_face, Some(solidcraft_engine::Sel::Face { .. })), "the face stays picked");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.settle();
    assert!(h.app.dialog.is_none(), "OK makes the plane");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let made = h.app.session.doc.features.last().unwrap();
    let FeatureKind::ConstructionPlane { plane } = &made.kind else { panic!("Plane at Angle makes a construction plane") };
    let PlaneRef::AtAngle { base, .. } = plane else { panic!("a plane at an angle to the face's plane: {plane:?}") };
    let PlaneRef::Custom { plane: fixed } = &**base else {
        panic!("fixed choice must never create a durable-looking Face reference: {plane:?}");
    };
    assert!((fixed.origin.z - 10.0).abs() < 1e-7, "the face's plane as it is now");
    assert!(h.app.session.model.result(made.id).unwrap().error.is_none());
    let (_, _, turned) =
        solidcraft_engine::view::construction_planes(&h.app.session).into_iter().find(|(id, _, _)| *id == made.id).expect("the plane is shown");
    // Turned 30 degrees from the face's plane: the normals meet at cos 30 = 0.8660254...
    let cos = turned.normal().dot(cad_values::Vec3::Z).abs();
    assert!((cos - 0.866_025_403_784_438_6).abs() < 1e-6, "turned 30 degrees from the face's plane: cos {cos}");

    // Edit Feature keeps the fixed plane it was made from, not the face lying at its origin
    // (which can't keep an attachment): only the angle changes.
    // The face is still selected when Edit Feature opens: it doesn't stand in for the fixed plane.
    let id = made.id;
    if let Some(face) = picked_face.clone() {
        h.app.session.selection = vec![face];
    }
    let mut edit = crate::dialogs::for_feature(&h.app, id, None).expect("the plane opens for editing");
    assert!(edit.inputs[0].items.is_empty(), "no face stands in for the fixed plane: {:?}", edit.inputs[0].items);
    if let crate::dialogs::Kind::AnglePlane { angle, .. } = &mut edit.kind {
        *angle = "45 deg".into();
    }
    let commands = crate::dialogs::apply_commands(&h.app, &edit).expect("the edit builds");
    let base = commands
        .iter()
        .find_map(|(_, p)| p.get("base").or_else(|| p.get("params").and_then(|q| q.get("base"))))
        .expect("the base goes with the edit");
    assert!(base.get("face").is_none() && base.get("x_dir").is_some(), "the saved fixed plane: {base}");
}

/// Another refusal with a face picked (no attachment problem) offers no fixed plane on Plane at
/// Angle: the button answers only the refusal that names it.
#[test]
fn plane_at_angle_on_a_good_face_offers_no_fixed_plane() {
    let mut h = Harness::new();
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Plain"})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    h.step(&json!({"start":"construct.plane.at_angle"})).unwrap();
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    h.frames(4);
    let picked = h.app.dialog.as_ref().and_then(|d| d.inputs.first()).and_then(|i| i.items.first()).cloned();
    assert!(matches!(picked, Some(solidcraft_engine::Sel::Face { .. })), "a face is the Plane pick");
    if let Some(d) = h.app.dialog.as_mut() {
        d.error = Some("the angle is out of range".into());
    }
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.error.is_some()), "the refusal is shown");
    assert!(h.widget("Use fixed plane").is_none());
}

/// #30297: a sketch on a face says where it is in words ("A face of Block, offset by 10 mm",
/// not "Attached to Block / Root"), and the view lights that face until a new plane is chosen.
#[test]
fn redefine_panel_names_and_lights_the_face_a_sketch_is_on() {
    use crate::sketch_attachment_ui::{highlighted, plane_description};
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    h.app.session.auto_project = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0],"body_name":"Block"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":{"face":[2,3,10]},"offset":"10"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[5,5]})).unwrap();
    h.app.finish_sketch();
    let FeatureKind::Sketch { plane: on, .. } = h.app.session.doc.feature(sketch).unwrap().kind.clone() else { panic!("a sketch") };
    assert!(matches!(&on, PlaneRef::Offset { base, .. } if matches!(**base, PlaneRef::Face { anchor: Some(_), .. })), "{on:?}");
    assert_eq!(plane_description(&h.app.session.doc, &on), "A face of Block, offset by 10 mm", "a bare stored offset is millimetres");
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
    assert!(highlighted(&h.app).is_empty(), "nothing is lit while the panel is closed");
    let drawn = |h: &Harness| crate::viewport::build_highlight(&h.app).merged().tris.len();
    assert_eq!(drawn(&h), 0, "nothing selected, nothing drawn lit");

    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(3);
    assert!(drawn(&h) > 0, "the view draws the face lit");
    assert!(crate::scenario::rect_of("dialog:row:Current plane").is_some(), "the panel names the current plane");
    assert!(crate::scenario::rect_of("dialog:row:Attachment").is_none(), "no body and placement path in its place");
    assert!(crate::scenario::rect_of("dialog:hint:offset_from_new").is_some(), "the Offset field says it is the new offset");
    let lit = highlighted(&h.app);
    let [Sel::Face { body, index, .. }] = lit.as_slice() else { panic!("one face is lit: {lit:?}") };
    assert_eq!(body, "Block");
    let index = *index;
    assert!(h.app.highlighted().iter().any(|item| matches!(item, Sel::Face { index: i, .. } if *i == index)), "the view lights it");

    // The lit face is the one the sketch is on: picking it in the view picks the same face, and
    // with a new plane chosen nothing is lit any more.
    h.step(&json!({"click":{"world":[-7,-6,10]}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.session.selection.first(), Some(Sel::Face { body, index: i, .. }) if body == "Block" && *i == index));
    assert!(crate::sketch_attachment_ui::commands(&h.app).is_some());
    assert!(highlighted(&h.app).is_empty(), "a chosen plane ends the light");
}

/// #30297: a sketch on an origin plane or a construction plane lights that plane, through the
/// offset it is built with.
#[test]
fn redefine_panel_lights_the_plane_a_sketch_is_built_on() {
    use crate::sketch_attachment_ui::highlighted;
    use solidcraft_engine::Sel;
    let mut h = Harness::new();
    // Made on the XY plane by its other name, which the sketch keeps.
    let on_xy = h.app.run("sketch.create", json!({"plane":"top","offset":"7 mm"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":10,"name":"Shelf"})).unwrap();
    let shelf = h.app.session.doc.features.iter().find(|f| f.name == "Shelf").map(|f| f.id).unwrap();
    let on_shelf = h.app.run("sketch.create", json!({"plane":"Shelf"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.app.finish_sketch();

    crate::browser::redefine_sketch(&mut h.app, on_xy);
    h.frames(3);
    assert_eq!(highlighted(&h.app), vec![Sel::Plane { name: "XY".into(), feature: None }]);
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(highlighted(&h.app).is_empty(), "closing the panel ends the light");

    crate::browser::redefine_sketch(&mut h.app, on_shelf);
    h.frames(3);
    assert_eq!(highlighted(&h.app), vec![Sel::Plane { name: "Shelf".into(), feature: Some(shelf) }]);
    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    assert!(highlighted(&h.app).is_empty(), "a chosen plane ends the light");
}

#[test]
fn palette_plane_previews_without_changing_visibility_and_asks_before_finishing() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    let id = h.app.run("sketch.create", json!({"plane":"XY","offset":"7 mm"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[10,10],"p1":[30,20]})).unwrap();
    h.frames(4);
    let field = "sketch_palette:plane";
    h.step(&json!({"move":{"handle":field}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.hovered_sketch_plane, Some((h.app.session.uid, id)));
    assert!(!h.app.origin_shown());
    crate::test_support::click(&mut h, field);
    crate::test_support::click(&mut h, "dialog:cancel");
    assert_eq!(h.app.session.active_sketch, Some(id));
    assert!(h.app.tree.redefine.is_none());
    crate::test_support::click(&mut h, field);
    crate::test_support::click(&mut h, "dialog:ok");
    h.settle();
    assert_eq!(h.app.session.active_sketch, None);
    assert_eq!(h.app.tree.redefine, Some(id));
    h.step(&json!({"widget":"Use XZ plane"})).unwrap();
    crate::test_support::click(&mut h, "dialog:cancel");
    assert!(matches!(h.app.session.doc.feature(id).unwrap().kind, FeatureKind::Sketch { plane: PlaneRef::Offset { .. }, .. }));
}

/// The saved fixed plane is where the sketch is, its offset included, so the offset the panel
/// showed before is not added to it a second time (#30297).
#[test]
fn the_saved_fixed_plane_does_not_take_the_shown_offset_again() {
    use crate::sketch_attachment_ui::commands;
    let mut h = Harness::new();
    h.app.session.auto_project = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0],"body_name":"Block"})).unwrap();
    let sketch = h.app.run("sketch.create", json!({"plane":{"face":[2,3,10]},"offset":"10"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[5,5]})).unwrap();
    h.app.finish_sketch();
    let at = |h: &Harness| h.app.session.model.state().sketch(sketch).unwrap().plane.origin.z;
    assert!((at(&h) - 20.0).abs() < 1e-9);
    crate::browser::redefine_sketch(&mut h.app, sketch);
    h.frames(4);
    h.step(&json!({"widget":"Use saved fixed plane"})).unwrap();
    h.settle();
    let params = commands(&h.app).unwrap()[0].1.clone();
    assert!(params.get("plane").is_some() && params.get("offset").is_none(), "{params}");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.tree.redefine.is_none(), "{:?}", h.app.preview.error);
    assert!((at(&h) - 20.0).abs() < 1e-9, "it stays where it was: {}", at(&h));
}
