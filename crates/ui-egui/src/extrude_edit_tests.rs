//! Exercise the actual feature editor, including frames rendered before OK.
use crate::scenario::Harness;
use cad_geom::det::DetMath;
use serde_json::{Value, json};
use solidcraft_engine::doc::{Extent, FeatureKind};
use solidcraft_engine::geom::MeshGeom;

fn make(params: Value) -> Harness {
    make_in(Harness::new(), params)
}
fn make_in(mut h: Harness, params: Value) -> Harness {
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut p = json!({"sketch":"Base","distance":"10 mm","operation":"new","name":"Depth","body_name":"Main"});
    p.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("solid.extrude", p).unwrap();
    h.frames(4);
    h
}
fn extent(h: &Harness) -> Extent {
    let FeatureKind::Extrude { extent, .. } = &h.app.session.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
    extent.clone()
}
fn open(h: &mut Harness) {
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Depth"}})).unwrap();
    h.frames(8);
}

#[test]
fn clearing_edited_extrude_offset_keeps_the_field_available_for_replacement() {
    for params in [json!({"start_offset":"5 mm"}), json!({"start_offset":"0 mm"}), json!({"from":[0,0,5],"start_offset":"5 mm"})] {
        let mut h = make(params);
        let original = extent(&h);
        let undo = h.app.session.undo.len();
        open(&mut h);
        h.step(&json!({"click":{"handle":"dialog:Offset"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"key":"Backspace"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("dialog:Offset").is_some(), "clearing a value must keep its field visible");
        h.step(&json!({"text":"7 mm"})).unwrap();
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(extent(&h).start_offset.as_deref(), Some("7 mm"));
        assert_eq!(extent(&h).from, original.from);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(extent(&h), original);
    }
}

#[test]
fn new_extrude_keeps_empty_offset_until_profile_plane_is_selected() {
    let mut h = make(json!({}));
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames(8);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    h.step(&json!({"widget":"Offset"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Offset"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    h.frames(2);
    assert!(crate::scenario::handle_at("dialog:Offset").is_some());
    h.step(&json!({"text":"3 mm"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    h.step(&json!({"widget":"Profile Plane"})).unwrap();
    assert!(crate::scenario::handle_at("dialog:Offset").is_none());
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    let FeatureKind::Extrude { extent, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("extrude") };
    assert!(extent.start_offset.is_none());
    assert!(extent.from.is_none());
}

/// The Offset field keeps the keyboard while a value is typed into it key by key, with the
/// preview rebuilding between the keys (#24287): its keys never reach the shortcuts.
#[test]
fn typing_an_extrude_offset_key_by_key_keeps_the_field_focused() {
    // The profile starts on the 10 mm block, so the automatic operation changes (Join while the
    // offset keeps it in the block, New past it) as the value is typed.
    let mut h = make(json!({}));
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames(8);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    h.step(&json!({"widget":"Offset"})).unwrap();
    h.frames_after_preview(4);
    h.step(&json!({"click":{"handle":"dialog:Offset"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    h.frames_after_preview(4);
    assert!(
        h.app.dialog.as_ref().is_some_and(|d| d.inputs.iter().any(|i| i.label == "Target Bodies")),
        "the profile starts in the block: Join or Cut"
    );
    let offset_id = h.ctx.memory(|m| m.focused()).expect("the Offset editor has focus");
    let mut typed = String::new();
    for c in "12.5 mm".chars() {
        typed.push(c);
        h.step(&json!({"text": c.to_string()})).unwrap();
        h.frames_after_preview(4);
        let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { start, .. }, .. }) = h.app.dialog.as_ref() else {
            panic!("the Extrude dialog closed after {typed:?}");
        };
        assert_eq!(start, &typed, "every key goes into the Offset field");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(offset_id), "the Offset field keeps its ID and the keyboard after {typed:?}");
    }
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.inputs.iter().all(|i| i.label != "Target Bodies")), "past the block the operation is New");
}

#[test]
fn undoing_the_edited_feature_closes_its_editor_and_preserves_redo() {
    let mut h = make(json!({}));
    let feature = h.app.session.doc.find_feature("Depth").unwrap().id;
    open(&mut h);
    assert!(h.app.dialog.is_some());

    h.app.start("edit.undo");
    h.frames(8);
    assert!(h.app.session.doc.feature(feature).is_none());
    assert!(h.app.dialog.is_none(), "a removed feature must not keep an Edit Extrude dialog");
    assert!(h.app.editing_state.is_none());
    assert!(h.app.applying.is_none());
    assert!(!h.app.preview.active);
    assert!(h.app.session.feature_edit_sketch.is_none());
    assert_eq!(h.app.session.redo.len(), 1);
    assert_eq!(h.app.session.doc.features.len(), 1);
    let revision = h.app.session.revision;
    h.frames(8);
    assert_eq!(h.app.session.revision, revision, "closing the stale editor does not change the design");

    h.app.run("edit.redo", json!({})).unwrap();
    assert!(h.app.session.doc.feature(feature).is_some());
    assert!(h.app.dialog.is_none(), "redo does not resurrect the old editor");
    assert_eq!(crate::open_meshing::session_world(&h.app.session).body("Main").unwrap().mesh().bounds().max.z, 10.0);
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "the restored feature can be edited normally");
}

// An editor kept open over an Undo refused its OK and Cancel afterwards, and Redo then lost the
// edited feature's place (#10688): the Undo cancels it first, as starting another tool does.
#[test]
fn undo_that_keeps_the_edited_feature_cancels_its_editor_first() {
    let mut h = make(json!({}));
    let feature = h.app.session.doc.find_feature("Depth").unwrap().id;
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":2,"width":2,"height":2})).unwrap();
    let full = h.app.session.doc.clone();
    open(&mut h);
    h.app.start("edit.undo");
    h.frames(8);
    assert!(h.app.session.doc.feature(feature).is_some());
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
    assert!(h.app.session.feature_edit_sketch.is_none());
    assert_eq!(h.app.session.doc.features.len(), 2);
    assert_eq!(h.app.session.doc.marker, None, "the editor's rollback is put back before the Undo");
    assert_eq!(h.app.session.redo.len(), 1);

    h.app.start("edit.redo");
    h.frames(8);
    assert_eq!(*h.app.session.doc, *full, "Undo then Redo leaves the design as it was");
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "the feature can be edited again");
    assert!(h.app.status.as_ref().is_none_or(|s| !s.0.contains("changed while the feature editor was open")), "{:?}", h.app.status);
}

// A History step while an editor is open moved from the editor's rollback and left OK and
// Cancel refusing the design (#10688): the step cancels the editor, then moves from the marker.
#[test]
fn a_history_step_cancels_the_editor_and_steps_from_the_design_marker() {
    let mut h = make(json!({}));
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":2,"width":2,"height":2})).unwrap();
    open(&mut h);
    assert_eq!(h.app.session.doc.marker, Some(1), "Edit Feature rolls back to the extrude");
    crate::timeline::run_transport(&mut h.app, crate::ui_kit::HistoryTransport::Back);
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
    assert_eq!(h.app.session.doc.marker, Some(2), "one step back from the end, not from the editor's rollback");
    crate::timeline::run_transport(&mut h.app, crate::ui_kit::HistoryTransport::Last);
    h.frames(8);
    assert_eq!(h.app.session.doc.marker, None);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z, 10.0);
}

/// The extrude `Depth` by the parameter `thickness` (10 mm) with a box after it.
fn made_by_a_parameter() -> Harness {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"thickness","expression":"10 mm"})).unwrap();
    let mut h = make_in(h, json!({"distance":"thickness"}));
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":2,"width":2,"height":2})).unwrap();
    h
}

/// The whole design is shown (no editor's rollback left), and the extrude reaches `top`.
fn assert_whole(h: &Harness, top: f64, why: &str) {
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none(), "{why}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.marker, None, "{why}: the later features are back ({:?})", h.app.status);
    let reached = crate::open_meshing::session_world(&h.app.session).body("Main").unwrap().mesh().bounds().max.z;
    assert_eq!(reached, top, "{why}");
}

// A parameter given another value while the editor was open left OK and Cancel refusing the
// design as changed, with the history still rolled back (#38464).
#[test]
fn a_parameter_value_changed_under_an_open_editor_keeps_ok_cancel_and_undo() {
    for ends in ["OK", "Cancel", "undo"] {
        let mut h = made_by_a_parameter();
        open(&mut h);
        assert_eq!(h.app.session.doc.marker, Some(1), "Edit Feature rolls back to the extrude");
        h.app.run("parameters.change", json!({"name":"thickness","expression":"15 mm"})).unwrap();
        h.frames(8);
        assert!(h.app.dialog.is_some(), "the editor stays open");
        match ends {
            "OK" => {
                h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
                h.step(&json!({"key":"A","cmd":true})).unwrap();
                h.step(&json!({"text":"thickness * 2"})).unwrap();
                h.frames(3);
                h.step(&json!({"widget":"OK"})).unwrap();
                assert_whole(&h, 30.0, "OK");
                h.app.run("edit.undo", json!({})).unwrap();
                assert_whole(&h, 15.0, "the feature edit undone");
            }
            "Cancel" => {
                h.step(&json!({"widget":"Cancel"})).unwrap();
                assert_whole(&h, 15.0, "Cancel");
            }
            // Undo closes the editor first, then takes the value back.
            _ => {}
        }
        h.app.start("edit.undo");
        h.frames(8);
        assert_whole(&h, 10.0, "the value undone");
    }
}

// Deleting the edited feature drops its editor. The delete's undo step was taken on the editor's
// rollback with the new value, and has to bring back the whole design (#38464).
#[test]
fn deleting_the_edited_feature_after_a_parameter_change_undoes_to_the_whole_design() {
    let mut h = made_by_a_parameter();
    open(&mut h);
    h.app.run("parameters.change", json!({"name":"thickness","expression":"15 mm"})).unwrap();
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert_whole(&h, 15.0, "the delete undone");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_whole(&h, 10.0, "the value undone");
}

// A value changed while the editor is still being prepared: it opens on the new value, and Cancel does
// not bring the old one back.
#[test]
fn a_parameter_value_changed_while_the_editor_opens_is_kept() {
    let mut h = made_by_a_parameter();
    let feature = h.app.session.doc.find_feature("Depth").unwrap().id;
    // How an editor opened over an unfinished sketch is prepared.
    h.app.prepare_feature_edit(feature, 1, None);
    assert!(h.app.pending_feature_edit.is_some());
    h.app.run("parameters.change", json!({"name":"thickness","expression":"15 mm"})).unwrap();
    let began = std::time::Instant::now();
    while h.app.pending_feature_edit.is_some() && began.elapsed() < std::time::Duration::from_secs(120) {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    h.frames(8);
    assert!(h.app.dialog.is_some(), "the editor opens: {:?}", h.app.status);
    assert_eq!(h.app.session.doc.marker, Some(1));
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_whole(&h, 15.0, "Cancel");
    h.app.run("edit.undo", json!({})).unwrap();
    assert_whole(&h, 10.0, "the value undone");
}

// A design another build saved opens with that build's model and is rebuilt beside the window,
// which takes the rebuild once idle. Taken under an editor opened meanwhile, it left OK and
// Cancel refusing the design as changed, with the marker still rolled back (#29683). The rebuild
// waits for the editor to close, and is taken after it, on the design as OK or Cancel left it.
#[test]
fn an_editor_open_when_another_builds_design_is_rebuilt_keeps_ok_and_cancel() {
    use std::io::{Read as _, Write as _};
    let mut built = make(json!({}));
    // The window leaves the SMLib checks of the last features running beside it, and a model is
    // kept only once they have passed (`Model::saved_now`): a few frames end before them on a
    // loaded machine, so wait for them.
    built.app.session.settle_feature_checks(true);
    let s = &built.app.session;
    let saved = s.model.saved(&s.doc).unwrap();
    let bytes =
        solidcraft_engine::io::write_design_container_with_cache(&s.doc, solidcraft_engine::io::DesignCompression::Fast, None, Some(&saved)).unwrap();
    // Another day's build: another source digest, commit and version in its model's manifest.
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut file = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut file);
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "cache/model.json" {
            let mut manifest: Value = serde_json::from_slice(&data).unwrap();
            manifest["evaluation"] = json!(format!("{}/x86_64-windows", "0".repeat(64)));
            manifest["build"] = json!(format!("{}/x86_64-windows", "1".repeat(40)));
            manifest["app"] = json!("0.1.0-nightly.20200101");
            data = serde_json::to_vec(&manifest).unwrap();
        }
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    let file = file.into_inner();
    for ok in [true, false] {
        let mut h = Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("another-build.sc");
        std::fs::write(&path, &file).unwrap();
        h.app.open_path_async(&path.to_string_lossy());
        // A pointer moving over the window keeps it from being idle until the editor opens, so
        // the rebuild cannot start before, however long the open takes.
        let began = std::time::Instant::now();
        while !h.app.file_load.idle() && began.elapsed() < std::time::Duration::from_secs(120) {
            h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(640.0, 400.0))]);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frame_with(vec![egui::Event::PointerMoved(egui::pos2(641.0, 400.0))]);
        assert!(h.app.session.recheck_waiting(), "opened as that build saved it, rebuilt beside the window once idle");
        open(&mut h);
        assert!(h.app.session.recheck_waiting(), "the rebuild has not started before the editor opened");
        assert_eq!(h.app.session.doc.marker, Some(1), "Edit Feature rolls back to the extrude");
        // The rebuild ends while the editor is open, and the window stays idle for longer than
        // the rebuild waits: 4 s on the harness clock, past the 1.5 s the last pointer move counts
        // as input and the 1.5 s of idle after it.
        let (ended, end) = std::sync::mpsc::channel();
        h.app.session.on_recheck_end(std::sync::Arc::new(move || {
            let _ = ended.send(());
        }));
        h.app.session.begin_recheck();
        end.recv_timeout(std::time::Duration::from_secs(120)).unwrap();
        h.frames(240);
        if ok {
            h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text":"15 mm"})).unwrap();
            h.frames(3);
            h.step(&json!({"widget":"OK"})).unwrap();
        } else {
            h.step(&json!({"widget":"Cancel"})).unwrap();
        }
        assert!(h.app.dialog.is_none() && h.app.editing_state.is_none(), "ok={ok}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(h.app.session.doc.marker, None, "ok={ok}: the marker is back at the end");
        assert_eq!(extent(&h).distance, if ok { "15 mm" } else { "10 mm" });
        assert!(h.app.session.rechecking(), "the rebuild waited for the editor");
        // Once the window is idle again the rebuild is taken: an edited design is rebuilt again
        // first, as it is now.
        let began = std::time::Instant::now();
        while h.app.session.rechecking() && began.elapsed() < std::time::Duration::from_secs(120) {
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(!h.app.session.rechecking(), "ok={ok}: the rebuild is taken after the editor closed");
        // The rebuild of the edited design is the window's own (the one above was started here).
        let quality = crate::prefs::drawn_quality(&h.app);
        let drawn = h.app.session.model.state().bodies.iter().all(|b| b.plan_mesh_in_place_made(quality));
        assert!(drawn || !ok, "what the window draws the rebuild from was made beside the window");
        let top = crate::open_meshing::session_world(&h.app.session).body("Main").unwrap().mesh().bounds().max.z;
        assert_eq!(top, if ok { 15.0 } else { 10.0 });
        assert!(!h.app.session.is_dirty() || ok, "Cancel leaves nothing unsaved");
    }
}

#[test]
fn deleting_the_edited_feature_closes_its_editor_and_undo_restores_the_design() {
    let mut h = make(json!({}));
    let original = h.app.session.doc.clone();
    open(&mut h);
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    let deleted = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.frames(8);
    assert!(h.app.dialog.is_none() && h.app.editing_state.is_none());
    assert!(!h.app.preview.active);
    assert!(std::sync::Arc::ptr_eq(&deleted, &h.app.session.doc), "closing preserves the current document and marker");
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&original, &h.app.session.doc), "Undo restores the document before the temporary editor rollback");
    assert_eq!(crate::open_meshing::session_world(&h.app.session).body("Main").unwrap().mesh().bounds().max.z, 10.0);
}

/// Invert on the Extrude Profiles row selects every drawn profile when none was selected,
/// swaps a partial selection with its complement, and clears a complete selection (#18704).
/// It changes only dialog picks until OK is pressed.
#[test]
fn extrude_profiles_invert_selection_uses_one_sketch_and_preserves_the_design() {
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Cuts"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[30,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let original = h.app.session.doc.clone();
    let undo = h.app.session.undo.len();
    h.app.start("solid.extrude");
    h.frames(7);
    let count =
        |h: &Harness| h.app.dialog.as_ref().expect("Extrude dialog").inputs[0].items.iter().filter(|x| matches!(x, Sel::Profile { .. })).count();
    assert_eq!(count(&h), 0, "two disjoint profiles are not selected automatically");
    let invert = crate::scenario::rect_of("dialog:invert_profiles").expect("Invert appears next to Profiles");
    let card = crate::scenario::rect_of("dialog:card").expect("Extrude dialog exists");
    assert!(card.contains_rect(invert), "Invert must remain inside the dialog: {invert:?}, {card:?}");
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(count(&h), 2, "empty selection inverts to all drawn profiles");
    let picks = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    assert!(matches!(&picks[..], [Sel::Profile { sketch: a, .. }, Sel::Profile { sketch: b, .. }] if a == b));
    let field = crate::scenario::rect_of("dialog:field:Profiles").expect("Profiles field");
    let invert = crate::scenario::rect_of("dialog:invert_profiles").expect("Invert action");
    assert!(!field.intersects(invert), "Invert and Profiles must have separate hit areas");
    let center = field.center();
    h.step(&json!({"click":[center.x,center.y]})).unwrap();
    h.frames(2);
    assert_eq!(crate::scenario::count_of("dialog:selection:Profiles:active"), Some(1.0));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picks, "clicking the picker must not clear or invert its selection");
    assert!(h.app.dialog.as_ref().unwrap().listed.is_none(), "clicking the picker must not open the picked-items list");
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(count(&h), 0, "inverting all clears the selection");

    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![picks[0].clone()];
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(count(&h), 1, "a partial selection inverts to its complement");
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![picks[1].clone()]);
    assert_eq!(h.app.session.undo.len(), undo, "no command runs before OK");
    assert_eq!(h.app.session.doc.to_json(), original.to_json(), "inversion changes no design geometry");
}

/// A circle in a square, beside another square: inverting swaps the picked and the unpicked of the
/// three areas, whichever were picked, and inverting again gives the first selection back
/// (#45188). The circle's own area was left out, so it could be inverted only once. With nothing
/// picked, Invert still takes what was drawn, the hole left open.
#[test]
fn inverting_profiles_twice_gives_an_area_inside_another_back() {
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Plate"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[20,20]})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":4})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[30,0],"p1":[40,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Plate").unwrap().id;
    let state = h.app.session.world_state().unwrap();
    let at = |x: f64, y: f64| {
        let profiles = &state.sketch(sketch).unwrap().profiles;
        profiles.iter().position(|p| p.contains(cad_values::Vec2::new(x, y))).unwrap()
    };
    let (ring, hole, beside) = (at(1.0, 1.0), at(10.0, 10.0), at(35.0, 5.0));
    h.app.start("solid.extrude");
    h.frames(7);
    let picked = |h: &Harness| {
        let mut picked: Vec<usize> = h.app.dialog.as_ref().unwrap().inputs[0]
            .items
            .iter()
            .filter_map(|x| match x {
                Sel::Profile { index, .. } => Some(*index),
                _ => None,
            })
            .collect();
        picked.sort_unstable();
        picked
    };
    let sorted = |mut v: Vec<usize>| {
        v.sort_unstable();
        v
    };
    for (first, inverted) in [
        // Nothing picked: what was drawn.
        (vec![], vec![ring, beside]),
        (vec![hole], vec![ring, beside]),
        (vec![ring], vec![hole, beside]),
        (vec![hole, beside], vec![ring]),
        (vec![ring, hole, beside], vec![]),
    ] {
        h.app.dialog.as_mut().unwrap().inputs[0].items = first.iter().map(|&index| Sel::Profile { sketch, index }).collect();
        h.frames(2);
        for want in [&inverted, &first, &inverted] {
            h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
            assert_eq!(picked(&h), sorted(want.clone()), "from {first:?}");
            h.frames(2);
        }
    }
}

/// Clearing a complete profile selection must not jump to the newest sketch on the next
/// inversion. A later explicit pick of another sketch replaces the retained context (#18704).
#[test]
fn profile_invert_retains_the_resolved_sketch_after_clearing_all() {
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    for (name, x) in [("First", 0), ("Later", 30)] {
        h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[x,0],"p1":[x+10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    // Two squares in B, so that A's single one put back there shows.
    h.app.run("sketch.edit", json!({"sketch":"Later"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[50,0],"p1":[60,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let first = h.app.session.doc.find_feature("First").unwrap().id;
    let later = h.app.session.doc.find_feature("Later").unwrap().id;
    let both = vec![Sel::Profile { sketch: later, index: 0 }, Sel::Profile { sketch: later, index: 1 }];
    assert!(h.app.session.active_sketch.is_none());
    let before = h.app.session.doc.to_json();
    let undo = h.app.session.undo.len();
    h.app.start("solid.extrude");
    h.frames(7);
    assert!(crate::scenario::handle_at("dialog:invert_profiles").is_some());

    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch: first, index: 0 }];
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert!(!h.app.dialog.as_ref().unwrap().inputs[0].items.iter().any(|x| matches!(x, Sel::Profile { .. })));
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(
        h.app.dialog.as_ref().unwrap().inputs[0].items,
        vec![Sel::Profile { sketch: first, index: 0 }],
        "the next inversion reselects the original sketch, not the later one"
    );

    // Picking and deselecting B leaves no profile in the input. The next inversion must
    // still use B, not the previously inverted A.
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Profile { sketch: later, index: 0 });
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Profile { sketch: later, index: 0 }]);
    h.app.dialog.as_mut().unwrap().pick(&h.app.session, Sel::Profile { sketch: later, index: 0 });
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty(), "the second pick deselects B");
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, both, "an explicit pick followed by deselection retains the new sketch for inversion");

    // Browser and History use pick_sketch, not pick. Clearing the field after
    // selecting B must still leave B as the next Invert target.
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Profile { sketch: first, index: 0 }];
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    assert!(h.app.dialog.as_mut().unwrap().pick_sketch(&h.app.session, later));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, both);
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(
        h.app.dialog.as_ref().unwrap().inputs[0].items,
        both,
        "Browser sketch selection remains the inversion context after clearing the field"
    );
    assert_eq!(h.app.session.doc.to_json(), before);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// The areas Invert left picked in one sketch have the numbers of those picked next in another
/// one: Invert there swaps that sketch's own areas (#45188).
#[test]
fn inverting_in_another_sketch_gives_nothing_of_the_first_one_back() {
    use solidcraft_engine::Sel;

    let mut h = Harness::new();
    for (name, squares, y) in [("Three", 3, 0), ("Four", 4, 30)] {
        h.app.run("sketch.create", json!({"plane":"XY","name":name})).unwrap();
        for i in 0..squares {
            h.app.run("sketch.rectangle.two_point", json!({"p0":[20 * i, y],"p1":[20 * i + 10, y + 10]})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    let [three, four] = ["Three", "Four"].map(|name| h.app.session.doc.find_feature(name).unwrap().id);
    let of = |sketch: u64, picked: &[usize]| picked.iter().map(|&index| Sel::Profile { sketch, index }).collect::<Vec<_>>();
    h.app.start("solid.extrude");
    h.frames(7);
    h.app.dialog.as_mut().unwrap().inputs[0].items = of(three, &[0]);
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, of(three, &[1, 2]));
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:clear:Profiles"}})).unwrap();
    for pick in of(four, &[1, 2]) {
        h.app.dialog.as_mut().unwrap().pick(&h.app.session, pick);
    }
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, of(four, &[1, 2]));
    h.frames(2);
    h.step(&json!({"click":{"handle":"dialog:invert_profiles"}})).unwrap();
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, of(four, &[0, 3]));
}

#[test]
fn unchanged_all_profiles_includes_profiles_added_after_edit() {
    let mut h = make(json!({}));
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    let FeatureKind::Extrude { profiles, .. } = &h.app.session.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
    assert!(matches!(profiles, solidcraft_engine::doc::ProfileSel::All));
    h.app.run("sketch.edit", json!({"sketch":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[25,5]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let state = h.app.session.world_state().unwrap();
    let volume: f64 = state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum();
    assert!((volume - 1250.0).abs() < 1e-7, "{volume}");
}

#[test]
fn unchanged_actual_editor_preserves_all_extents_and_parameter_identities() {
    for p in [
        json!({"direction":"negative","distance":"10"}),
        json!({"direction":"negative","distance":"-10 mm"}),
        json!({"direction":"symmetric","distance":"5 mm"}),
        json!({"direction":"symmetric","distance":"5 mm","convention":"legacy_per_side"}),
        json!({"distance":"10 mm","distance2":"3 mm"}),
        json!({"direction":"negative","distance":"10 mm","distance2":"3 mm"}),
        json!({"from":[0,0,5],"start_offset":"0 mm"}),
        json!({"to":[0,0,10],"to_offset":"3 mm"}),
        json!({"to":[0,0,-10],"to_offset":"-2 mm"}),
        json!({"taper":"0 deg"}),
        // Tapers on both sides (#22419): the window shows them, so OK keeps them.
        json!({"distance":"10 mm","distance2":"3 mm","taper":"6 deg","taper2":"-3 deg"}),
        json!({"direction":"symmetric","distance":"10 mm","taper":"6 deg"}),
    ] {
        let mut h = make(p.clone());
        let original = extent(&h);
        let names = h.app.session.doc.find_feature("Depth").unwrap().param_names.clone();
        let before = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
        open(&mut h);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{p}: {:?}", h.app.session.log);
        assert_eq!(extent(&h), original, "{p}");
        assert_eq!(h.app.session.doc.find_feature("Depth").unwrap().param_names, names, "{p}");
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), before, "{p}");
    }
}

#[test]
fn negative_edit_keeps_downstream_distance_reference_positive() {
    let mut h = make(json!({"direction":"negative","distance":"10"}));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":"d1","corner":[30,0,0],"body_name":"Dependent"})).unwrap();
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap(), 10.0);
    assert_eq!(h.app.session.world_state().unwrap().body("Dependent").unwrap().mesh().bounds().max.z, 10.0);
}

#[test]
fn cancel_after_canvas_edit_preserves_document_and_undo() {
    let mut h = make(json!({"from":[0,0,5],"to":[0,0,15],"to_offset":"2 mm"}));
    let original = extent(&h);
    let undo = h.app.session.undo.len();
    open(&mut h);
    assert_eq!(crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0.z, 5.0);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"4 mm"})).unwrap();
    h.frames(8);
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(extent(&h), original);
    assert_eq!(h.app.session.undo.len(), undo);
}

#[test]
fn to_offset_canvas_edit_changes_offset_and_one_undo_restores_extent() {
    let mut h = make(json!({"from":[0,0,5],"to":[0,0,15],"to_offset":"2 mm"}));
    let original = extent(&h);
    open(&mut h);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"4 mm"})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h).to_offset.as_deref(), Some("4 mm"));
    assert_eq!(extent(&h).distance, original.distance);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z, 19.0);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(extent(&h), original);
}

#[test]
fn moved_owner_references_survive_actual_edit_with_another_component_active() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner","grounded":false})).unwrap();
    let mut h = make_in(h, json!({"from":[0,0,5],"to":[0,0,15],"to_offset":"2 mm"}));
    h.app.run("occurrence.move", json!({"occurrence":owner["occurrence"],"translate":[100,0,20]})).unwrap();
    let other = h.app.run("component.create", json!({"name":"Other","parent":0})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":other["occurrence"],"translate":[200,0,40]})).unwrap();
    let original = extent(&h);
    let active = h.app.session.active_component;
    open(&mut h);
    let base = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0;
    assert_eq!(base.z, 25.0);
    assert!(base.x >= 100.0 && base.x <= 110.0);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h), original);
    assert_eq!(h.app.session.active_component, active);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z, 37.0);
}

#[test]
fn dragged_to_object_handle_edits_offset_not_dormant_distance() {
    let mut h = make(json!({"from":[0,0,5],"to":[0,0,15],"to_offset":"2 mm"}));
    open(&mut h);
    let original = extent(&h);
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[5,5,21]}],"ctrl":true})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(extent(&h).distance, original.distance);
    let state = h.app.session.world_state().unwrap();
    let z = state.body("Main").unwrap().mesh().bounds().max.z;
    assert!((z - 21.0).abs() < 0.1, "dragged end {z}");
}

#[test]
fn referenced_offset_recomputes_after_edit_and_save_reopen() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"clearance","expression":"2 mm"})).unwrap();
    let mut h = make_in(h, json!({"to":[0,0,15],"to_offset":"clearance"}));
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h).to_offset.as_deref(), Some("clearance"));
    h.app.run("parameters.change", json!({"name":"clearance","expression":"6 mm"})).unwrap();
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z, 21.0);
    let path = h.dir.join("extent.solidcraft");
    h.app.run("file.save", json!({"path":path})).unwrap();
    h.app.run("doc.open", json!({"path":path})).unwrap();
    assert_eq!(extent(&h).to_offset.as_deref(), Some("clearance"));
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z, 21.0);
}

#[test]
fn from_object_start_can_be_explicitly_changed_to_profile_plane() {
    let mut h = make(json!({"from":[0,0,5]}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Start:Profile Plane"}})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(extent(&h).from.is_none());
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().min.z, 0.0);
}

#[test]
fn explicit_reverse_keeps_original_expression_and_parameter_sign() {
    let mut h = make(json!({"distance":"10"}));
    open(&mut h);
    h.step(&json!({"widget":"Reverse direction"})).unwrap();
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h).distance, "10");
    assert_eq!(extent(&h).direction, solidcraft_engine::doc::Direction::Negative);
    assert_eq!(h.app.session.doc.eval("d1", solidcraft_engine::doc::expr::Kind::Length).unwrap(), 10.0);
    assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().min.z, -10.0);
}

#[test]
fn failed_edit_and_cancel_keep_full_history_and_existing_redo() {
    let mut h = make(json!({}));
    for i in 0..205 {
        h.app.run("timeline.rename", json!({"feature":1,"name":format!("Base{i}")})).unwrap();
    }
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[30,0,0],"body_name":"RedoBody"})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    let undo = h.app.session.undo.len();
    let redo = h.app.session.redo.len();
    assert_eq!(undo, 199);
    assert_eq!(redo, 1);
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Main".into() }];
    let selection = h.app.session.selection.clone();
    let original = serde_json::to_value(&*h.app.session.doc).unwrap();
    open(&mut h);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.redo.len(), redo);
    assert_eq!(h.app.session.selection, selection);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"missing_extent"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_some(), "failed edit must remain editable");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(serde_json::to_value(&*h.app.session.doc).unwrap(), original);
    assert_eq!(h.app.session.undo.len(), undo);
    assert_eq!(h.app.session.redo.len(), redo);
    assert_eq!(h.app.session.selection, selection);
    h.app.run("edit.redo", json!({})).unwrap();
    assert!(h.app.session.world_state().unwrap().body("RedoBody").is_some());
}

#[test]
fn tapered_from_and_signed_to_have_correct_start_volume_and_preview_parity() {
    for (params, lo, hi) in [
        (json!({"from":[0,0,5],"distance":"10 mm","taper":"atan(0.1)"}), 5.0, 15.0),
        (json!({"from":[0,0,5],"to":[0,0,15],"direction":"negative","taper":"atan(0.1)"}), 5.0, 15.0),
        (json!({"from":[0,0,5],"to":[0,0,-5],"direction":"negative","taper":"atan(0.1)"}), -5.0, 5.0),
        (json!({"from":[0,0,5],"to":[0,0,-5],"direction":"positive","taper":"atan(0.1)"}), -5.0, 5.0),
    ] {
        let mut h = make(params.clone());
        let state = h.app.session.world_state().unwrap();
        let body = state.body("Main").unwrap();
        let bounds = body.mesh().bounds();
        assert!((bounds.min.z - lo).abs() < 1e-8 && (bounds.max.z - hi).abs() < 1e-8, "{params}: {bounds:?}");
        let expected = 10.0 * (100.0 + 120.0 + 144.0) / 3.0;
        let volume = solidcraft_engine::doc::kernel::measure(&body.body).unwrap().volume;
        assert!((volume - expected).abs() < 1e-5, "{params}: volume{volume} expected{expected}");
        let original = extent(&h);
        open(&mut h);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let preview = h.app.session.preview(&commands).unwrap();
        assert_eq!(preview.after.body("Main").unwrap().mesh().bounds(), bounds);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(extent(&h), original);
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), bounds);
    }
}

#[test]
fn adjacent_profiles_from_slanted_face_use_same_merged_centre_as_geometry() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":2,"corner":[-10,-10,10],"body_name":"Reference"})).unwrap();
    h.app.run("solid.move", json!({"bodies":["Reference"],"axis":[0,1,0],"angle":"atan(0.1)","origin":[0,0,10]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Adjacent"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[2,10]})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let angle = 0.1f64.det_atan();
    let point = [2.0 * angle.det_sin(), 0.0, 10.0 + 2.0 * angle.det_cos()];
    h.app.run("solid.extrude", json!({"sketch":"Adjacent","distance":10,"from":point,"name":"Depth","body_name":"Main","operation":"new"})).unwrap();
    let mesh = h.app.session.world_state().unwrap().body("Main").unwrap().mesh();
    let min_z = mesh.bounds().min.z;
    // The extrude starts on the slanted face, so where it starts under the merged profiles'
    // middle (x = 5, y = 5) is where a ray up through the solid first meets it.
    let (t, _) = mesh.raycast(cad_values::Vec3::new(5.0, 5.0, 0.0), cad_values::Vec3::new(0.0, 0.0, 1.0)).unwrap();
    let start_z = t;
    assert!((start_z - (10.0 + 2.0 / angle.det_cos() - 5.0 * angle.det_tan())).abs() < 1e-6, "the start follows the face: {start_z}");
    open(&mut h);
    let base = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0;
    assert!((base.z - start_z).abs() < 1e-6, "displayed start {} geometry start {start_z}", base.z);
    // Averaging the two unmerged rectangle loops gives x=3.5; their internal
    // seam must not bias the reference ray used by the extent handle.
    let unmerged_height = 10.0 + 2.0 / angle.det_cos() - 3.5 * angle.det_tan();
    assert!((base.z - unmerged_height).abs() > 0.01, "fixture must distinguish the raw-profile centre");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!((h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().min.z - min_z).abs() < 1e-7);
}

/// An extrude from a design saved before From followed a slanted face (`from_level`) still
/// starts at the face's level, and the window's arrow starts there too, not on the slope.
#[test]
fn an_old_extrude_kept_on_its_flat_start_shows_the_arrow_at_that_level() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":30,"width":30,"height":2,"corner":[-10,-10,10],"body_name":"Reference"})).unwrap();
    h.app.run("solid.move", json!({"bodies":["Reference"],"axis":[0,1,0],"angle":"atan(0.1)","origin":[0,0,10]})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Square"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let angle = 0.1f64.det_atan();
    let point = [2.0 * angle.det_sin(), 0.0, 10.0 + 2.0 * angle.det_cos()];
    h.app.run("solid.extrude", json!({"sketch":"Square","distance":10,"from":point,"name":"Depth","body_name":"Main","operation":"new"})).unwrap();
    h.app.run("timeline.edit", json!({"feature":"Depth","set":{"extent":{"from_level":true}}})).unwrap();
    let min_z = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().min.z;
    let max_z = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds().max.z;
    assert!((max_z - min_z - 10.0).abs() < 1e-6, "the old start is flat: z {min_z} to {max_z}");
    open(&mut h);
    let base = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0;
    assert!((base.z - min_z).abs() < 1e-6, "displayed start {} geometry start {min_z}", base.z);
}

/// With To Object, the arrow starts where the build does (#18825). A square on the plane x 3,
/// past the end of a slot whose wall slants across X (x = 4 (y + 11) / 7), extruded From that
/// wall To the block's side: alone, the extrude starts on the wall's plane under the square's
/// middle, x 4 (9 / 7); with Two Sides it starts at the From pick's level, x 20 / 7, as the build
/// does, and the arrow follows it there.
#[test]
fn the_arrow_from_a_slanted_face_with_to_starts_where_the_build_does() {
    for (two_sides, start_x) in [(false, 36.0 / 7.0), (true, 20.0 / 7.0)] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner":[-10,-10,0],"length":20,"width":20,"height":10,"body_name":"Block"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"SlotSketch"})).unwrap();
        h.app.run("sketch.line", json!({"closed":true,"points":[[0,-11],[2,-11],[6,-4],[4,-4]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":"SlotSketch","distance":20,"operation":"cut","name":"Slot"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"YZ","offset":3,"name":"Across"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-3,4],"p1":[-1,6]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let mut p = json!({"sketch":"Across","from":[20.0 / 7.0, -6, 5],"to":[10, 5, 5],"operation":"new","name":"Depth","body_name":"Fill"});
        if two_sides {
            p["distance2"] = json!(3);
        }
        h.app.run("solid.extrude", p).unwrap();
        h.frames(4);
        // Where the body starts under the square's middle (y -2, z 5): a ray along +X first
        // meets it there, 3 mm before the start with Two Sides.
        let mesh = h.app.session.world_state().unwrap().body("Fill").unwrap().mesh();
        let (t, _) = mesh.raycast(cad_values::Vec3::new(-20.0, -2.0, 5.0), cad_values::Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let built = -20.0 + t + if two_sides { 3.0 } else { 0.0 };
        assert!((built - start_x).abs() < 1e-6, "two sides {two_sides}: the build starts at x {built}");
        open(&mut h);
        let base = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().0;
        assert!((base.x - start_x).abs() < 1e-6, "two sides {two_sides}: the arrow starts at x {} where the build starts at {start_x}", base.x);
    }
}

#[test]
fn rotated_second_occurrence_keeps_saved_from_and_to_points_exact() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Owner"})).unwrap();
    let mut h = make_in(h, json!({"from":[0,0,5],"to":[0,0,15],"to_offset":"2 mm"}));
    let second = h.app.run("occurrence.copy", json!({"component":owner["component"],"translate":[100,0,20]})).unwrap()["occurrence"].clone();
    h.app.run("occurrence.move", json!({"occurrence":second,"axis":[1,0,0],"angle":"17 deg"})).unwrap();
    h.app.run("component.activate", json!({"component":owner["component"],"occurrence":second,"path":[second]})).unwrap();
    let original = extent(&h);
    let before: Vec<_> = h.app.session.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect();
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h), original);
    let after: Vec<_> = h.app.session.world_state().unwrap().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect();
    assert_eq!(after, before);
}

#[test]
fn dragging_to_update_value_reselects_whole_value_box_text() {
    let mut h = make(json!({"distance":"4 mm"}));
    open(&mut h);
    let id = egui::Id::unique("sc_canvas_value");
    let selection = |h: &Harness| {
        let range = egui::text_edit::TextEditState::load(&h.ctx, id).unwrap().cursor.char_range().unwrap();
        let (a, b) = (range.primary.index, range.secondary.index);
        (a.min(b).0, a.max(b).0)
    };
    assert_eq!(selection(&h), (0, 4), "the pick selects all of \"4 mm\"");
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[5,5,15]}]})).unwrap();
    let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { distance, .. }, .. }) = &h.app.dialog else { panic!("extrude dialog") };
    // Snapped drag writes Length decimals (and enough places for the snap step) (#9035).
    assert!(distance.starts_with("15"), "{distance}");
    assert!(distance.ends_with(" mm"), "{distance}");
    assert_ne!(distance, "15 mm", "snapped drag pads to Length decimals: {distance}");
    assert_eq!(selection(&h), (0, distance.len()), "the drag grew the text length; the selection must cover all of it ({distance})");
}

#[test]
fn symmetric_total_distance_preview_handle_drag_apply_and_reopen_agree() {
    for (convention, cap, total_after_drag) in [("total_distance", 50.0, 120.0), ("legacy_per_side", 100.0, 60.0)] {
        let mut h = make(json!({"direction":"symmetric","distance":"100 mm","convention":convention}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(4);
        // Leave room above the fitted solid to grow the arrow without entering the ribbon.
        h.app.cam.distance *= 1.5;
        open(&mut h);
        let expected_tip = h.at(&json!({"world":[5,5,cap]})).unwrap();
        let handle = h.at(&json!({"handle":"arrow"})).unwrap();
        assert!((handle[0] - expected_tip[0]).det_hypot(handle[1] - expected_tip[1]) < 1.0, "{convention}: {handle:?} expected {expected_tip:?}");
        h.step(&json!({"drag":[{"handle":"arrow"},{"world":[5,5,60]}]})).unwrap();
        let d = h.app.dialog.as_ref().unwrap();
        let crate::dialogs::Kind::Extrude { distance, .. } = &d.kind else { panic!("extrude") };
        assert_eq!(h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap(), total_after_drag);
        let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
        let preview = h.app.session.preview(&commands).unwrap();
        let preview_bounds = preview.after.body("Main").unwrap().mesh().bounds();
        assert!((preview_bounds.min.z + 60.0).abs() < 1e-7 && (preview_bounds.max.z - 60.0).abs() < 1e-7);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), preview_bounds);
        let path = h.dir.join("symmetric.solidcraft");
        h.app.run("file.save_as", json!({"path":path})).unwrap();
        h.app.run("doc.open", json!({"path":path})).unwrap();
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), preview_bounds);
        open(&mut h);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), preview_bounds);
    }
}

#[test]
fn switching_one_side_to_symmetric_in_actual_editor_keeps_total_thickness() {
    for convention in ["total_distance", "legacy_per_side"] {
        let mut h = make(json!({"convention":convention}));
        open(&mut h);
        h.step(&json!({"widget":"One Side"})).unwrap();
        h.step(&json!({"widget":"Symmetric"})).unwrap();
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let preview = h.app.session.preview(&commands).unwrap();
        let bounds = preview.after.body("Main").unwrap().mesh().bounds();
        assert!((bounds.min.z + 5.0).abs() < 1e-7 && (bounds.max.z - 5.0).abs() < 1e-7);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds(), bounds);
        assert_eq!(extent(&h).convention, solidcraft_engine::doc::ExtrudeConvention::TotalDistance);
    }
}

#[test]
fn symmetric_through_all_handle_drag_switches_to_total_distance() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":100,"corner":[0,0,-50],"body_name":"Reference"})).unwrap();
    let mut h = make_in(h, json!({"direction":"symmetric","through_all":true}));
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(4);
    open(&mut h);
    assert_eq!(value_box_texts(&h), ["Distance", "All"], "the box names the extent until the drag");
    h.step(&json!({"drag":[{"handle":"arrow"},{"world":[5,5,60]}]})).unwrap();
    let d = h.app.dialog.as_ref().unwrap();
    let crate::dialogs::Kind::Extrude { distance, all, .. } = &d.kind else { panic!("extrude") };
    assert!(!all);
    assert_eq!(h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap(), 120.0);
    h.step(&json!({"widget":"OK"})).unwrap();
    let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    assert!((bounds.min.z + 60.0).abs() < 1e-7 && (bounds.max.z - 60.0).abs() < 1e-7);
}

/// Inspect each held frame, not just the settled end of the drag: the displayed arrow must
/// be at the distance the pointer just wrote, rather than the previous frame's distance.
#[test]
fn extrusion_arrow_tracks_the_current_drag_frame() {
    let mut h = make(json!({"distance":10}));
    open(&mut h);
    let at = h.at(&json!({"handle":"arrow"})).unwrap();
    let at = egui::pos2(at[0] as f32, at[1] as f32);
    hold_free_drag_key(&mut h);
    h.app.synthetic.push(egui::Event::PointerMoved(at));
    h.frame();
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: h.app.synthetic_mods,
    });
    h.frame();
    for dy in [-20.0, -40.0, -60.0] {
        h.app.synthetic.push(egui::Event::PointerMoved(at + egui::vec2(0.0, dy)));
        h.frame();
        let d = h.app.dialog.as_ref().unwrap();
        let crate::dialogs::Kind::Extrude { distance, .. } = &d.kind else { panic!("extrude") };
        let distance = h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        assert!(distance > 10.0);
        let (base, normal) = crate::canvas::anchor(&h.app, d).unwrap();
        let world = base + normal.unwrap() * distance;
        let expected = h.at(&json!({"world":[world.x, world.y, world.z]})).unwrap();
        let drawn = h.at(&json!({"handle":"arrow"})).unwrap();
        assert!((drawn[0] - expected[0]).det_hypot(drawn[1] - expected[1]) < 0.1, "arrow {drawn:?} trails current value {expected:?}");
    }
}

/// The world point `at` mm along the open extrude's arrow.
fn on_arrow(h: &Harness, at: f64) -> Value {
    let d = h.app.dialog.as_ref().unwrap();
    let (base, normal) = crate::canvas::anchor(&h.app, d).unwrap();
    let p = base + normal.unwrap() * at;
    json!({"world":[p.x, p.y, p.z]})
}

fn dialog_distance(h: &Harness) -> f64 {
    let d = h.app.dialog.as_ref().unwrap();
    let crate::dialogs::Kind::Extrude { distance, .. } = &d.kind else { panic!("extrude") };
    h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap()
}

/// The arrow's stem takes the drag as its tip does (#1740): pressed 4 mm along a 10 mm arrow and
/// moved to 9 mm, it grows by the 5 mm the pointer moved, not to where the pointer is.
#[test]
fn the_extrude_arrow_drags_from_its_stem() {
    let mut h = make(json!({"distance":10}));
    open(&mut h);
    let (from, to) = (on_arrow(&h, 4.0), on_arrow(&h, 9.0));
    h.step(&json!({"drag":[from, to]})).unwrap();
    assert!((dialog_distance(&h) - 15.0).abs() < 1e-9, "{}", dialog_distance(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    assert!((bounds.max.z - 15.0).abs() < 1e-7, "{bounds:?}");
}

/// A finger or a pen drags the arrow from its stem too. A touch has no hover before the press, so
/// the stem must take the press where it lands: pressed 4 mm along a 10 mm arrow with no pointer
/// over the view before, and moved to 9 mm, the distance grows by 5 mm.
#[test]
fn a_touch_press_on_the_extrude_arrow_stem_drags_it() {
    let mut h = make(json!({"distance":10}));
    open(&mut h);
    let screen = |h: &mut Harness, at: f64| {
        let world = on_arrow(h, at);
        let p = h.at(&world).unwrap();
        egui::pos2(p[0] as f32, p[1] as f32)
    };
    let (from, to) = (screen(&mut h, 4.0), screen(&mut h, 9.0));
    // The finger lifted somewhere else: egui knows no pointer over the view.
    h.app.synthetic.push(egui::Event::PointerGone);
    h.frame();
    // What a browser's touch gives egui: a press and a touch at the same point, no hover before.
    let press = |pressed: bool, pos: egui::Pos2| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let touch = |phase: egui::TouchPhase, pos: egui::Pos2| egui::Event::Touch {
        device_id: egui::TouchDeviceId(0),
        id: egui::TouchId(1),
        phase,
        pos,
        force: Some(0.5),
    };
    h.app.synthetic.extend([press(true, from), touch(egui::TouchPhase::Start, from)]);
    h.frame();
    for i in 1..=6 {
        let at = from + (to - from) * (i as f32 / 6.0);
        h.app.synthetic.extend([egui::Event::PointerMoved(at), touch(egui::TouchPhase::Move, at)]);
        h.frame();
    }
    h.app.synthetic.extend([press(false, to), egui::Event::PointerGone, touch(egui::TouchPhase::End, to)]);
    h.frame();
    assert!((dialog_distance(&h) - 15.0).abs() < 1e-6, "{}", dialog_distance(&h));
}

/// A finger, or a pen that can't hover, drags the arrow from its stem too (#14565): its press is
/// the first the view hears of it, with no hover before it to put the stem's grab under it.
/// The distance keeps that offset, then snaps to the lines on screen (the drawn grid step).
#[test]
fn the_extrude_arrow_drags_from_its_stem_without_a_hover() {
    let mut h = make(json!({"distance":10.3}));
    open(&mut h);
    let screen = |h: &mut Harness, at: Value| {
        let p = h.at(&at).unwrap();
        egui::pos2(p[0] as f32, p[1] as f32)
    };
    let (four, nine) = (on_arrow(&h, 4.0), on_arrow(&h, 9.0));
    let (from, to) = (screen(&mut h, four), screen(&mut h, nine));
    h.app.synthetic.push(egui::Event::PointerGone);
    h.frames(2);
    let camera = h.app.cam;
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.app.synthetic.push(button(from, true));
    h.frames(3);
    assert_eq!(dialog_distance(&h), 10.3, "pressing the stem keeps the grab offset");
    for k in 1..=4 {
        h.app.synthetic.push(egui::Event::PointerMoved(from.lerp(to, k as f32 / 4.0)));
        h.frame();
    }
    h.app.synthetic.extend([button(to, false), egui::Event::PointerGone]);
    h.frames(2);
    assert_eq!(h.app.cam, camera, "the press drags the arrow rather than the camera");
    let ctx = solidcraft_engine::view::GridDrawContext::default();
    let hh = h.app.cam.half_height();
    let (drawn, lattice) = solidcraft_engine::view::sketch_grid_step_with(hh, ctx);
    let step = crate::canvas::snap_step(hh, ctx);
    assert!((step - drawn).abs() < 1e-9 && (lattice - drawn).abs() < 1e-9, "half height {hh}: snap {step}, drawn {drawn}, lattice {lattice}");
    // The press is 4 mm along an arrow of 10.3 mm and the release is at 9 mm, so the stem's
    // offset keeps 15.3 mm, and that snaps to the drawn step.
    let kept = 10.3 + (9.0 - 4.0);
    let end = dialog_distance(&h);
    let on_lines = (kept / step).round() * step;
    assert!((end - on_lines).abs() < 1e-6, "half height {hh}: distance {end}, {kept} snapped to the {step} mm lines is {on_lines}");
}

#[test]
fn a_press_outside_the_stem_cannot_claim_it_by_moving_in_the_same_frame() {
    let mut h = make(json!({"distance":10.3}));
    open(&mut h);
    let world = on_arrow(&h, 4.0);
    let at = h.at(&world).unwrap();
    let stem = egui::pos2(at[0] as f32, at[1] as f32);
    let origin = stem + egui::vec2(30.0, 0.0);
    h.app.synthetic.push(egui::Event::PointerGone);
    h.frames(2);
    h.app.synthetic.extend([
        egui::Event::PointerButton { pos: origin, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        egui::Event::PointerMoved(stem),
    ]);
    h.frame();
    assert!(!h.ctx.is_being_dragged(egui::Id::unique("sc_manipulator")));
    assert_eq!(dialog_distance(&h), 10.3);
}

/// A click on the arrow's stem is the arrow's (#1740): a new extrude of a square sketched on a
/// block keeps its profile picked and its distance. Before, the click went through to the square
/// under the stem and unpicked it.
#[test]
fn a_click_on_the_extrude_arrow_stem_keeps_the_profile() {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (id, p) in [
        ("sketch.create", json!({"plane": "XY"})),
        ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 20]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"distance": 10})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 10], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})),
        ("sketch.rectangle.two_point", json!({"p0": [5, 5], "p1": [15, 15]})),
    ] {
        h.app.run(id, p).unwrap();
    }
    h.app.finish_sketch();
    h.app.start("solid.extrude");
    h.frames(4);
    let picked = |h: &Harness| h.app.dialog.as_ref().unwrap().inputs.iter().map(|i| i.items.len()).collect::<Vec<_>>();
    let before = picked(&h);
    assert!(before.iter().any(|n| *n > 0), "{before:?}");
    let distance = dialog_distance(&h);
    let at = on_arrow(&h, distance * 0.3);
    h.step(&json!({"click": at})).unwrap();
    h.frames(2);
    assert_eq!(picked(&h), before);
    assert!((dialog_distance(&h) - distance).abs() < 1e-9, "{} for {distance}", dialog_distance(&h));
}

/// The volume of the body `name`.
fn volume(h: &Harness, name: &str) -> f64 {
    let state = h.app.session.world_state().unwrap();
    solidcraft_engine::doc::kernel::measure(&state.body(name).unwrap().body).unwrap().volume
}

/// Two Sides with All (#2700): the editor shows Distance 2 and Reverse for a through-all cut, and
/// Reverse swaps the sides: through all down and 3 mm up instead of through all up and 3 mm down.
#[test]
fn two_sides_with_all_shows_distance_2_and_reverse_swaps_the_sides() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":40,"corner":[0,0,-30],"body_name":"Main"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Hole"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let cut = json!({"sketch":"Hole","through_all":true,"distance2":"3 mm","operation":"cut","targets":["Main"],"name":"Depth"});
    h.app.run("solid.extrude", cut).unwrap();
    h.frames(4);
    // The box runs 10 mm above the sketch and 30 mm below it.
    let area = std::f64::consts::PI * 4.0;
    let depth = |h: &Harness| (16000.0 - volume(h, "Main")) / area;
    assert!((depth(&h) - 13.0).abs() < 0.05, "{}", depth(&h));
    open(&mut h);
    assert!(h.widget("Distance 2").is_some(), "Two Sides with All shows the second side's distance");
    assert!(h.widget("Reverse direction").is_some(), "Two Sides offers Reverse");
    // The first side's arrow goes up (through all) and the second's down, either side of the
    // hole's centre on screen; Reverse swaps them.
    let centre = h.at(&json!({"world":[10,10,0]})).unwrap()[1] as f32;
    let tips = || (crate::scenario::handle_at("arrow").unwrap().y - centre, crate::scenario::handle_at("arrow2").unwrap().y - centre);
    let (first, second) = tips();
    assert!(first < 0.0 && second > 0.0, "the first side's arrow is above the sketch, the second's below: {first} {second}");
    h.step(&json!({"widget":"Reverse direction"})).unwrap();
    h.frames(2);
    let (first, second) = tips();
    assert!(first > 0.0 && second < 0.0, "reversed, the first side's arrow is below, the second's above: {first} {second}");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let e = extent(&h);
    assert_eq!((e.direction, e.through_all, e.distance2.as_deref()), (solidcraft_engine::doc::Direction::Negative, true, Some("3 mm")));
    assert!((depth(&h) - 33.0).abs() < 0.05, "{}", depth(&h));
    // And it opens reversed again: OK without changes keeps it.
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h), e);
}

/// Two Sides with a negative Distance 1: its side turns over, but Distance 2 stays where Direction
/// puts it, and has its own value box like Distance 1.
#[test]
fn two_sides_second_arrow_stays_put_when_the_first_distance_turns_negative() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Disc"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Disc","distance":"-5 mm","distance2":"3 mm","name":"Depth"})).unwrap();
    h.frames(4);
    open(&mut h);
    assert!(h.widget("Distance 2").is_some(), "Two Sides shows the second side's distance");
    let centre = h.at(&json!({"world":[10,10,0]})).unwrap()[1] as f32;
    let tips = || (crate::scenario::handle_at("arrow").unwrap().y - centre, crate::scenario::handle_at("arrow2").unwrap().y - centre);
    let (first, second) = tips();
    assert!(first > 0.0 && second > 0.0, "the first arrow turned below the sketch, the second stayed below it: {first} {second}");
}

/// The open extrude's Direction, Distance and Distance 2 (mm).
fn dialog_sides(h: &Harness) -> (usize, f64, f64) {
    let d = h.app.dialog.as_ref().unwrap();
    let crate::dialogs::Kind::Extrude { direction, distance, distance2, .. } = &d.kind else { panic!("extrude") };
    let eval = |e: &str| h.app.session.doc.eval(e, solidcraft_engine::doc::expr::Kind::Length).unwrap();
    (*direction, eval(distance), eval(distance2))
}

/// Two Sides with both sides below the sketch (Distance -27 mm, Distance 2 15.5 mm, an extrude
/// offset from it): the second arrow lies along the first, and a press anywhere on its line or
/// head takes it, as a press anywhere on the first arrow takes that one.
#[test]
fn two_sides_second_arrow_takes_a_press_anywhere_on_its_line_like_the_first() {
    let open_offset = || {
        let mut h = make(json!({"distance":"-27 mm","distance2":"15.5 mm"}));
        h.call("ui.view", json!({"view":"fit"}));
        h.frames(4);
        open(&mut h);
        assert_eq!(dialog_sides(&h), (crate::dialogs::TWO_SIDES, -27.0, 15.5));
        h
    };
    for at in [-5.0, -10.0, -15.5] {
        let mut h = open_offset();
        h.step(&json!({"drag":[on_arrow(&h, at), on_arrow(&h, at - 4.0)]})).unwrap();
        let (_, distance, distance2) = dialog_sides(&h);
        assert_eq!(distance, -27.0, "a press {at} mm along the second arrow moved the first");
        assert!((distance2 - 19.5).abs() <= 0.5, "a press {at} mm along the second arrow: Distance 2 {distance2}");
    }
    // Past the second arrow's head, the first arrow's line and head are still its own.
    for at in [-21.0, -27.0] {
        let mut h = open_offset();
        h.step(&json!({"drag":[on_arrow(&h, at), on_arrow(&h, at - 4.0)]})).unwrap();
        let (_, distance, distance2) = dialog_sides(&h);
        assert_eq!(distance2, 15.5, "a press {at} mm along the first arrow moved the second");
        assert!((distance + 31.0).abs() <= 0.5, "a press {at} mm along the first arrow: Distance {distance}");
    }
}

/// The base dot drags the extrude off the sketch: One Side becomes Two Sides with the dragged
/// side as the offset (Distance 2, the other way from the first side), the first side's end and
/// the dot staying where they are. Dragged back onto the sketch it is One Side again.
#[test]
fn dragging_the_base_dot_offsets_one_side_into_two_sides_and_back() {
    let base = json!({"world":[5,5,0]});
    for (params, one, two, off) in [
        (json!({"distance":"10 mm"}), 0, crate::dialogs::TWO_SIDES, 3.0),
        (json!({"distance":"10 mm","direction":"negative"}), 1, crate::dialogs::TWO_SIDES_REVERSED, -3.0),
    ] {
        let mut h = make(params.clone());
        open(&mut h);
        assert_eq!(dialog_sides(&h).0, one, "{params}");
        // A middle drag that starts on the dot pans the view and leaves the sides alone.
        let (cam, sides) = (h.app.cam, dialog_sides(&h));
        h.step(&json!({"drag":[base, on_arrow(&h, off)], "button":"middle"})).unwrap();
        h.frames(2);
        assert_eq!(dialog_sides(&h), sides, "{params}: a middle drag on the dot changed the sides");
        assert_ne!(h.app.cam, cam, "{params}: the middle drag pans the view");
        h.step(&json!({"drag":[base, on_arrow(&h, off)]})).unwrap();
        let (direction, distance, distance2) = dialog_sides(&h);
        assert_eq!((direction, distance), (two, 10.0), "{params}: the dot's drag gives Two Sides and keeps Distance");
        assert!((distance2 + 3.0).abs() < 1e-9, "{params}: Distance 2 is the 3 mm offset, toward the first side: {distance2}");
        assert!(crate::scenario::handle_at("arrow2").is_some(), "{params}: the second arrow shows the offset");
        // The dot stays on the sketch: a second drag from there sets the offset anew, and back
        // onto the sketch the extrude is One Side again.
        h.step(&json!({"drag":[base, on_arrow(&h, off * 2.0), base]})).unwrap();
        assert_eq!(dialog_sides(&h).0, one, "{params}: dragged back onto the sketch, One Side");
        h.step(&json!({"drag":[base, on_arrow(&h, off)]})).unwrap();
        assert_eq!(dialog_sides(&h).0, two, "{params}");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{params}: {:?}", h.app.session.log);
        let bounds = h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
        let (lo, hi) = if off > 0.0 { (3.0, 10.0) } else { (-10.0, -3.0) };
        assert!((bounds.min.z - lo).abs() < 1e-7 && (bounds.max.z - hi).abs() < 1e-7, "{params}: {bounds:?}");
    }
    // An offset extrude (Distance -27 mm, Distance 2 15.5 mm): the dot sets the offset anew,
    // and back onto the sketch it is One Side.
    let mut h = make(json!({"distance":"-27 mm","distance2":"15.5 mm"}));
    open(&mut h);
    h.step(&json!({"drag":[base, on_arrow(&h, -10.0)]})).unwrap();
    let (direction, distance, distance2) = dialog_sides(&h);
    assert_eq!((direction, distance), (crate::dialogs::TWO_SIDES, -27.0));
    assert!((distance2 - 10.0).abs() <= 0.5, "Distance 2 {distance2}");
    h.step(&json!({"drag":[base, on_arrow(&h, -5.0), base]})).unwrap();
    assert_eq!(dialog_sides(&h).0, 0, "dragged back onto the sketch, One Side");
}

/// A click on the base dot, without a drag, changes nothing: One Side stays One Side, and an
/// offset Two Sides extrude keeps its offset.
#[test]
fn a_click_on_the_base_dot_keeps_the_sides() {
    for params in [json!({"distance":"10 mm"}), json!({"distance":"-27 mm","distance2":"15.5 mm"})] {
        let mut h = make(params.clone());
        open(&mut h);
        let before = dialog_sides(&h);
        let at = h.at(&json!({"world":[5,5,0]})).unwrap();
        let at = egui::pos2(at[0] as f32, at[1] as f32);
        assert!(h.ctx.content_rect().contains(at), "{params}: the dot is in view at {at:?}");
        h.app.synthetic.push(egui::Event::PointerMoved(at + egui::vec2(0.0, 3.0)));
        h.frame();
        for pressed in [true, false] {
            h.app.synthetic.push(egui::Event::PointerButton {
                pos: at + egui::vec2(0.0, 3.0),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: h.app.synthetic_mods,
            });
            h.frames(3);
            if pressed {
                assert!(h.ctx.is_being_dragged(egui::Id::unique("sc_base_dot")), "{params}: the press is the dot's");
            }
        }
        assert_eq!(dialog_sides(&h), before, "{params}");
    }
}

/// With the arrows at 200 % (#38924), a press beside the base dot, past its usual reach and the
/// arrow's (6 points each) but inside both larger ones (12), takes one of the two, on every side.
#[test]
fn a_press_beside_the_larger_base_dot_takes_the_dot_or_the_arrow() {
    for offset in [egui::vec2(8.0, 8.0), egui::vec2(8.0, -8.0), egui::vec2(-8.0, 8.0), egui::vec2(-8.0, -8.0)] {
        for (scale, taken) in [(1.0, false), (2.0, true)] {
            let mut h = make(json!({"distance":"10 mm"}));
            h.app.preferences.drag_arrow_scale = scale;
            open(&mut h);
            let at = crate::scenario::handle_at("base_dot").expect("the base dot") + offset;
            h.app.synthetic.push(egui::Event::PointerMoved(at));
            h.frames(2);
            h.app.synthetic.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: h.app.synthetic_mods,
            });
            h.frames(2);
            let held = ["sc_base_dot", "sc_manipulator"].map(|id| h.ctx.is_being_dragged(egui::Id::unique(id)));
            assert_eq!(held.contains(&true), taken, "at {scale}, {offset:?} from the dot: {held:?}");
        }
    }
}

/// The texts painted in the main value box in the view, left to right.
fn value_box_texts(h: &Harness) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: egui::Rect, out: &mut Vec<(f32, String)>) {
        match shape {
            egui::Shape::Text(t) if area.contains(t.pos) && !t.galley.job.text.trim().is_empty() => {
                out.push((t.pos.x, t.galley.job.text.trim().to_string()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, area, out)),
            _ => {}
        }
    }
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box in the view");
    let mut texts = Vec::new();
    h.shapes.iter().for_each(|s| walk(&s.shape, area, &mut texts));
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts.into_iter().map(|(_, text)| text).collect()
}

/// The hint the main value box's field gives a screen reader while it is empty.
fn value_box_hint(h: &Harness) -> String {
    let id = egui::Id::unique("sc_canvas_value").accesskit_id();
    let nodes = &h.output.accesskit_update.as_ref().expect("the accessibility tree").nodes;
    nodes.iter().find(|(node, _)| *node == id).and_then(|(_, node)| node.placeholder()).unwrap_or_default().to_owned()
}

/// A 20 x 20 x 40 box that runs 10 mm above the sketch plane and 30 mm below it, cut by a
/// circle with `params`, its dialog open on the cut.
fn open_cut(params: Value) -> Harness {
    let mut h = build_cut(params);
    open(&mut h);
    h
}

/// [`open_cut`] with the dialog closed.
fn build_cut(params: Value) -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":20,"width":20,"height":40,"corner":[0,0,-30],"body_name":"Main"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Hole"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let mut cut = json!({"sketch":"Hole","operation":"cut","targets":["Main"],"name":"Depth"});
    cut.as_object_mut().unwrap().extend(params.as_object().unwrap().clone());
    h.app.run("solid.extrude", cut).unwrap();
    h.frames(4);
    h
}

fn set_all(h: &mut Harness, on: bool) {
    let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { all, .. }, .. }) = &mut h.app.dialog else { panic!("extrude dialog") };
    *all = on;
    h.frames(2);
}

fn distance_and_all(h: &Harness) -> (String, bool) {
    let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { distance, all, .. }, .. }) = &h.app.dialog else {
        panic!("extrude dialog")
    };
    (distance.clone(), *all)
}

/// Extent Type All (#18765): the depth of the Distance kept from before is not what the cut
/// reaches, so the box in the view names the extent in place of it. A number typed there is the
/// new Distance and ends All.
#[test]
fn with_extent_all_the_value_box_names_the_extent_until_a_distance_is_typed() {
    let mut h = open_cut(json!({"distance":"10 mm","direction":"negative"}));
    assert_eq!(value_box_texts(&h), ["Distance", "10 mm"]);
    assert_eq!(value_box_hint(&h), "");
    set_all(&mut h, true);
    assert_eq!(value_box_texts(&h), ["Distance", "All"], "the arrow is at the through-all reach, not at 10 mm");
    assert_eq!(value_box_hint(&h), "All", "the field says so to a screen reader too");
    // A space typed there is not a Distance.
    h.step(&json!({"text":" "})).unwrap();
    h.frames(2);
    assert_eq!(distance_and_all(&h), ("10 mm".into(), true), "a space alone keeps All");
    assert_eq!(value_box_texts(&h), ["Distance", "All"]);
    // Back to Distance, the kept value is shown again.
    set_all(&mut h, false);
    assert_eq!(value_box_texts(&h), ["Distance", "10 mm"]);
    set_all(&mut h, true);
    h.step(&json!({"text":"5"})).unwrap();
    h.frames(2);
    assert_eq!(distance_and_all(&h), ("5".into(), false), "typing in the box ends All");
    assert_eq!(value_box_texts(&h), ["Distance", "5"]);
    // The same text as the kept Distance is an entry too.
    set_all(&mut h, true);
    h.step(&json!({"text":"5"})).unwrap();
    h.frames(2);
    assert_eq!(distance_and_all(&h), ("5".into(), false), "typing the kept Distance again ends All");
}

/// With All the kept Distance still picks the side by its sign (#10415). The box names the
/// extent for a negative one as well, and the cut stays on its side.
#[test]
fn with_extent_all_a_negative_kept_distance_keeps_its_side() {
    let mut h = open_cut(json!({"distance":"-10 mm"}));
    assert_eq!(value_box_texts(&h), ["Distance", "-10 mm"]);
    set_all(&mut h, true);
    assert_eq!(value_box_texts(&h), ["Distance", "All"]);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let e = extent(&h);
    assert_eq!((e.through_all, e.distance.as_str()), (true, "-10 mm"));
    // Below the sketch the box is 30 mm deep, above it 10 mm.
    let depth = (16000.0 - volume(&h, "Main")) / (std::f64::consts::PI * 4.0);
    assert!((depth - 30.0).abs() < 0.05, "{depth}");
}

/// The side of the sketch an arrow's tip is on: 1 along the normal, -1 against it. A tip as near
/// one side as the other has no side, and fails.
fn arrow_side(h: &mut Harness, handle: &str) -> f64 {
    let tip = crate::scenario::handle_at(handle).expect("the arrow");
    let mut screen = |at: f64| {
        let p = h.call("ui.at", on_arrow(h, at));
        egui::pos2(p["result"][0].as_f64().unwrap() as f32, p["result"][1].as_f64().unwrap() as f32)
    };
    let (ahead, behind) = (tip.distance(screen(5.0)), tip.distance(screen(-5.0)));
    assert!((ahead - behind).abs() > 1.0, "{handle}'s tip is on neither side: {ahead} {behind}");
    if ahead < behind { 1.0 } else { -1.0 }
}

/// With All the arrow goes to the side the extrude goes to (#21844): a negative kept Distance
/// cuts below the sketch, and the arrow points there, with either Direction of one side. With
/// Symmetric the cut goes both ways, and the tip that carries the value box stays on the kept
/// Distance's side, as before All.
#[test]
fn with_extent_all_the_arrow_points_where_the_extrude_goes() {
    for (params, side) in [
        (json!({"distance":"-10 mm"}), -1.0),
        (json!({"distance":"10 mm"}), 1.0),
        (json!({"distance":"-10 mm","direction":"negative"}), 1.0),
        (json!({"distance":"10 mm","direction":"negative"}), -1.0),
        (json!({"distance":"-10 mm","direction":"symmetric"}), -1.0),
    ] {
        let mut h = open_cut(params.clone());
        assert_eq!(arrow_side(&mut h, "arrow"), side, "{params}: the Distance's arrow");
        set_all(&mut h, true);
        assert_eq!(arrow_side(&mut h, "arrow"), side, "{params}: with All, on the same side");
    }
}

/// Two Sides with All and a negative kept Distance (#21844): the first side goes through below
/// the sketch, and the model sends the second side the other way, above it. Distance 2's arrow
/// points there too.
#[test]
fn with_extent_all_the_second_arrow_points_where_the_second_side_goes() {
    let mut h = open_cut(json!({"distance":"-10 mm","distance2":"3 mm"}));
    assert_eq!((arrow_side(&mut h, "arrow"), arrow_side(&mut h, "arrow2")), (-1.0, -1.0), "entered: Distance 2 stays below");
    set_all(&mut h, true);
    assert_eq!(arrow_side(&mut h, "arrow"), -1.0, "with All the first side goes through below");
    assert_eq!(arrow_side(&mut h, "arrow2"), 1.0, "with All Distance 2 goes above, where the model puts it");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    // 30 mm of box below the sketch and 3 mm above it: the second side is above.
    let depth = (16000.0 - volume(&h, "Main")) / (std::f64::consts::PI * 4.0);
    assert!((depth - 33.0).abs() < 0.05, "{depth}");
}

/// How deep the cut of [`build_cut`] goes: 30 mm below the sketch, 10 mm above it.
fn cut_depth(h: &Harness) -> f64 {
    (16000.0 - volume(h, "Main")) / (std::f64::consts::PI * 4.0)
}

/// A Through All of a design saved before #13207 (`through_all_by_direction`) takes its side from
/// Direction, whatever the sign of the saved Distance (#13198), and the arrow in the window
/// points to the side of the cut that was built, through an unchanged OK as well.
#[test]
fn an_older_through_all_arrow_points_where_the_cut_goes() {
    for (direction, distance, side, depth) in
        [("negative", "-44 mm", -1.0, 30.0), ("positive", "-44 mm", 1.0, 10.0), ("negative", "44 mm", -1.0, 30.0), ("positive", "44 mm", 1.0, 10.0)]
    {
        let case = format!("{direction}, {distance}");
        let mut h = build_cut(json!({"through_all":true,"direction":direction,"distance":distance}));
        h.app.run("timeline.edit", json!({"feature":"Depth","set":{"extent":{"through_all_by_direction":true}}})).unwrap();
        assert!((cut_depth(&h) - depth).abs() < 0.05, "{case}: the cut is {} deep", cut_depth(&h));
        open(&mut h);
        assert_eq!(arrow_side(&mut h, "arrow"), side, "{case}: the arrow");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{case}: {:?}", h.app.session.log);
        assert!(extent(&h).through_all_by_direction, "{case}: the edit keeps the old side");
        assert!((cut_depth(&h) - depth).abs() < 0.05, "{case}: after OK the cut is {} deep", cut_depth(&h));
    }
}

/// With value stepping on, the box that names the extent is an empty box: Up and Down have no
/// number to step, so the kept Distance and All stay as they are.
#[test]
fn with_extent_all_the_value_box_has_no_number_to_step() {
    let mut h = open_cut(json!({"distance":"10 mm","direction":"negative"}));
    h.app.preferences.step_values = true;
    h.frames(2);
    h.step(&json!({"key":"ArrowUp"})).unwrap();
    h.frames(2);
    assert_eq!(distance_and_all(&h), ("11 mm".into(), false), "a Distance steps");
    set_all(&mut h, true);
    for key in ["ArrowUp", "ArrowDown"] {
        h.step(&json!({"key":key})).unwrap();
        h.frames(2);
        assert_eq!(distance_and_all(&h), ("11 mm".into(), true), "{key}");
        assert_eq!(value_box_texts(&h), ["Distance", "All"], "{key}");
    }
}

/// Two Sides gives the second side the extent types of the first (#18691): its own Extent Type
/// row, a To Object input for it, and an edit that keeps what was saved.
#[test]
fn two_sides_second_side_has_its_own_extent_type() {
    for (second, all2, to2) in [(json!({"through_all2":true}), true, false), (json!({"to2":[5,5,-20],"to_offset2":"2 mm"}), false, true)] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,-30],"body_name":"Floor"})).unwrap();
        let mut params = json!({"distance":"5 mm","distance2":"3 mm","operation":"join","targets":["Floor"]});
        params.as_object_mut().unwrap().extend(second.as_object().unwrap().clone());
        let mut h = make_in(h, params);
        open(&mut h);
        assert!(h.widget("Extent type 2").is_some(), "the second side's Extent Type row");
        let d = h.app.dialog.as_ref().unwrap();
        let crate::dialogs::Kind::Extrude { all2: shown_all2, .. } = &d.kind else { panic!("extrude") };
        assert_eq!(*shown_all2, all2);
        assert_eq!(d.inputs.iter().any(|i| i.label == crate::dialogs::TO_OBJECT2), to2);
        // The hidden Distance 2 text is not read while the second side is All or To Object.
        let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { distance2, .. }, .. }) = &mut h.app.dialog else { panic!("extrude") };
        *distance2 = "1 +".into();
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "OK waited on the hidden Distance 2: {:?}", h.app.dialog.as_ref().map(|d| &d.error));
        let saved = extent(&h);
        assert_eq!((saved.through_all2, saved.to2.is_some()), (all2, to2), "OK keeps the second side's extent");
    }
}

/// Taper Angle 2 is a Distance second side's: with the second side All or To Object it is hidden,
/// and text left in it is not sent (the build refuses a taper there, #22420).
#[test]
fn taper_angle_2_is_hidden_and_not_sent_for_an_all_or_to_object_second_side() {
    for second in [json!({"through_all2":true}), json!({"to2":[5,5,-20]})] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"corner":[0,0,-30],"body_name":"Floor"})).unwrap();
        let mut params = json!({"distance":"5 mm","distance2":"3 mm","operation":"join","targets":["Floor"]});
        params.as_object_mut().unwrap().extend(second.as_object().unwrap().clone());
        let mut h = make_in(h, params);
        open(&mut h);
        h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
        h.frames(2);
        assert!(h.widget("Taper angle").is_some(), "{second}: the first side's taper row stays");
        assert!(h.widget("ui.taper_angle_2").is_none() && h.widget("Taper angle 2").is_none(), "{second}: Taper Angle 2 is hidden");
        let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { taper2, .. }, .. }) = &mut h.app.dialog else { panic!("extrude") };
        *taper2 = "3 deg".into();
        let (_, p) = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap().remove(0);
        assert!(p.get("taper2").is_none(), "{second}: {p}");
    }
}

/// Distance 2's box in the view stays while its text does not evaluate, so a cleared box or a
/// `-` typed first can be finished there.
#[test]
fn two_sides_second_value_box_stays_while_its_text_is_incomplete() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("sketch.create", json!({"plane":"XY","name":"Disc"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[10,10],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Disc","distance":"5 mm","distance2":"3 mm","name":"Depth"})).unwrap();
    h.frames(4);
    open(&mut h);
    let area = || egui::Id::unique("sc_canvas_area2");
    assert!(h.ctx.memory(|m| m.area_rect(area())).is_some(), "Distance 2's box in the view");
    for text in ["-", ""] {
        let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Extrude { distance2, .. }, .. }) = &mut h.app.dialog else {
            panic!("extrude dialog")
        };
        *distance2 = text.into();
        h.frames(3);
        assert!(h.ctx.read_response(egui::Id::unique("sc_canvas_value2")).is_some(), "Distance 2's box went away at {text:?}");
    }
}

/// Without value boxes in the view (Preferences, #9479), nothing covers the model: the command
/// window's Distance takes the keyboard instead, its text selected, and the arrow still drags it.
#[test]
fn without_value_boxes_in_the_view_the_distance_is_typed_in_the_window() {
    let mut h = make(json!({"distance":"4 mm"}));
    h.app.preferences.value_boxes_in_view = false;
    open(&mut h);
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).is_none(), "a value box in the view");
    let focused = h.ctx.memory(|m| m.focused());
    assert!(focused.is_some() && focused != Some(egui::Id::unique("sc_canvas_value")), "{focused:?}");
    h.step(&json!({"text":"25 mm"})).unwrap();
    h.frames(2);
    assert!((dialog_distance(&h) - 25.0).abs() < 1e-9, "{}", dialog_distance(&h));
    h.step(&json!({"drag":[{"handle":"arrow"},on_arrow(&h, 30.0)]})).unwrap();
    assert!((dialog_distance(&h) - 30.0).abs() < 0.5, "{}", dialog_distance(&h));
    assert!(h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).is_none(), "a value box in the view");
}

#[test]
fn editing_face_extrusion_temporarily_shows_its_hidden_source_body() {
    for finish in ["Cancel", "OK"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Source"})).unwrap();
        h.app.run("solid.box", json!({"length":2,"width":2,"height":2,"corner":[30,0,0],"body_name":"Other"})).unwrap();
        h.app
            .run("solid.extrude", json!({"face":[5,5,10],"face_body":"Source","distance":5,"operation":"new","body_name":"Extension","name":"Depth"}))
            .unwrap();
        h.app.session.visibility.hidden_bodies.push("Source".into());
        let visibility = h.app.session.visibility.clone();
        let undo = h.app.session.undo.len();
        open(&mut h);
        assert!(h.app.body_visible("Source"));
        assert!(!h.app.session.body_visible("Source"), "the editor must not change persistent visibility");
        assert!(h.app.body_visible("Other"));
        assert!(crate::open_meshing::session_world(&h.app.session).body("Extension").is_none(), "the feature's result is rolled off");
        assert_eq!(h.app.session.undo.len(), undo);
        h.app.session.visibility.hidden_bodies.push("Other".into());
        h.step(&json!({"widget":finish})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        assert!(!h.app.body_visible("Source"));
        assert!(!h.app.body_visible("Other"), "unrelated visibility edits are preserved");
        assert_eq!(h.app.session.visibility.hidden_sketches, visibility.hidden_sketches);
        assert_eq!(h.app.session.visibility.shown_sketches, visibility.shown_sketches);
        assert!(crate::open_meshing::session_world(&h.app.session).body("Extension").is_some());
    }
}

#[test]
fn failed_face_extrusion_edit_keeps_context_until_escape_and_preserves_visibility() {
    let mut h = Harness::new();
    let owner = h.app.run("component.create", json!({"name":"Part"})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Source"})).unwrap();
    h.app.run("solid.extrude", json!({"face":[5,5,10],"face_body":"Source","distance":5,"operation":"new","name":"Depth"})).unwrap();
    let path = vec![owner["occurrence"].as_u64().unwrap()];
    h.app.session.visibility.hidden_occurrences.push(path);
    let visibility = h.app.session.visibility.clone();
    assert!(!h.app.body_visible("Source"));
    open(&mut h);
    assert!(h.app.body_visible("Source"), "a hidden parent must not hide the source during editing");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"missing_length"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_some());
    assert!(h.app.body_visible("Source"));
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(!h.app.body_visible("Source"));
    assert_eq!(h.app.session.visibility, visibility);
}

/// Hold the free-drag key, the platform's primary modifier: Ctrl on Windows and Linux, Cmd on
/// macOS (#13274). Physical Ctrl alone is not the primary key on macOS.
fn hold_free_drag_key(h: &mut Harness) {
    use crate::tool_modifiers::{Held, Platform};
    h.app.synthetic_mods.command = true;
    for platform in [Platform::Mac, Platform::Other] {
        assert!(Held::new(h.app.synthetic_mods, platform).primary, "{platform:?} sees no primary key in {:?}", h.app.synthetic_mods);
    }
}

/// A block 12.345678 mm thick under XY (so no round step lands on its underside), a 10 mm
/// square sketched on its top and cut 5 mm into it, a second block beside it whose underside is
/// at -7.777 mm, and the cut open in its editor.
fn cut_into_block() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":30,"width":30,"height":12.345678,"corner":[-10,-10,-12.345678],"body_name":"Block"})).unwrap();
    h.app
        .run("solid.box", json!({"length":10,"width":10,"height":7.777,"corner":[40,0,-7.777],"body_name":"Beside","operation":"new_body"}))
        .unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Pocket"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let cut = json!({"sketch":"Pocket","direction":"negative","distance":"5 mm","operation":"cut","targets":["Block"],"name":"Depth"});
    h.app.run("solid.extrude", cut).unwrap();
    h.call("ui.view", json!({"view":"fit"}));
    h.frames(4);
    open(&mut h);
    h
}

/// Presses the arrow's tip and holds it at the world point `to`, frame by frame, without letting
/// go; returns the face the arrow stopped at then.
fn hold_arrow_at(h: &mut Harness, to: Value) -> Option<crate::extrude_face_snap::Stop> {
    let from = h.at(&json!({"handle":"arrow"})).unwrap();
    let from = egui::pos2(from[0] as f32, from[1] as f32);
    let to = h.at(&to).unwrap();
    let to = egui::pos2(to[0] as f32, to[1] as f32);
    h.app.synthetic.push(egui::Event::PointerMoved(from));
    h.frame();
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: h.app.synthetic_mods,
    });
    h.frame();
    for k in 1..=4 {
        h.app.synthetic.push(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 4.0)));
        h.frame();
    }
    crate::extrude_face_snap::current()
}

fn let_go(h: &mut Harness) {
    let at = h.ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default();
    h.app.synthetic.push(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: h.app.synthetic_mods,
    });
    h.frames(2);
}

/// Extrude Cut depth stops at the far face (#2398): dragged near the block's underside, the
/// cut's arrow takes its exact depth (not a round step) and outlines that face; OK cuts through.
#[test]
fn the_extrude_arrow_stops_at_a_parallel_face_and_outlines_it() {
    let mut h = cut_into_block();
    let stop = hold_arrow_at(&mut h, json!({"world":[5,5,-12.2]}));
    let stop = stop.expect("the arrow stops at the block's underside");
    assert_eq!((stop.body.as_str(), (stop.distance - 12.345678).abs() < 1e-9), ("Block", true), "{stop:?}");
    assert!((dialog_distance(&h) - 12.345678).abs() < 1e-9, "{}", dialog_distance(&h));
    let_go(&mut h);
    assert!(crate::extrude_face_snap::current().is_none(), "no outline once the arrow is let go");
    assert!((dialog_distance(&h) - 12.345678).abs() < 1e-9, "{}", dialog_distance(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let expected = 30.0 * 30.0 * 12.345678 - 10.0 * 10.0 * 12.345678;
    assert!((volume(&h, "Block") - expected).abs() < 1e-6, "{} for {expected}", volume(&h, "Block"));
}

/// The free drag (Ctrl held) passes the face by, and a face beside the profile never catches the
/// arrow: the distance stays the pointer's or a round step.
#[test]
fn the_extrude_arrow_passes_faces_beside_the_profile_and_in_a_free_drag() {
    let mut h = cut_into_block();
    // The other block's underside at -7.777 is not under the square.
    assert_eq!(hold_arrow_at(&mut h, json!({"world":[5,5,-7.75]})), None);
    // Its box, seen along the arrow, misses the square: its faces are never looked at.
    let faced = crate::extrude_face_snap::bodies_faced();
    assert!(faced.iter().any(|b| b == "Block") && !faced.iter().any(|b| b == "Beside"), "{faced:?}");
    assert!((dialog_distance(&h) - 7.777).abs() > 1e-6, "{}", dialog_distance(&h));
    let_go(&mut h);
    hold_free_drag_key(&mut h);
    assert_eq!(hold_arrow_at(&mut h, json!({"world":[5,5,-12.2]})), None);
    assert!((dialog_distance(&h) - 12.345678).abs() > 1e-3, "{}", dialog_distance(&h));
    let_go(&mut h);
}

/// With Preferences › Design › "Extrude arrow stops at faces" off, the arrow keeps the old
/// behaviour (#2398): dragged near the block's underside it takes a round step, not the face's
/// distance, and nothing is outlined.
#[test]
fn without_face_stops_the_extrude_arrow_moves_in_round_steps() {
    let mut h = cut_into_block();
    h.app.preferences.extrude_arrow_face_stops = false;
    assert_eq!(hold_arrow_at(&mut h, json!({"world":[5,5,-12.2]})), None);
    let d = dialog_distance(&h);
    assert!((d - 12.345678).abs() > 1e-3, "{d}");
    let step = crate::canvas::snap_step(h.app.cam.half_height(), solidcraft_engine::view::GridDrawContext::default());
    assert!(((d / step).round() * step - d).abs() < 1e-9, "{d} is not a multiple of the {step} mm step");
    let_go(&mut h);
}

/// The extrude "Depth" (a 10 x 10 x 10 block) and a later box "Pad" beside it, both in view.
fn two_features() -> Harness {
    let mut h = make(json!({}));
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":8,"width":8,"height":4,"name":"Pad"})).unwrap();
    h.app.animate_fit_all();
    h.frames(30);
    h
}

fn editing_feature(h: &Harness) -> Option<u64> {
    h.app.dialog.as_ref().and_then(|d| d.editing).map(|(id, _)| id)
}

fn feature_id(h: &Harness, name: &str) -> u64 {
    h.app.session.doc.find_feature(name).unwrap().id
}

// Double-clicking a body's face in the view opens the editor of the feature that made the face,
// as a double-click on that feature's row does (#10989).
#[test]
fn double_clicking_a_face_edits_the_feature_that_made_it() {
    let mut h = two_features();
    h.step(&json!({"click":{"world":[5,5,10]},"double":true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_some(), "the extrude's editor opens");
    assert_eq!(editing_feature(&h), Some(feature_id(&h, "Depth")));
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.settle();
    h.frames(30);
    assert!(h.app.dialog.is_none());
    // A face of the later feature opens that feature, not the extrude.
    h.step(&json!({"click":{"world":[34,4,4]},"double":true})).unwrap();
    h.frames(8);
    assert_eq!(editing_feature(&h), Some(feature_id(&h, "Pad")));
}

// It is the same editor the timeline row opens.
#[test]
fn double_clicking_a_face_opens_what_the_timeline_row_opens() {
    let mut h = two_features();
    open(&mut h);
    let from_row = h.app.dialog.as_ref().map(|d| (format!("{:?}", d.kind), d.editing.map(|e| e.0)));
    h.step(&json!({"widget":"Cancel"})).unwrap();
    h.settle();
    h.frames(30);
    h.step(&json!({"click":{"world":[5,5,10]},"double":true})).unwrap();
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().map(|d| (format!("{:?}", d.kind), d.editing.map(|e| e.0))), from_row);
}

// A single click only selects the face, and a double-click with Shift held is left to the selection.
#[test]
fn a_single_click_on_a_face_only_selects_it() {
    let mut h = two_features();
    h.step(&json!({"click":{"world":[5,5,10]}})).unwrap();
    h.frames(30);
    assert!(h.app.dialog.is_none() && h.app.pending_feature_edit.is_none());
    assert!(h.app.session.selection.iter().any(|s| matches!(s, solidcraft_engine::Sel::Face { .. })), "{:?}", h.app.session.selection);
    h.step(&json!({"click":{"world":[5,5,10]},"double":true,"shift":true})).unwrap();
    h.frames(8);
    assert!(h.app.dialog.is_none(), "a double-click with a modifier is left to the selection");
}

// Inside a dialog or tool the double-click does what it did: it does not swap the dialog.
#[test]
fn double_clicking_a_face_inside_an_open_dialog_leaves_it() {
    let mut h = two_features();
    h.app.start("solid.box");
    h.frames(4);
    let primitive = |h: &Harness| h.app.dialog.as_ref().is_some_and(|d| format!("{:?}", d.kind).starts_with("Primitive { cmd: \"solid.box\""));
    assert!(primitive(&h));
    h.step(&json!({"click":{"world":[5,5,10]},"double":true})).unwrap();
    h.frames(8);
    assert!(primitive(&h), "the Box dialog stays open");
    assert_eq!(editing_feature(&h), None);
    assert!(h.app.pending_feature_edit.is_none());
}

// In a component placed away from the origin the face is found in the component's own frame,
// so a later feature beside it is not opened instead: placed for good, or moved and not captured.
#[test]
fn double_clicking_a_face_of_a_moved_component_edits_its_feature() {
    for capture in [true, false] {
        let mut h = make(json!({}));
        let part = h.app.run("component.create", json!({"name":"Part","grounded":false})).unwrap();
        let occurrence = part["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"corner":[0,0,0],"length":4,"width":4,"height":4,"name":"Inner"})).unwrap();
        h.app.run("solid.box", json!({"corner":[20,0,0],"length":4,"width":4,"height":4,"name":"Later"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[40,0,0],"capture":capture})).unwrap();
        h.app.animate_fit_all();
        h.frames(30);
        h.step(&json!({"click":{"world":[42,2,4]},"double":true})).unwrap();
        h.frames(8);
        assert_eq!(editing_feature(&h), Some(feature_id(&h, "Inner")), "capture: {capture}");
    }
}

#[test]
fn surface_extrude_dialog_has_the_drag_arrow_on_every_side() {
    for (direction, tip_z) in [("positive", 10.0), ("negative", -10.0), ("symmetric", 5.0)] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("surface.extrude", json!({"sketch":"Base","distance":"10 mm","direction":direction,"name":"Wall","body_name":"Sheet"})).unwrap();
        h.frames(4);
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
        h.frames(8);
        let tip = h.at(&json!({"world":[5,5,tip_z]})).unwrap();
        let handle = h.at(&json!({"handle":"arrow"})).unwrap_or_else(|_| panic!("{direction}: a surface extrude shows the drag arrow"));
        assert!((handle[0] - tip[0]).det_hypot(handle[1] - tip[1]) < 1.0, "{direction}: {handle:?} expected {tip:?}");
        h.step(&json!({"drag":[{"handle":"arrow"},{"world":[5,5,if direction == "negative" { -30.0 } else { 30.0 }]}]})).unwrap();
        let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Extrude { distance, .. }), .. }) =
            &h.app.dialog
        else {
            panic!("surface extrude dialog")
        };
        let total = h.app.session.doc.eval(distance, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        let expected = if direction == "symmetric" { 60.0 } else { 30.0 };
        assert!((total - expected).abs() < 1.0, "{direction}: dragging the arrow sets the distance, got {distance}");
    }
}

#[test]
fn taper_angle_steps_by_one_degree() {
    let mut h = make(json!({}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    let taper = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        crate::dialogs::Kind::Extrude { taper, .. } => taper.clone(),
        other => panic!("extrude: {other:?}"),
    };
    assert_eq!(taper(&h), "0°");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
    assert_eq!(taper(&h), "1°");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle down"}})).unwrap();
    assert_eq!(taper(&h), "0°");

    h.step(&json!({"click":{"handle":"dialog:Taper Angle"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"key":"Backspace"})).unwrap();
    assert_eq!(taper(&h), "");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
    assert_eq!(taper(&h), "1°");
}

/// Taper Angle 2 (#22419) shows with Two Sides only. Empty, it shows the first side's taper
/// and the second side takes that one; its step arrows start from it.
#[test]
fn taper_angle_2_starts_from_the_first_sides_taper() {
    let mut h = make(json!({"distance":"10 mm","distance2":"3 mm","taper":"4 deg"}));
    // A saved taper opens Advanced.
    open(&mut h);
    let taper2 = |h: &Harness| match &h.app.dialog.as_ref().unwrap().kind {
        crate::dialogs::Kind::Extrude { taper2, .. } => taper2.clone(),
        other => panic!("extrude: {other:?}"),
    };
    assert_eq!(taper2(&h), "");
    h.step(&json!({"click":{"handle":"dialog:ui.taper_angle_2 up"}})).unwrap();
    assert_eq!(taper2(&h), "5 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(extent(&h).taper2.as_deref(), Some("5 deg"));
}

/// A top view leaves the offset in the screen plane. Measure the drag from
/// the actual tip: the arrow may stand on any of the four accessible sides.
fn offset_drag(h: &mut Harness, by: f64) -> ([f64; 2], [f64; 2]) {
    let tip = h.at(&json!({"handle":"size:profile_offset"})).unwrap();
    let centre = h.at(&json!({"world":[5,5,0]})).unwrap();
    let unit = h.at(&json!({"world":[6,5,0]})).unwrap();
    let dx = tip[0] - centre[0];
    let dy = tip[1] - centre[1];
    let scale = by * (unit[0] - centre[0]).det_hypot(unit[1] - centre[1]) / dx.det_hypot(dy);
    (tip, [tip[0] + dx * scale, tip[1] + dy * scale])
}

fn pull_offset(h: &mut Harness, by: f64) {
    let (from, to) = offset_drag(h, by);
    h.step(&json!({"drag":[from,to],"steps":12,"alt":true})).unwrap();
    h.settle();
}

fn offset_view(h: &mut Harness) {
    h.call("ui.prefs", json!({"look_at_anim":false}));
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.view", json!({"view":"fit"}));
    h.settle();
}

fn offset_text(h: &Harness) -> &str {
    let crate::dialogs::Kind::Extrude { profile_offset, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("Extrude") };
    profile_offset
}

#[test]
fn profile_offset_pulls_through_zero_and_keeps_start_and_depth() {
    let mut h = make(json!({"profile_offset":"1 mm","start_offset":"3 mm"}));
    let before = extent(&h);
    h.call("ui.resize", json!({"width":960,"height":600}));
    offset_view(&mut h);
    open(&mut h);
    pull_offset(&mut h, -2.0);
    let read = |h: &Harness| h.app.session.doc.eval(offset_text(h), solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((read(&h) + 1.0).abs() < 0.01, "{}", offset_text(&h));
    assert_eq!(dialog_distance(&h), 10.0);
    let area = egui::Id::unique("sc_size_arrow").with("profile_offset").with("area");
    let rect = h.ctx.memory(|m| m.area_rect(area)).expect("the exact entry box");
    assert!(!rect.intersects(h.app.viewport.dialog_rect.unwrap()));
    assert!(!rect.contains(crate::scenario::handle_at("size:profile_offset").unwrap()));
    h.step(&json!({"key":"Z","cmd":true})).unwrap();
    h.settle();
    assert_eq!(read(&h), 1.0);
    pull_offset(&mut h, -2.0);
    h.step(&json!({"text":"-0.75 mm"})).unwrap();
    h.frames_after_preview(4);
    assert_eq!(read(&h), -0.75);
    let commands = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let preview = h.app.session.preview(&commands).unwrap();
    let volume = solidcraft_engine::doc::kernel::measure(&preview.after.body("Main").unwrap().body).unwrap().volume;
    assert!((volume - 8.5 * 8.5 * 10.0).abs() < 1e-6);
    h.step(&json!({"widget":"OK"})).unwrap();
    let mut wanted = before.clone();
    wanted.profile_offset = Some("-0.75 mm".into());
    assert_eq!(extent(&h), wanted);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(extent(&h), before);
}

#[test]
fn profile_offset_is_available_from_blank_and_escape_reverts_just_the_pull() {
    let mut h = make(json!({}));
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    offset_view(&mut h);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.settle();
    let (tip, to) = offset_drag(&mut h, 2.0);
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let button =
        |at, pressed| egui::Event::PointerButton { pos: pos(at), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    h.frame_with(vec![egui::Event::PointerMoved(pos(tip))]);
    h.frame_with(vec![button(tip, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(pos(to))]);
    h.frame();
    assert!(!offset_text(&h).is_empty());
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frame_with(vec![button(to, false)]);
    h.settle();
    assert!(offset_text(&h).is_empty());
    pull_offset(&mut h, 1.0);
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "solid.extrude");
    let offset = cmds[0].1["profile_offset"].as_str().unwrap();
    assert!((h.app.session.doc.eval(offset, solidcraft_engine::doc::expr::Kind::Length).unwrap() - 1.0).abs() < 0.01);
    h.step(&json!({"click":{"handle":"dialog:Thin Extrude"}})).unwrap();
    h.settle();
    assert!(crate::scenario::handle_at("size:profile_offset").is_none());
}

#[test]
fn profile_offset_keeps_a_parameter_and_leaves_a_formula_alone() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"gap","expression":"1 mm"})).unwrap();
    let mut h = make_in(h, json!({"profile_offset":"gap"}));
    offset_view(&mut h);
    open(&mut h);
    pull_offset(&mut h, -2.0);
    let value = |h: &Harness| h.app.session.doc.eval("gap", solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert_eq!(value(&h), 1.0);
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "parameters.change");
    assert_eq!(cmds[1].1["params"]["profile_offset"], "gap");
    h.step(&json!({"widget":"OK"})).unwrap();
    h.settle();
    assert_eq!(extent(&h).profile_offset.as_deref(), Some("gap"));
    assert!((value(&h) + 1.0).abs() < 0.01);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(value(&h), 1.0);
    open(&mut h);
    let crate::dialogs::Kind::Extrude { profile_offset, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Extrude") };
    *profile_offset = "gap / 2".into();
    h.settle();
    assert!(crate::scenario::handle_at("size:profile_offset").is_none());
    assert_eq!(offset_text(&h), "gap / 2");
}

#[test]
fn profile_offset_apply_while_thin_restores_the_name_without_changing_the_parameter() {
    let mut h = Harness::new();
    h.app.run("parameters.add", json!({"name":"gap","expression":"1 mm"})).unwrap();
    let mut h = make_in(h, json!({}));
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    offset_view(&mut h);
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    let crate::dialogs::Kind::Extrude { profile_offset, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Extrude") };
    *profile_offset = "gap".into();
    h.settle();
    // With the sketch fitted, one candidate lies under the ribbon. Another side is free.
    let tip = crate::scenario::handle_at("size:profile_offset").unwrap();
    assert!(!crate::shell::covered(&h.app, tip), "offset arrow hidden at {tip:?}");
    pull_offset(&mut h, 1.0);
    assert!(crate::dialog_pulled_parameter::changes(h.app.dialog.as_ref().unwrap()));
    let thin = json!({"click":{"handle":"dialog:Thin Extrude"}});
    h.step(&thin).unwrap();
    h.settle();
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds[0].0, "solid.extrude");
    assert!(cmds[0].1.get("profile_offset").is_none());
    let before = h.app.session.doc.features.len();
    h.step(&json!({"widget":"Apply"})).unwrap();
    h.settle();
    assert_eq!(h.app.session.doc.features.len(), before + 1);
    assert_eq!(h.app.session.doc.eval("gap", solidcraft_engine::doc::expr::Kind::Length).unwrap(), 1.0);
    h.step(&thin).unwrap();
    h.settle();
    assert_eq!(offset_text(&h), "gap");
}

#[test]
fn profile_offset_collapse_is_refused_like_the_same_typed_value() {
    let mut h = make(json!({}));
    offset_view(&mut h);
    open(&mut h);
    pull_offset(&mut h, -6.0);
    let pulled = offset_text(&h).to_owned();
    let refuse = |h: &mut Harness| {
        let commands = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        h.app.session.preview(&commands).expect_err("profile collapsed").to_string()
    };
    let error = refuse(&mut h);
    assert!(error.contains("leaves nothing of the profile"), "{error}");
    h.step(&json!({"widget":"Cancel"})).unwrap();
    assert_eq!(extent(&h).profile_offset, None);
    open(&mut h);
    let crate::dialogs::Kind::Extrude { profile_offset, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Extrude") };
    *profile_offset = pulled;
    assert_eq!(refuse(&mut h), error);
}

/// The arrow's way from the middle of the 10 mm square, as the nearest of the four sides.
fn offset_side(h: &mut Harness) -> [f64; 2] {
    let tip = h.at(&json!({"handle":"size:profile_offset"})).unwrap();
    let centre = h.at(&json!({"world":[5,5,0]})).unwrap();
    let [dx, dy] = [tip[0] - centre[0], tip[1] - centre[1]];
    if dx.abs() > dy.abs() { [dx.signum(), 0.0] } else { [0.0, dy.signum()] }
}

/// The four sides of a square are equally good places for the arrow. Rounding must not send it
/// from one to another while the view zooms, nor take the value box away from a typed number.
#[test]
fn profile_offset_arrow_keeps_its_side_while_zooming_and_typing() {
    let mut h = make(json!({}));
    offset_view(&mut h);
    open(&mut h);
    // Fitted to the view, the first step inward would put the arrow under a panel.
    h.call("ui.scroll", json!({"x":800,"y":550,"delta":-120}));
    h.settle();
    let first = offset_side(&mut h);
    for step in 0..24 {
        // Outward on the whole: the arrow never leaves the view.
        let delta = if step % 2 == 0 { 15 } else { -25 };
        h.call("ui.scroll", json!({"x":500,"y":400,"delta":delta}));
        h.settle();
        assert_eq!(offset_side(&mut h), first, "zoom step {step}");
    }
    pull_offset(&mut h, 1.0);
    let pulled = offset_side(&mut h);
    h.step(&json!({"text":"1."})).unwrap();
    for digit in ["2", "3", "7", "5", "1", "6"] {
        h.step(&json!({"text":digit})).unwrap();
        h.frames_after_preview(2);
        assert_eq!(offset_side(&mut h), pulled, "typed {}", offset_text(&h));
    }
    assert_eq!(offset_text(&h), "1.237516");
}

/// Over the horizon of a perspective view a pull ends behind the camera, where the arrow has no
/// tip to draw. Esc still takes back just the pull, and the window stays open.
#[test]
fn profile_offset_escape_reverts_a_pull_that_ends_behind_the_camera() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[-1,-6],"p1":[1,6]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.call("ui.prefs", json!({"look_at_anim":false}));
    h.call("ui.set", json!({"perspective":true}));
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    // From the front, low over the sketch: the arrow on the long near side points at the viewer.
    h.call("ui.camera", json!({"target":[0,0,0],"distance":14,"yaw":-std::f64::consts::FRAC_PI_2,"pitch":0.2}));
    h.settle();
    let tip = h.at(&json!({"handle":"size:profile_offset"})).unwrap();
    let horizon = h.at(&json!({"world":[-1e7,0,0]})).unwrap();
    let pos = |p: [f64; 2]| egui::pos2(p[0] as f32, p[1] as f32);
    let button =
        |at, pressed| egui::Event::PointerButton { pos: pos(at), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
    let over = [tip[0], horizon[1] - 60.0];
    h.frame_with(vec![egui::Event::PointerMoved(pos(tip))]);
    h.frame_with(vec![button(tip, true)]);
    h.frame_with(vec![egui::Event::PointerMoved(pos(over))]);
    h.frame();
    let mm = h.app.session.doc.eval(offset_text(&h), solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!(mm > 14.0, "the camera is 14 mm away: {mm}");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frame_with(vec![button(over, false)]);
    h.settle();
    assert!(h.app.dialog.is_some(), "Esc closed the window");
    assert_eq!(offset_text(&h), "");
}

/// A pull that snaps to zero from below is zero, not "-0.00 mm".
#[test]
fn profile_offset_pulled_just_below_zero_reads_plain_zero() {
    let mut h = make(json!({"profile_offset":"1 mm"}));
    offset_view(&mut h);
    open(&mut h);
    let (from, to) = offset_drag(&mut h, -1.01);
    h.step(&json!({"drag":[from,to],"steps":12})).unwrap();
    h.settle();
    assert_eq!(offset_text(&h), "0.00 mm");
}

/// Profile Offset (#36512) is typed in the Extrude window, moves every wall of the part by it, and
/// is there again when the part is edited: kept by an OK that changes nothing else, and as drawn
/// again once cleared. A thin wall shows no such field and is sent none, whatever was typed.
#[test]
fn profile_offset_is_typed_kept_and_cleared_in_the_window() {
    let mut h = make(json!({}));
    let bounds = |h: &Harness| h.app.session.world_state().unwrap().body("Main").unwrap().mesh().bounds();
    let field = "dialog:ui.profile_offset";
    let set = |h: &mut Harness, text: &str| {
        h.step(&json!({"click":{"handle":field}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"key":"Backspace"})).unwrap();
        if !text.is_empty() {
            h.step(&json!({"text":text})).unwrap();
        }
    };
    let ok = |h: &mut Harness| {
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    };
    let grown = |h: &Harness, d: f64| {
        let b = bounds(h);
        for (got, want) in [(b.min.x, -d), (b.min.y, -d), (b.max.x, 10.0 + d), (b.max.y, 10.0 + d), (b.min.z, 0.0), (b.max.z, 10.0)] {
            assert!((got - want).abs() < 1e-6, "moved by {d}: {b:?}");
        }
    };
    assert_eq!(extent(&h).profile_offset, None);
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:section:Advanced"}})).unwrap();
    set(&mut h, "0.2 mm");
    ok(&mut h);
    assert_eq!(extent(&h).profile_offset.as_deref(), Some("0.2 mm"));
    grown(&h, 0.2);
    // A saved offset opens Advanced, and an OK that changes nothing keeps it.
    open(&mut h);
    assert!(crate::scenario::handle_at(field).is_some(), "shown at once");
    ok(&mut h);
    assert_eq!(extent(&h).profile_offset.as_deref(), Some("0.2 mm"));
    grown(&h, 0.2);
    // Thin Extrude hides the field and leaves its text out.
    open(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Thin Extrude"}})).unwrap();
    h.frames(4);
    assert!(crate::scenario::handle_at(field).is_none(), "not offered for a thin wall");
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["thin"], json!(true), "{:?}", commands[0]);
    assert!(commands[0].1["params"].get("profile_offset").is_none(), "{:?}", commands[0]);
    h.step(&json!({"click":{"handle":"dialog:Thin Extrude"}})).unwrap();
    h.frames(4);
    set(&mut h, "");
    ok(&mut h);
    assert_eq!(extent(&h).profile_offset, None);
    grown(&h, 0.0);
}

/// Surface Extrude's Extent Type takes To Object (#16537): the window adds Extrude's To Object
/// input, OK makes the surface end at the face picked there, and editing it again shows the
/// same extent and pick.
#[test]
fn surface_extrude_dialog_ends_at_a_picked_face() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner":[-5,-5,10],"length":10,"width":10,"height":5,"body_name":"Lid"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-3,0],[3,0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","curves":["l1"],"distance":"4 mm","name":"Wall","body_name":"Sheet"})).unwrap();
    h.frames(4);
    let surf = |h: &Harness| match &h.app.dialog {
        Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Surface(k @ crate::dialogs_surface::Surf::Extrude { .. }), .. }) => k.clone(),
        _ => panic!("surface extrude dialog"),
    };
    let extent = |h: &Harness| match h.app.session.doc.features.iter().find(|f| f.name == "Wall").map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. }) => extent.clone(),
        _ => panic!("the surface extrude"),
    };
    let top = |h: &Harness| solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox.max.z;

    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Object"}})).unwrap();
    h.frames(2);
    assert!(matches!(surf(&h), crate::dialogs_surface::Surf::Extrude { to_object: true, .. }));
    let lid = crate::dialogs::face_sel(&h.app.session, cad_values::Vec3::new(0.0, 0.0, 10.0)).expect("the lid's bottom face");
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert_eq!(d.active_input().unwrap().label, "To Object", "the To Object input takes the next pick");
        let active = d.active;
        d.inputs[active].items = vec![lid];
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(extent(&h).to.map(|p| p.0), Some(cad_values::Vec3::new(0.0, 0.0, 10.0)));
    assert!((top(&h) - 10.0).abs() < 1e-6, "the surface ends at the lid: {}", top(&h));

    // Editing it again shows To Object with the face, and OK keeps it.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    assert!(matches!(surf(&h), crate::dialogs_surface::Surf::Extrude { to_object: true, .. }));
    let picked = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "To Object").map(|i| i.items.len());
    assert_eq!(picked, Some(1));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(extent(&h).to.map(|p| p.0), Some(cad_values::Vec3::new(0.0, 0.0, 10.0)));
}

/// Surface Extrude's Taper Angle (#10129): the row steps by a degree as Extrude's does, OK saves
/// the taper with the feature and the walls lean (a 10 mm square over 10 mm at 1°: the far loop
/// is 10 + 2 × 10 tan 1° wide), and editing shows it again. Symmetric takes no taper yet: the
/// row is gone there and OK sends none, so the sheet is straight.
#[test]
fn surface_extrude_dialog_takes_a_taper_angle() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","distance":"10 mm","name":"Wall","body_name":"Sheet"})).unwrap();
    h.frames(4);
    let taper = |h: &Harness| match &h.app.dialog {
        Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Extrude { taper, .. }), .. }) => {
            taper.clone()
        }
        _ => panic!("surface extrude dialog"),
    };
    let saved = |h: &Harness| match h.app.session.doc.features.iter().find(|f| f.name == "Wall").map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. }) => extent.taper.as_ref().map(|t| t.to_string()),
        _ => panic!("the surface extrude"),
    };
    let width = |h: &Harness| {
        let bb = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox;
        bb.max.x - bb.min.x
    };
    assert_eq!(saved(&h), None);

    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    assert_eq!(taper(&h), "0 deg");
    h.step(&json!({"click":{"handle":"dialog:Taper Angle up"}})).unwrap();
    assert_eq!(taper(&h), "1 deg");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(saved(&h).as_deref(), Some("1 deg"));
    let want = 10.0 + 2.0 * 10.0 * 1f64.to_radians().det_tan();
    assert!((width(&h) - want).abs() < 1e-6, "{} vs {want}", width(&h));

    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    assert_eq!(taper(&h), "1 deg");
    h.step(&json!({"click":{"handle":"dialog:Direction"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Direction:Symmetric"}})).unwrap();
    h.frames(2);
    assert!(h.at(&json!({"handle":"dialog:Taper Angle up"})).is_err(), "Symmetric shows no Taper Angle");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(saved(&h), None);
    assert!((width(&h) - 10.0).abs() < 1e-9, "{}", width(&h));
}

/// Surface Extrude's Start (#36979): an edit keeps the feature's start offset, Profile Plane
/// drops it, and Offset opens with 5 mm. A 4 mm wall of a line on XY stands from z = offset to
/// z = offset + 4.
#[test]
fn surface_extrude_dialog_keeps_and_changes_the_start_offset() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-3,0],[3,0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let wall = json!({"sketch":"Base","curves":["l1"],"distance":"4 mm","start_offset":"7 mm","name":"Wall","body_name":"Sheet"});
    h.app.run("surface.extrude", wall).unwrap();
    h.frames(4);
    let saved = |h: &Harness| match h.app.session.doc.features.iter().find(|f| f.name == "Wall").map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. }) => extent.start_offset.as_ref().map(|s| s.to_string()),
        _ => panic!("the surface extrude"),
    };
    let ends = |h: &Harness| {
        let bb = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox;
        (bb.min.z, bb.max.z)
    };
    let edit = |h: &mut Harness| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
        h.frames(4);
    };
    let ok = |h: &mut Harness| {
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    };
    let start = |h: &mut Harness, choice: &str| {
        h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
        h.step(&json!({"widget":choice})).unwrap();
        h.frames(2);
    };
    let at = |h: &Harness, low: f64| {
        let (min, max) = ends(h);
        assert!((min - low).abs() < 1e-6 && (max - low - 4.0).abs() < 1e-6, "{min} to {max}, wanted from {low}");
    };

    edit(&mut h);
    ok(&mut h);
    assert_eq!(saved(&h).as_deref(), Some("7 mm"));
    at(&h, 7.0);

    edit(&mut h);
    start(&mut h, "Profile Plane");
    assert!(crate::scenario::handle_at("dialog:Offset").is_none());
    ok(&mut h);
    assert_eq!(saved(&h), None);
    at(&h, 0.0);

    edit(&mut h);
    start(&mut h, "Offset");
    assert!(crate::scenario::handle_at("dialog:Offset").is_some());
    ok(&mut h);
    assert_eq!(saved(&h).as_deref(), Some("5 mm"));
    at(&h, 5.0);
}

/// Surface Extrude's Start takes From Object (#36979): an edit keeps the picked face, and the
/// arrow starts on it. A 4 mm wall from the top of a box 8 mm high stands from z = 8 to 12;
/// Profile Plane drops the object, and the wall stands from 0 to 4.
#[test]
fn surface_extrude_dialog_keeps_the_from_object() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":8,"body_name":"Step"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-3,0],[3,0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let wall = json!({"sketch":"Base","curves":["l1"],"distance":"4 mm","from":[25,5,8],"name":"Wall","body_name":"Sheet"});
    h.app.run("surface.extrude", wall).unwrap();
    h.frames(4);
    let from = |h: &Harness| match h.app.session.doc.features.iter().find(|f| f.name == "Wall").map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, .. }) => extent.from.is_some(),
        _ => panic!("the surface extrude"),
    };
    let at = |h: &Harness, low: f64| {
        let bb = solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox;
        assert!((bb.min.z - low).abs() < 1e-6 && (bb.max.z - low - 4.0).abs() < 1e-6, "{} to {}, wanted from {low}", bb.min.z, bb.max.z);
    };
    let edit = |h: &mut Harness| {
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
        h.frames(4);
    };
    let ok = |h: &mut Harness| {
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    };

    edit(&mut h);
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!(crate::dialogs::object_on(&dialog.inputs, crate::dialogs::FROM_OBJECT));
    let arrow = crate::canvas::anchor(&h.app, dialog).unwrap().0;
    assert!((arrow.z - 8.0).abs() < 1e-6, "{arrow:?}");
    ok(&mut h);
    assert!(from(&h));
    at(&h, 8.0);

    edit(&mut h);
    h.step(&json!({"click":{"handle":"dialog:Start"}})).unwrap();
    h.step(&json!({"widget":"Profile Plane"})).unwrap();
    h.frames(2);
    ok(&mut h);
    assert!(!from(&h));
    at(&h, 0.0);
}

/// Surface Extrude's Extent Type takes To Next (#16537): no pick and no length, OK makes each
/// wall end at the first body in its way, Flipped runs it the other way, and editing it again
/// shows To Next with its direction.
#[test]
fn surface_extrude_dialog_runs_to_the_next_body() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner":[-5,-5,10],"length":10,"width":10,"height":5,"body_name":"Lid"})).unwrap();
    h.app.run("solid.box", json!({"corner":[-5,-5,-8],"length":10,"width":10,"height":1,"body_name":"Floor"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.line", json!({"points":[[-3,0],[3,0]],"ids":["l1"]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("surface.extrude", json!({"sketch":"Base","curves":["l1"],"distance":"4 mm","name":"Wall","body_name":"Sheet"})).unwrap();
    h.frames(4);
    let surf = |h: &Harness| match &h.app.dialog {
        Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Surface(k @ crate::dialogs_surface::Surf::Extrude { .. }), .. }) => k.clone(),
        _ => panic!("surface extrude dialog"),
    };
    let to_next = |h: &Harness| match h.app.session.doc.features.iter().find(|f| f.name == "Wall").map(|f| &f.kind) {
        Some(solidcraft_engine::doc::FeatureKind::SurfaceExtrude { extent, to_next, .. }) => (*to_next, extent.direction),
        _ => panic!("the surface extrude"),
    };
    let bbox = |h: &Harness| solidcraft_engine::kernel::measure(&h.app.session.world_state().unwrap().body("Sheet").unwrap().body).unwrap().bbox;

    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:Extent Type"}})).unwrap();
    h.step(&json!({"click": {"handle": "dialog:Extent Type:To Next"}})).unwrap();
    h.frames(2);
    assert!(matches!(surf(&h), crate::dialogs_surface::Surf::Extrude { to_next: true, to_object: false, .. }));
    {
        let d = h.app.dialog.as_mut().unwrap();
        assert!(d.inputs.iter().all(|i| i.label != "To Object"), "To Next takes no pick");
        assert!(d.primary().is_none(), "To Next has no length to type or drag");
    }
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(to_next(&h), (true, solidcraft_engine::doc::Direction::Positive));
    assert!((bbox(&h).max.z - 10.0).abs() < 1e-6, "the surface ends at the lid: {:?}", bbox(&h));

    // Editing it again shows To Next; Flipped runs the wall down to the floor's top at z = -7.
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    assert!(matches!(surf(&h), crate::dialogs_surface::Surf::Extrude { to_next: true, direction: 0, .. }));
    if let Some(crate::dialogs::Dialog { kind: crate::dialogs::Kind::Surface(crate::dialogs_surface::Surf::Extrude { direction, .. }), .. }) =
        h.app.dialog.as_mut()
    {
        *direction = 2;
    }
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(to_next(&h), (true, solidcraft_engine::doc::Direction::Negative));
    let bb = bbox(&h);
    assert!((bb.min.z + 7.0).abs() < 1e-6 && bb.max.z.abs() < 1e-6, "the surface ends at the floor: {bb:?}");
    h.step(&json!({"call":"ui.editFeature","params":{"feature":"Wall"}})).unwrap();
    h.frames(4);
    assert!(matches!(surf(&h), crate::dialogs_surface::Surf::Extrude { to_next: true, direction: 2, .. }));
}

/// Double-clicking the distance arrow in the view reverses the direction, as Reverse Direction
/// does, and keeps the distance (#17402); Symmetric has no direction to reverse.
#[test]
fn double_click_on_the_arrow_reverses_the_direction() {
    use solidcraft_engine::doc::Direction;
    let mut h = make(json!({}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    let e = extent(&h);
    assert_eq!(e.direction, Direction::Negative);
    let distance = h.app.session.doc.eval(e.distance.as_str(), solidcraft_engine::doc::expr::Kind::Length).unwrap();
    assert!((distance - 10.0).abs() < 1e-9, "the distance stays: {}", e.distance);
    open(&mut h);
    h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h).direction, Direction::Positive, "a second double-click turns it back");

    let mut h = make(json!({"direction":"symmetric"}));
    open(&mut h);
    h.step(&json!({"click":{"handle":"arrow"},"double":true})).unwrap();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert_eq!(extent(&h).direction, Direction::Symmetric, "Symmetric stays symmetric");
}

/// Two boxes and a sketch on the first one's top face whose rectangle reaches over the second
/// one's top too, as when one extrusion should bridge parts (#17657).
fn two_boxes_and_a_bridge() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Left"})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"body_name":"Right"})).unwrap();
    let sketch =
        h.app.run("sketch.create", json!({"plane":{"face":[5,5,10]},"name":"Bridge","project_edges":false})).unwrap()["sketch"].as_u64().unwrap();
    let plane = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().plane;
    let at = |x: f64, y: f64| {
        use solidcraft_engine::geom::prelude::*;
        let q = plane.to_local(cad_values::Vec3::new(x, y, 10.0));
        json!([q.x, q.y])
    };
    h.app.run("sketch.rectangle.two_point", json!({"p0": at(2.0, 2.0), "p1": at(28.0, 8.0)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(4);
    (h, sketch)
}

fn target_bodies(h: &Harness) -> Option<Vec<String>> {
    use crate::selection::SelectionExt;
    let d = h.app.dialog.as_ref()?;
    d.inputs.iter().find(|i| i.label == "Target Bodies").map(|i| i.items.body_names())
}

fn overlapping_boxes_and_a_cut_profile() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    for (name, x) in [("Left", 0), ("Right", 30)] {
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10,"corner":[x,0,0],"operation":"new","body_name":name})).unwrap();
    }
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","offset":"10 mm","name":"CutProfile"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[32,5],"p1":[38,15]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(4);
    (h, sketch)
}

/// A To Object cut through overlapping bodies can leave the unpicked body intact (#17323).
#[test]
fn extrude_cut_only_cuts_the_target_bodies_picked_in_the_dialog() {
    for (through_all, picked, hidden_left) in [(false, false, false), (false, true, false), (true, true, false), (false, false, true)] {
        let (mut h, sketch) = overlapping_boxes_and_a_cut_profile();
        if hidden_left {
            h.app.session.visibility.hidden_bodies.push("Left".into());
        }
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        h.app.start("solid.extrude");
        h.frames(4);
        {
            let d = h.app.dialog.as_mut().unwrap();
            let crate::dialogs::Kind::Extrude { operation, auto_op, direction, all, .. } = &mut d.kind else { panic!("extrude") };
            *operation = 2;
            *auto_op = false;
            *direction = 1;
            *all = through_all;
            if !through_all {
                d.pick(&h.app.session, solidcraft_engine::Sel::Vertex { body: "Right".into(), point: cad_values::Vec3::new(35.0, 10.0, 0.0) });
            }
        }
        h.frames(2);
        // The profile is on no body's face: the box is All, hidden Left or not.
        assert_eq!(target_bodies(&h), Some(vec![]), "Cut shows Target Bodies");
        if picked {
            let d = h.app.dialog.as_mut().unwrap();
            d.active = d.inputs.iter().position(|i| i.label == "Target Bodies").unwrap();
            d.pick(&h.app.session, solidcraft_engine::Sel::Body { name: "Right".into() });
        }
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        // All cuts a hidden body too: Left is left alone only when Right alone is picked.
        let left_volume = if picked { 8000.0 } else { 7400.0 };
        assert!((volume(&h, "Left") - left_volume).abs() < 1e-6);
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
        let FeatureKind::Extrude { targets, extent, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("extrude") };
        assert_eq!(targets.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), if picked { vec!["Right"] } else { vec![] });
        assert_eq!(extent.to.as_ref().map(|p| p.0), (!through_all).then_some(cad_values::Vec3::new(35.0, 10.0, 0.0)));
        assert_eq!(extent.through_all, through_all);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((volume(&h, "Left") - 8000.0).abs() < 1e-6);
        assert!((volume(&h, "Right") - 8000.0).abs() < 1e-6);
        h.app.run("edit.redo", json!({})).unwrap();
        assert!((volume(&h, "Left") - left_volume).abs() < 1e-6);
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
    }
}

/// A Cut sketched on one body's face goes through every body it meets: Target Bodies starts at
/// All, not with the body the sketch is on ([T-6296](https://tickets.solidcraft.io/t/6296)). An
/// Intersect starts at All too. Only a Join starts with that body.
#[test]
fn extrude_cut_sketched_on_a_body_face_cuts_every_body_it_meets() {
    for (operation, expected) in [(2, [808.0, 760.0, 808.0]), (3, [192.0, 240.0, 192.0])] {
        let mut h = Harness::new();
        for (name, x) in [("Left", 0), ("Middle", 20), ("Right", 40)] {
            h.app.run("solid.box", json!({"corner":[x,0,0],"length":10,"width":10,"height":10,"body_name":name})).unwrap();
        }
        let sketch = h.app.run("sketch.create", json!({"plane":{"face":[25,5,10]},"name":"Across","project_edges":false})).unwrap()["sketch"]
            .as_u64()
            .unwrap();
        let plane = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().plane;
        let at = |x: f64, y: f64| {
            use solidcraft_engine::geom::prelude::*;
            let q = plane.to_local(cad_values::Vec3::new(x, y, 10.0));
            json!([q.x, q.y])
        };
        h.app.run("sketch.rectangle.two_point", json!({"p0": at(2.0, 2.0), "p1": at(48.0, 8.0)})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(4);
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        h.app.start("solid.extrude");
        h.frames(4);
        {
            let d = h.app.dialog.as_mut().unwrap();
            let crate::dialogs::Kind::Extrude { operation: op, auto_op, direction, distance, .. } = &mut d.kind else { panic!("extrude") };
            *op = operation;
            *auto_op = false;
            *direction = 1;
            *distance = "4 mm".into();
        }
        h.frames(2);
        assert_eq!(target_bodies(&h), Some(vec![]), "operation {operation}: All, not only Middle, the body the sketch is on");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        let FeatureKind::Extrude { targets, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("extrude") };
        assert!(targets.is_empty(), "operation {operation}: All stores no targets: {targets:?}");
        // The 46 x 6 rectangle, 4 mm deep, meets 8 x 6 of Left and Right and 10 x 6 of Middle:
        // a Cut takes 192, 240 and 192 mm3 out of each 1000 mm3 box, an Intersect keeps them.
        for (name, want) in ["Left", "Middle", "Right"].into_iter().zip(expected) {
            assert!((volume(&h, name) - want).abs() < 1e-6, "operation {operation}: {name} is {} mm3, not {want}", volume(&h, name));
        }
    }
}

/// A cut made at All from the top level on a part's face stores that part, not its bodies
/// (T-6296). Editing it shows All in Target Bodies, and OK keeps the part: the part's other
/// body stays cut and the top level's own body stays whole.
#[test]
fn editing_a_cut_scoped_to_a_part_shows_all_and_keeps_the_part() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner":[0,20,0],"length":10,"width":10,"height":10,"body_name":"R"})).unwrap();
    let part = h.app.run("component.create", json!({"name":"A"})).unwrap()["component"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"A1"})).unwrap();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"body_name":"A2"})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let sketch =
        h.app.run("sketch.create", json!({"plane":{"face":[5,5,10]},"name":"Across","project_edges":false})).unwrap()["sketch"].as_u64().unwrap();
    let plane = crate::open_meshing::session_world(&h.app.session).sketch(sketch).unwrap().plane;
    let at = |x: f64, y: f64| {
        use solidcraft_engine::geom::prelude::*;
        let q = plane.to_local(cad_values::Vec3::new(x, y, 10.0));
        json!([q.x, q.y])
    };
    h.app.run("sketch.rectangle.two_point", json!({"p0": at(2.0, 2.0), "p1": at(28.0, 28.0)})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Across","operation":"cut","distance":-4,"all_bodies_touched":true,"name":"Depth"})).unwrap();
    let stored = |h: &Harness| h.app.session.doc.find_feature("Depth").unwrap().participants.clone();
    assert_eq!(stored(&h), solidcraft_engine::doc::part_scope_participants(part));
    open(&mut h);
    assert_eq!(target_bodies(&h), Some(vec![]), "a part scope is All in the box, no body names");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(stored(&h), solidcraft_engine::doc::part_scope_participants(part), "OK keeps the part");
    // 8 x 8 x 4 = 256 mm3 out of A1, 8 x 8 x 4 = 256 out of A2; R is left alone.
    assert!((volume(&h, "A1") - 744.0).abs() < 1e-6, "A1 {}", volume(&h, "A1"));
    assert!((volume(&h, "A2") - 744.0).abs() < 1e-6, "A2 {}", volume(&h, "A2"));
    assert!((volume(&h, "R") - 1000.0).abs() < 1e-6, "R {}", volume(&h, "R"));
    // Visibility is no part of the scope: with A2 hidden, a deeper cut (6 mm down, as the -4 was:
    // 8 x 8 x 6 = 384 mm3 out of each) still cuts it, and the part is kept.
    h.app.run("browser.visibility", json!({"items": ["A2"], "visible": false})).unwrap();
    open(&mut h);
    assert_eq!(target_bodies(&h), Some(vec![]), "still All with A2 hidden");
    {
        let crate::dialogs::Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("extrude") };
        *distance = "-6 mm".into();
    }
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert_eq!(stored(&h), solidcraft_engine::doc::part_scope_participants(part), "the edit keeps the part");
    for (name, want) in [("A1", 616.0), ("A2", 616.0), ("R", 1000.0)] {
        assert!((volume(&h, name) - want).abs() < 1e-6, "after the edit, A2 hidden: {name} {}", volume(&h, name));
    }
}

#[test]
fn editing_extrude_cut_restores_targets_and_clearing_them_takes_every_body() {
    for participants in [vec![], vec!["Left"]] {
        let (mut h, _) = overlapping_boxes_and_a_cut_profile();
        h.app
            .run(
                "solid.extrude",
                json!({"sketch":"CutProfile","operation":"cut","direction":"negative","to":[35,10,0],
            "targets":["Right"],"participants":participants,"name":"Depth"}),
            )
            .unwrap();
        let undo = h.app.session.undo.len();
        open(&mut h);
        assert_eq!(target_bodies(&h), Some(vec!["Right".into()]));
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!((volume(&h, "Left") - 8000.0).abs() < 1e-6);
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
        open(&mut h);
        h.app.dialog.as_mut().unwrap().inputs.iter_mut().find(|i| i.label == "Target Bodies").unwrap().items.clear();
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        let feature = h.app.session.doc.find_feature("Depth").unwrap();
        let FeatureKind::Extrude { targets, .. } = &feature.kind else { panic!("extrude") };
        assert!(targets.is_empty(), "clearing the input must remove the stored targets");
        // All: Target Bodies alone say which bodies take part, so stored participants go too.
        assert!(feature.participants.is_empty(), "{:?}", feature.participants);
        assert!((volume(&h, "Left") - 7400.0).abs() < 1e-6);
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!((volume(&h, "Left") - 8000.0).abs() < 1e-6);
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
    }
}

#[test]
fn extrude_target_picks_survive_join_cut_switches_but_not_new_body() {
    for initial_operation in ["cut", "intersect"] {
        let (mut h, _) = overlapping_boxes_and_a_cut_profile();
        h.app
            .run(
                "solid.extrude",
                json!({"sketch":"CutProfile","operation":initial_operation,"direction":"negative","distance":"10 mm",
        "targets":["Right"],"name":"Depth"}),
            )
            .unwrap();
        open(&mut h);
        for (op, tip) in [(2, "dialog.targets_cut_tip"), (1, "dialog.targets_join_tip"), (2, "dialog.targets_cut_tip")] {
            let d = h.app.dialog.as_mut().unwrap();
            let crate::dialogs::Kind::Extrude { operation, .. } = &mut d.kind else { panic!("extrude") };
            *operation = op;
            h.frames(2);
            assert_eq!(target_bodies(&h), Some(vec!["Right".into()]));
            let input = h.app.dialog.as_ref().unwrap().inputs.iter().find(|i| i.label == "Target Bodies").unwrap();
            assert_eq!(input.tip, Some(tip));
        }
        let d = h.app.dialog.as_mut().unwrap();
        d.active = d.inputs.iter().position(|i| i.label == "Target Bodies").unwrap();
        let crate::dialogs::Kind::Extrude { operation, .. } = &mut d.kind else { panic!("extrude") };
        *operation = 0;
        h.frames(2);
        assert_eq!(target_bodies(&h), None);
        assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(commands[0].1["params"].get("targets").is_none(), "the discarded targets must not be applied while their input is hidden");
        let crate::dialogs::Kind::Extrude { operation, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("extrude") };
        *operation = 2;
        h.frames(2);
        assert_eq!(target_bodies(&h), Some(vec![]));
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert!((volume(&h, "Left") - 7400.0).abs() < 1e-6, "the discarded target must not return from the stored feature");
        assert!((volume(&h, "Right") - 7400.0).abs() < 1e-6);
    }
}

/// Extrude's Join shows Target Bodies, and joins the bodies picked there; the box starts with the
/// body its sketch is on, which it joins when nothing more is picked. Editing the extrude shows the stored bodies, and
/// another operation hides the input (#17657).
#[test]
fn extrude_join_joins_the_target_bodies_picked_in_the_dialog() {
    for picked in [vec![], vec!["Left", "Right"]] {
        let (mut h, sketch) = two_boxes_and_a_bridge();
        let state = crate::open_meshing::session_world(&h.app.session);
        assert_eq!(state.sketch(sketch).unwrap().profiles.len(), 1, "one rectangle, no projected outline");
        let index = 0;
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index }];
        h.app.start("solid.extrude");
        h.frames(4);
        {
            let d = h.app.dialog.as_mut().unwrap();
            let crate::dialogs::Kind::Extrude { operation, auto_op, distance, .. } = &mut d.kind else { panic!("extrude") };
            *operation = 1;
            *auto_op = false;
            *distance = "3 mm".into();
        }
        h.frames(2);
        assert_eq!(target_bodies(&h), Some(vec!["Left".to_string()]), "Join shows the body its sketch is on");
        assert_eq!(h.app.dialog.as_ref().unwrap().active, 0, "the profiles stay the active input");
        if !picked.is_empty() {
            let d = h.app.dialog.as_mut().unwrap();
            d.active = d.inputs.iter().position(|i| i.label == "Target Bodies").unwrap();
            // Left is in the box already: a pick of it would take it out.
            for name in picked.iter().filter(|n| **n != "Left") {
                d.pick(&h.app.session, solidcraft_engine::Sel::Body { name: (*name).into() });
            }
            h.frames(2);
            assert_eq!(target_bodies(&h), Some(picked.iter().map(|n| n.to_string()).collect()));
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        let FeatureKind::Extrude { targets, .. } = &h.app.session.doc.features.last().unwrap().kind else { panic!("extrude") };
        let targets: Vec<String> = targets.iter().map(|t| t.0.clone()).collect();
        let bodies = crate::open_meshing::session_world(&h.app.session).bodies.len();
        if picked.is_empty() {
            assert_eq!(targets, ["Left"], "none picked: the body the sketch is on");
            assert_eq!(bodies, 2, "Right stays apart");
        } else {
            assert_eq!(targets, picked, "the picked bodies");
            assert_eq!(bodies, 1, "the bridge joins both boxes");
        }
        // The editor shows the stored bodies; New Body hides them.
        let name = h.app.session.doc.features.last().unwrap().name.clone();
        h.step(&json!({"call":"ui.editFeature","params":{"feature":name}})).unwrap();
        h.frames(4);
        assert_eq!(target_bodies(&h), Some(targets.clone()));
        if let Some(crate::dialogs::Kind::Extrude { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *operation = 0;
        }
        h.frames(2);
        assert_eq!(target_bodies(&h), None, "New Body has no Target Bodies");
    }
}

/// A body picked into Target Bodies stops Extrude choosing its operation at once, in the pick:
/// on the web the check runs before the form is drawn again, and a New Body it chose would take
/// the row and the pick away (#17657).
#[test]
fn a_target_body_pick_stops_the_automatic_operation_at_once() {
    let (mut h, sketch) = two_boxes_and_a_bridge();
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames(4);
    assert!(
        matches!(h.app.dialog.as_ref().unwrap().kind, crate::dialogs::Kind::Extrude { operation: 1, auto_op: true, .. }),
        "a profile on a body's face: Extrude chooses Join"
    );
    let d = h.app.dialog.as_mut().unwrap();
    d.active = d.inputs.iter().position(|i| i.label == "Target Bodies").expect("Join shows Target Bodies");
    d.pick(&h.app.session, solidcraft_engine::Sel::Body { name: "Right".into() });
    assert!(matches!(d.kind, crate::dialogs::Kind::Extrude { auto_op: false, operation: 1, .. }), "{:?}", d.kind);
    h.frames(4);
    assert_eq!(target_bodies(&h), Some(vec!["Left".to_string(), "Right".to_string()]), "the pick stays, after the body the sketch is on");
}

/// Switching To Object off keeps From Object the active input when Target Bodies follows it
/// (#17657): the active input is the same one, not the input that moved into its place.
#[test]
fn removing_an_earlier_input_keeps_the_active_one() {
    use crate::selection::{BODIES, FACES, SelInput, VERTICES};
    let mut inputs = vec![
        SelInput::new("Profiles", FACES, true),
        SelInput::new("To Object", FACES | VERTICES, false),
        SelInput::new("From Object", FACES | VERTICES, false),
        SelInput::new("Target Bodies", BODIES, true),
    ];
    let mut active = 2;
    crate::dialogs::set_object_accepting(&mut inputs, &mut active, "To Object", FACES | VERTICES, false);
    assert_eq!(inputs[active].label, "From Object");
    // The active input itself going leaves the input after it active, as before.
    crate::dialogs::set_object_accepting(&mut inputs, &mut active, "From Object", FACES | VERTICES, false);
    assert_eq!(inputs[active].label, "Target Bodies");
}

/// #18668: the Extrude dialog has a Name row. Editing, it shows the feature's name and a changed
/// one renames it after the edit (a rename is a step of its own to undo); blank or unchanged
/// keeps the name.
#[test]
fn editing_an_extrude_can_rename_it_with_the_edit() {
    let mut h = make(json!({}));
    let undo = h.app.session.undo.len();
    open(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("name"), Some(&json!("Depth")), "the row shows the name it has");
    h.app.dialog.as_mut().unwrap().extra.insert("name".into(), json!("  Boss "));
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!(h.app.session.doc.find_feature("Boss").is_some() && h.app.session.doc.find_feature("Depth").is_none());
    assert_eq!(h.app.session.undo.len(), undo + 2, "the edit and the rename");
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.find_feature("Depth").is_some() && h.app.session.doc.find_feature("Boss").is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.undo.len(), undo);
    // Blank, or the name it has: nothing is renamed.
    for same in ["", "Depth"] {
        open(&mut h);
        h.app.dialog.as_mut().unwrap().extra.insert("name".into(), json!(same));
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        assert!(h.app.session.doc.find_feature("Depth").is_some(), "{same:?}");
    }
}

#[test]
fn a_new_extrude_starts_with_its_default_name_and_takes_another() {
    for (typed, want) in [(Some("Rim"), "Rim"), (Some("  "), "Extrude1"), (None, "Extrude1")] {
        let mut h = make(json!({}));
        h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
        let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        h.app.start("solid.extrude");
        h.frames(8);
        let d = h.app.dialog.as_mut().expect("the extrude dialog");
        assert_eq!(d.extra.get("name"), Some(&json!("Extrude1")), "the name it will get");
        if let Some(typed) = typed {
            d.extra.insert("name".into(), json!(typed));
        }
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert!(h.app.session.doc.find_feature(want).is_some(), "{typed:?} -> {want}");
    }
}

#[test]
fn a_name_another_feature_has_is_refused_and_leaves_the_design_alone() {
    let mut h = make(json!({}));
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":"3 mm","operation":"new","name":"Other","body_name":"Second"})).unwrap();
    h.frames(4);
    let undo = h.app.session.undo.len();
    open(&mut h);
    // A changed distance and a taken name together: the name is refused before anything runs, so
    // the distance is not applied either.
    h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"20 mm"})).unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("name".into(), json!("Other"));
    h.frames(2);
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    // The window stays open and says why; nothing was committed.
    assert!(h.app.dialog.is_some());
    let said = h.app.dialog.as_ref().and_then(|d| d.error.clone()).or(h.app.preview.error.clone());
    assert!(said.as_deref().is_some_and(|e| e.contains("another feature is called `Other`")), "{said:?}");
    assert_eq!(h.app.session.undo.len(), undo);
    assert!(h.app.session.doc.find_feature("Depth").is_some());
    assert_eq!(extent(&h).distance, "10 mm", "the edit did not half happen");
}

#[test]
fn a_default_name_nobody_touched_is_left_to_the_engine() {
    // The window suggested Extrude1; another feature took it before OK. The untouched suggestion is
    // not sent, so the engine names the new one Extrude2 instead of failing on a duplicate.
    let mut h = make(json!({}));
    h.app.run("timeline.delete", json!({"feature":"Depth"})).unwrap();
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames(8);
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("name"), Some(&json!("Extrude1")));
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":"2 mm","operation":"new","name":"Extrude1","body_name":"Taken"})).unwrap();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!(h.app.session.doc.find_feature("Extrude2").is_some());
}

#[test]
fn editing_symmetric_extrude_toggles_symmetric_offset() {
    let mut h = make(json!({"direction": "symmetric", "start_offset": "4 mm"}));
    assert!(!extent(&h).symmetric_offset);
    open(&mut h);
    h.frames(2);
    assert!(crate::scenario::handle_at("dialog:Symmetric Offset").is_some());
    h.step(&json!({"click":{"handle":"dialog:Symmetric Offset"}})).unwrap();
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(extent(&h).symmetric_offset);
}

/// Clearing a moved command window must leave both real Extrude arrow grips accessible,
/// including the primary arrow that is drawn after Distance 2's floating box.
#[test]
fn floating_extrude_fields_clear_both_arrow_grips_beside_the_window() {
    for secondary in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.call("ui.prefs", json!({"language":"en","look_at_anim":false}));
        let mut h = make_in(h, json!({"distance":"2 mm","distance2":"1 mm"}));
        h.call("ui.view", json!({"view":"iso"}));
        h.call("ui.view", json!({"view":"fit"}));
        open(&mut h);
        h.app.cam = h.app.cam.looking_from(cad_values::Vec3::new(1.0, -1.0, 0.8));
        h.app.cam.target += cad_values::Vec3::new(3.0, -2.0, 0.0);
        h.frames(4);
        let name = if secondary { "arrow2" } else { "arrow" };
        let tip = crate::scenario::handle_at(name).expect("the drawn Extrude arrow");
        let window = h.app.viewport.dialog_rect.unwrap();
        let title = crate::scenario::handle_at("dialog:title").unwrap();
        let delta = egui::vec2(tip.x + 30.0 - window.left(), tip.y - 80.0 - window.top());
        h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
        h.frames(24);
        let tip = crate::scenario::handle_at(name).unwrap();
        let window = h.app.viewport.dialog_rect.unwrap();
        assert!((window.left() - tip.x - 30.0).abs() < 3.0 && window.y_range().contains(tip.y), "window beside {name}: {window:?}, {tip:?}");
        let fields: Vec<_> = ["sc_canvas_area", "sc_canvas_area2"]
            .into_iter()
            .map(|id| h.ctx.memory(|m| m.area_rect(egui::Id::unique(id))).expect("each actual floating box"))
            .collect();
        let grabs: Vec<_> = ["arrow", "arrow2"]
            .into_iter()
            .map(|id| egui::Rect::from_center_size(crate::scenario::handle_at(id).unwrap(), egui::vec2(20.0, 20.0)))
            .collect();
        let design = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let (base, dir) = crate::canvas::anchor(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let to = base + dir.unwrap() * if secondary { -6.0 } else { 6.0 };
        h.step(&json!({"drag":[{"handle":name},{"world":[to.x,to.y,to.z]}],"ctrl":true})).unwrap();
        h.frames(4);
        for field in fields {
            for grab in &grabs {
                assert!(!field.intersects(*grab), "{name}: floating field {field:?} covers real arrow grip {grab:?}");
            }
        }
        let Some(crate::dialogs::Kind::Extrude { distance, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("Extrude") };
        let eval = |text: &str| h.app.session.doc.eval(text, solidcraft_engine::doc::expr::Kind::Length).unwrap();
        let (first, second) = (eval(distance), eval(distance2));
        let (changed, kept, original) = if secondary { (second, first, 2.0) } else { (first, second, 1.0) };
        assert!((changed - 6.0).abs() < 0.3, "{name}: Distance={first}, Distance2={second}");
        assert!((kept - original).abs() < 1e-9, "the other distance stays unchanged");
        assert_eq!(h.app.session.doc.to_json(), design, "a preview drag does not commit the feature");
        assert_eq!(h.app.session.undo.len(), undo);
    }
}

/// Deferring Distance 2's box until the arrows are known keeps its own text and keyboard target.
#[test]
fn floating_extrude_second_field_types_into_its_own_distance() {
    let mut h = make(json!({"distance":"5 mm","distance2":"3 mm"}));
    open(&mut h);
    let field = h.ctx.read_response(egui::Id::unique("sc_canvas_value2")).expect("Distance 2's actual input").rect;
    h.step(&json!({"click":[field.center().x,field.center().y]})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"7 mm"})).unwrap();
    h.frames(3);
    let Some(crate::dialogs::Kind::Extrude { distance, distance2, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("Extrude") };
    assert_eq!((distance.as_str(), distance2.as_str()), ("5 mm", "7 mm"));
}

#[test]
fn extrude_body_name_row_shows_for_new_body_and_a_typed_name_is_sent() {
    use crate::dialogs::{Kind, apply_commands};
    let shows = |h: &Harness| {
        let label = tr!("ui.body_name");
        h.output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, n)| n.role() == egui::accesskit::Role::TextInput && n.label() == Some(label) && !n.is_disabled())
    };
    let sent = |h: &Harness| {
        // A refusal (a Cut with nothing to cut) sends nothing, so no name either.
        let (cmd, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).ok()?.into_iter().next()?;
        // An edit is a `timeline.redefine` with the feature's parameters under `params`.
        let params = if cmd == "timeline.redefine" { params.get("params")?.clone() } else { params };
        params.get("body_name").and_then(Value::as_str).map(str::to_string)
    };
    let mut h = make(json!({}));
    // Editing shows the name the body has, and keeps it.
    open(&mut h);
    assert!(shows(&h));
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("body_name"), Some(&json!("Main")));
    // An unchanged name is not sent, so the feature keeps its own (#29701).
    assert_eq!(sent(&h), None);
    h.step(&json!({"widget": "OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
    assert!(h.app.session.world_state().unwrap().body("Main").is_some());
    open(&mut h);
    // Join and Cut hide the row and send no name.
    for operation in [1, 2] {
        if let Some(Kind::Extrude { operation: op, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            *op = operation;
        }
        h.frames(2);
        assert!(!shows(&h), "operation {operation}");
        assert_eq!(sent(&h), None, "operation {operation}");
    }
    // A cleared name sends none, as before; a typed one is sent trimmed.
    if let Some(Kind::Extrude { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 0;
    }
    let dialog = h.app.dialog.as_mut().unwrap();
    dialog.extra.insert("body_name".into(), json!(""));
    assert_eq!(sent(&h), None);
    h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!(" Slab "));
    h.frames(2);
    assert!(shows(&h));
    assert_eq!(sent(&h).as_deref(), Some("Slab"));
}

/// #29393: a Cut's window offers Keep Removed Material; ticked, Body Name names the kept body,
/// and OK keeps the material the cut takes as that body. The 10 mm square, 10 deep, takes
/// 5 × 5 × 10 = 250 mm³ off the corner of a block at (5, 5). Join sends neither, and the window
/// reopens with the box ticked.
#[test]
fn extrude_cut_keeps_the_removed_material_as_the_body_named_in_body_name() {
    use crate::dialogs::{Kind, apply_commands};
    let checkbox = |h: &Harness| {
        let label = tr!("ui.cut_keep_removed");
        h.output.accesskit_update.as_ref().unwrap().nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some(label))
    };
    let sent = |h: &Harness| {
        let (cmd, params) = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).ok().and_then(|cmds| cmds.into_iter().next()).unwrap();
        let params = if cmd == "timeline.redefine" { params["params"].clone() } else { params };
        (params.get("keep_removed").cloned(), params.get("body_name").and_then(Value::as_str).map(str::to_string))
    };
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"corner": [5, 5, 0], "length": 20, "width": 20, "height": 10, "body_name": "Block"})).unwrap();
    let mut h = make_in(h, json!({"operation": "cut", "targets": ["Block"]}));
    open(&mut h);
    assert!(checkbox(&h));
    assert_eq!(sent(&h), (None, None));
    h.step(&json!({"widget": tr!("ui.cut_keep_removed")})).unwrap();
    h.app.dialog.as_mut().unwrap().extra.insert("body_name".into(), json!("Slug"));
    h.frames(2);
    assert_eq!(sent(&h), (Some(json!(true)), Some("Slug".into())));
    // Join neither keeps what it removes nor names a body.
    if let Some(Kind::Extrude { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 1;
    }
    h.frames(2);
    assert!(!checkbox(&h));
    assert_eq!(sent(&h), (None, None));
    if let Some(Kind::Extrude { operation, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *operation = 2;
    }
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    let state = h.app.session.model.state();
    let names: Vec<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["Block", "Slug"]);
    let volume = |name: &str| state.body(name).unwrap().measure().unwrap().volume;
    assert!((volume("Slug") - 250.0).abs() < 1e-6 && (volume("Block") - 3_750.0).abs() < 1e-6, "{} {}", volume("Slug"), volume("Block"));
    assert!(h.app.session.doc.find_feature("Depth").unwrap().keep_removed);
    open(&mut h);
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("keep_removed"), Some(&json!(true)));
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("body_name"), Some(&json!("Slug")));
}

/// An extrude to a construction plane or point reopens with that reference as its To Object, and
/// OK keeps it: the extrude still follows the plane when it moves (#8527).
#[test]
fn edited_extrude_to_a_reference_shows_it_and_keeps_it() {
    for to in [json!({"plane":"Ceiling"}), json!({"construct_point":"Tip"})] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name":"H","expression":"25 mm"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":"H","name":"Ceiling"})).unwrap();
        h.app.run("construct.point.vertex", json!({"point":{"point":[5,5,25]},"name":"Tip"})).unwrap();
        // Both are saved by their feature id, so they show with it (#28953).
        let id = |name: &str| h.app.session.doc.find_feature(name).unwrap().id;
        let shown = if to.get("plane").is_some() {
            solidcraft_engine::Sel::Plane { name: "Ceiling".into(), feature: Some(id("Ceiling")) }
        } else {
            solidcraft_engine::Sel::ConstructionPoint { name: "Tip".into(), feature: Some(id("Tip")) }
        };
        let mut h = make_in(h, json!({"to": to}));
        let stored = extent(&h).to_ref;
        assert!(stored.is_some());
        open(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        let picked = d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()).cloned();
        assert_eq!(picked, Some(shown), "{to}");
        h.step(&json!({"widget":"OK"})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        assert_eq!(extent(&h).to_ref, stored, "{to}");
    }
    // Moved by its parameter after the edit, the plane still ends the extrude: 10 x 10 x 40 mm.
    let mut h = crate::scenario::Harness::new();
    h.app.run("parameters.add", json!({"name":"H","expression":"25 mm"})).unwrap();
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":"H","name":"Ceiling"})).unwrap();
    let mut h = make_in(h, json!({"to":{"plane":"Ceiling"}}));
    open(&mut h);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(2);
    h.app.run("parameters.change", json!({"name":"H","expression":"40 mm"})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let volume = solidcraft_engine::doc::kernel::measure(&state.body("Main").unwrap().body).unwrap().volume;
    assert!((volume - 4000.0).abs() < 1e-6, "{volume}");
}

/// The window's arrow runs from a From plane or point to a To plane or point the extrude
/// follows (#8527): it starts at the From one's height, 5 mm, and reaches the To one's, 25 mm.
#[test]
fn the_arrow_runs_between_from_and_to_references() {
    use solidcraft_engine::geom::PlaneGeom as _;
    for (from, to) in [(json!({"plane":"Floor"}), json!({"plane":"Ceiling"})), (json!({"construct_point":"Low"}), json!({"construct_point":"High"}))]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":5,"name":"Floor"})).unwrap();
        h.app.run("construct.plane.offset", json!({"base":"XY","offset":25,"name":"Ceiling"})).unwrap();
        h.app.run("construct.point.vertex", json!({"point":{"point":[5,5,5]},"name":"Low"})).unwrap();
        h.app.run("construct.point.vertex", json!({"point":{"point":[5,5,25]},"name":"High"})).unwrap();
        let mut h = make_in(h, json!({"from": from, "to": to}));
        open(&mut h);
        let d = h.app.dialog.as_ref().unwrap();
        let (base, dir) = crate::canvas::anchor(&h.app, d).unwrap();
        assert!((base.z - 5.0).abs() < 1e-6, "{from}: the arrow starts at z {}", base.z);
        let plane = cad_values::Plane::from_normal(base, dir.unwrap()).unwrap();
        let span = crate::canvas::reference_height(&h.app, d, solidcraft_engine::doc::ObjectEnd::To, &plane, base).unwrap();
        assert!((span - 20.0).abs() < 1e-6, "{to}: the arrow reaches {span} past its start");
    }
}

/// A new Extrude with a box made before it: a sketch's square, its profile picked, the dialog open.
fn new_extrude_over_a_box() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":2,"width":2,"height":2})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
    h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
    h.app.start("solid.extrude");
    h.frames(8);
    h
}

fn taper(h: &Harness) -> Option<String> {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Extrude { taper, .. }) => Some(taper.clone()),
        _ => None,
    }
}

fn drag_taper(h: &mut Harness) {
    let at = crate::scenario::handle_at("taper").unwrap();
    h.step(&json!({"drag":[[at.x, at.y],[at.x + 60.0, at.y]], "steps": 6})).unwrap();
    h.frames(2);
}

fn key(h: &mut Harness, key: &str) {
    h.step(&json!({"key": key, "cmd": true})).unwrap();
    h.frames(4);
}

// Ctrl+Z after dragging Extrude's taper handle undid the design under the open dialog and left
// the angle (#22838). It takes back the drag first, with the keyboard in the dialog's value box
// or nowhere; Ctrl+Y drags it again; with no drag left, Ctrl+Z undoes the design as before.
#[test]
fn undo_takes_back_a_dialogs_handle_drag_before_the_design() {
    for keyboard_free in [false, true] {
        let mut h = new_extrude_over_a_box();
        let depth = h.app.session.undo.len();
        assert_eq!(taper(&h).as_deref(), Some("0°"));
        drag_taper(&mut h);
        let dragged = taper(&h).unwrap();
        assert!(dragged.ends_with('°'));
        assert_ne!(dragged, "0°", "the drag tilts the walls");
        if keyboard_free {
            h.ctx.memory_mut(|m| m.stop_text_input());
            h.frames(1);
        } else {
            assert!(h.ctx.memory(|m| m.focused()).is_some(), "the value box has the keyboard back");
        }
        key(&mut h, "Z");
        assert_eq!(taper(&h).as_deref(), Some("0°"), "keyboard free: {keyboard_free}");
        assert_eq!(h.app.session.undo.len(), depth, "the design is left as it was");
        key(&mut h, "Y");
        assert_eq!(taper(&h), Some(dragged.clone()), "Redo drags it again");
        assert_eq!(h.app.session.redo.len(), 0);
        key(&mut h, "Z");
        assert_eq!(taper(&h).as_deref(), Some("0°"));
        if keyboard_free {
            key(&mut h, "Z");
            assert_eq!(h.app.session.undo.len(), depth - 1, "no drag left: the design's Undo, as before");
        }
    }
}

// A value typed after the drag is not thrown away by Undo: the drags are forgotten instead.
// After the taper handle's drag the view's box holds Taper Angle (#31135), so the value typed
// there is the taper.
#[test]
fn undo_leaves_a_handle_drag_once_a_value_is_typed_after_it() {
    let mut h = new_extrude_over_a_box();
    let Some(crate::dialogs::Kind::Extrude { distance: before, .. }) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("extrude") };
    drag_taper(&mut h);
    assert_ne!(taper(&h).as_deref(), Some("0 deg"), "the drag tilts the walls");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"7 deg"})).unwrap();
    h.frames(2);
    h.ctx.memory_mut(|m| m.stop_text_input());
    h.frames(1);
    let depth = h.app.session.undo.len();
    key(&mut h, "Z");
    assert_eq!(taper(&h).as_deref(), Some("7 deg"), "the typed angle stays");
    let Some(crate::dialogs::Kind::Extrude { distance, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("extrude") };
    assert_eq!(*distance, before, "the distance is left as it was");
    assert_eq!(h.app.session.undo.len(), depth - 1, "the key works as before");
}

// Undo moved to another key takes back the drag too (#22838 review).
#[test]
fn undo_on_another_key_takes_back_a_handle_drag() {
    let mut h = new_extrude_over_a_box();
    crate::keymap::bind(&mut h.app, "edit.undo", "Ctrl+U", true).unwrap();
    let depth = h.app.session.undo.len();
    drag_taper(&mut h);
    assert_ne!(taper(&h).as_deref(), Some("0°"));
    key(&mut h, "U");
    assert_eq!(taper(&h).as_deref(), Some("0°"));
    assert_eq!(h.app.session.undo.len(), depth);
}

/// #16088: other feature edit dialogs can rename their feature without
/// passing a UI-only field to its geometry command.
#[test]
fn editing_a_revolve_can_rename_it_with_the_edit() {
    let mut h = Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[2,0],"p1":[4,3]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.revolve", json!({"sketch":"Base","axis":"Y","angle":"360 deg","name":"Turned"})).unwrap();
    let id = feature_id(&h, "Turned");
    h.app.edit_feature(id);
    h.frames(3);
    assert!(crate::scenario::handle_at("dialog:Name").is_some());
    let d = h.app.dialog.as_mut().unwrap();
    assert_eq!(d.extra.get("feature_edit_name"), Some(&json!("Turned")));
    d.extra.insert("feature_edit_name".into(), json!("Base"));
    assert!(crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err().contains("another feature"));
    h.app.dialog.as_mut().unwrap().extra.insert("feature_edit_name".into(), json!("  Collar "));
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(cmds.last().unwrap().0, "timeline.rename");
    assert_eq!(cmds.last().unwrap().1["name"], "Collar");
    assert!(cmds[0].1["params"].get("feature_edit_name").is_none());
    h.frames(3);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!(h.app.session.doc.find_feature("Collar").is_some());
    assert!(h.app.session.doc.find_feature("Turned").is_none());
}

/// #18668: a feature can be named in its window as it is made, not only by Extrude.
#[test]
fn other_feature_windows_take_a_name_as_the_feature_is_made() {
    let top = json!({"faces": [[20, 15, 20]]});
    let edge = json!({"edges": [[20, 0, 20]]});
    let body = json!({"bodies": ["Body1"]});
    for (command, pick) in
        [("solid.fillet", &edge), ("solid.chamfer", &edge), ("solid.shell", &top), ("solid.offset_face", &top), ("solid.mirror", &body)]
    {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.app.run("select.set", pick.clone()).unwrap();
        // Fillet and chamfer pick an edge of the box: the one along the front of its top.
        if command == "solid.fillet" || command == "solid.chamfer" {
            h.frames(2);
            let sel = crate::dialogs::edge_sel_on(&h.app.session, Some("Body1"), [20.0, 0.0, 20.0].into());
            h.app.session.selection = vec![sel.expect("an edge there")];
        }
        // The face tools take the top of the box.
        if matches!(command, "solid.shell" | "solid.offset_face") {
            h.frames(2);
            let sel = crate::dialogs::face_sel(&h.app.session, [20.0, 15.0, 20.0].into());
            h.app.session.selection = vec![sel.expect("the top face")];
        }
        h.app.start(command);
        h.frames(8);
        let d = h.app.dialog.as_mut().unwrap_or_else(|| panic!("{command}: a window"));
        if command == "solid.mirror" {
            d.inputs[0].items = vec![solidcraft_engine::Sel::Body { name: "Body1".into() }];
            d.inputs[1].items = vec![solidcraft_engine::Sel::Plane { name: "YZ".into(), feature: None }];
        }
        d.extra.insert("feature_edit_name".into(), json!("  Mine "));
        if command == "solid.mirror" {
            // The box touches YZ. An early OK would show Join and keep the window open (#34433).
            h.frames_after_preview(6);
            let preview = &h.app.preview;
            assert!(!preview.busy, "Mirror preview still running");
            assert!(preview.error.is_none(), "Mirror preview: {:?}", preview.error);
            let (key, meets) = preview.mirror_meets.expect("Mirror preview checked contact");
            assert!(meets, "the copy touches the box");
            assert_eq!(preview.mirror_decided, Some(key));
            assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("combine"), Some(&json!(true)), "Mirror shows Join");
        } else {
            h.frames(2);
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(
            h.app.dialog.is_none(),
            "{command}: {:?}",
            h.app.dialog.as_ref().map(|d| (
                d.error.clone(),
                d.inputs.iter().map(|i| i.items.clone()).collect::<Vec<_>>(),
                crate::dialogs::apply_commands(&h.app, d),
                h.app.preview.error.clone()
            ))
        );
        assert_eq!(h.app.session.doc.features.last().map(|f| f.name.as_str()), Some("Mine"), "{command}");
    }
}

/// #32836: the construction plane, axis and point windows have the Name row too, and what they
/// make takes the name typed there.
#[test]
fn construction_windows_take_a_name_as_the_plane_is_made() {
    let plane = |name: &str| solidcraft_engine::Sel::Plane { name: name.into(), feature: None };
    for (command, picks) in [("construct.plane.offset", vec![plane("XY")]), ("construct.plane.midplane", vec![plane("XY"), plane("Upper")])] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 30, "name": "Upper"})).unwrap();
        h.app.start(command);
        h.frames(8);
        assert!(crate::scenario::handle_at("dialog:Name").is_some(), "{command}: a Name row");
        let d = h.app.dialog.as_mut().unwrap_or_else(|| panic!("{command}: a window"));
        for (input, pick) in d.inputs.iter_mut().zip(picks) {
            input.items = vec![pick];
        }
        d.extra.insert("feature_edit_name".into(), json!("  Datum A "));
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(
            h.app.dialog.is_none(),
            "{command}: {:?}",
            h.app.dialog.as_ref().map(|d| (d.error.clone(), crate::dialogs::apply_commands(&h.app, d)))
        );
        assert_eq!(h.app.session.doc.features.last().map(|f| f.name.as_str()), Some("Datum A"), "{command}");
    }
    // Left blank, the plane is named as the command always has.
    let mut h = crate::scenario::Harness::new();
    h.app.start("construct.plane.offset");
    h.frames(8);
    h.app.dialog.as_mut().unwrap().inputs[0].items = vec![plane("XY")];
    h.frames(2);
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(h.app.session.doc.features.last().is_some_and(|f| !f.name.trim().is_empty() && f.name != "Datum A"));
    // The axis and point windows show the row as well.
    for command in ["construct.axis.two_points", "construct.point.vertex"] {
        let mut h = crate::scenario::Harness::new();
        h.app.start(command);
        h.frames(8);
        assert!(h.app.dialog.is_some() && crate::scenario::handle_at("dialog:Name").is_some(), "{command}: a Name row");
    }
}

/// #18668: a name another feature has is refused as the feature is made, and nothing is made.
#[test]
fn a_taken_name_is_refused_for_a_new_shell() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    // Names that differ only in case are the same name.
    let taken = h.app.session.doc.features[0].name.to_lowercase();
    h.app.start("solid.shell");
    h.frames(4);
    let d = h.app.dialog.as_mut().expect("the shell window");
    d.extra.insert("feature_edit_name".into(), json!(taken));
    let said = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(said.starts_with("another feature is called"), "{said}");
    assert_eq!(h.app.session.doc.features.len(), 1);
}

/// #18668: a fillet on two bodies makes two features; the first takes the name, and Apply does not
/// keep it for the next one.
#[test]
fn a_named_fillet_on_two_bodies_is_made_and_apply_clears_the_name() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "at": [100, 0, 0], "operation": "new"})).unwrap();
    h.frames(2);
    h.app.session.selection = [("Body1", 20.0), ("Body2", 120.0)]
        .map(|(body, x)| crate::dialogs::edge_sel_on(&h.app.session, Some(body), [x, 0.0, 20.0].into()).expect("an edge there"))
        .to_vec();
    h.app.start("solid.fillet");
    h.frames(8);
    h.app.dialog.as_mut().expect("the fillet window").extra.insert("feature_edit_name".into(), json!("Soft"));
    h.frames(2);
    h.step(&json!({"widget":"Apply"})).unwrap();
    h.settle();
    let d = h.app.dialog.as_ref().expect("Apply keeps the window");
    assert_eq!(d.error, None);
    assert_eq!(d.extra.get("feature_edit_name").and_then(|v| v.as_str()).unwrap_or_default(), "");
    let names: Vec<&str> = h.app.session.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names.len(), 4, "{names:?}");
    assert_eq!(names.iter().filter(|n| **n == "Soft").count(), 1, "{names:?}");
}

/// #18668: editing, a name another feature has in a different case is refused too.
#[test]
fn editing_refuses_a_name_that_differs_from_another_only_in_case() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
    let taken = h.app.session.doc.features[0].name.to_lowercase();
    let id = h.app.session.doc.features[1].id;
    h.app.edit_feature(id);
    h.frames(4);
    h.app.dialog.as_mut().expect("the box window").extra.insert("feature_edit_name".into(), json!(taken));
    let said = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap_err();
    assert!(said.starts_with("another feature is called"), "{said}");
}

fn choose_operation(h: &mut Harness, chosen: usize) {
    let Some(crate::dialogs::Kind::Extrude { operation, auto_op, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("Extrude") };
    *operation = chosen;
    *auto_op = false;
    h.app.dialog.as_mut().unwrap().op_auto.manual = true;
    h.frames(4);
}

fn operation_shown(h: &Harness) -> usize {
    let Some(crate::dialogs::Kind::Extrude { operation, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("Extrude") };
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
fn a_new_extrude_offers_new_component_and_names_it() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    let mut h = new_extrude_over_a_box();
    assert!(!shows_component_name(&h));
    choose_operation(&mut h, NEW_COMPONENT);
    assert!(shows_component_name(&h));
    h.app.dialog.as_mut().unwrap().extra.insert("component_name".into(), json!(" Bracket "));
    h.frames(2);
    let components = h.app.session.doc.components.len();
    let undo = h.app.session.undo.len();
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.components.len(), components + 1);
    let component = h.app.session.doc.find_component("Bracket").unwrap();
    let extrude = h.app.session.doc.features.last().unwrap();
    assert_eq!(extrude.component, component);
    assert_eq!(h.app.session.active_component, 0);
    assert_eq!(h.app.session.undo.len(), undo + 1);
}

#[test]
fn editing_an_extrude_moves_it_into_a_new_component_and_back() {
    use crate::dialogs_new_component::NEW_COMPONENT;
    let mut h = make(json!({}));
    open(&mut h);
    assert_eq!(operation_shown(&h), 0);
    choose_operation(&mut h, NEW_COMPONENT);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    let component = component_of(&h, "Main");
    assert_ne!(component, 0);

    // Edited again, the window opens on New Component with the component's name.
    open(&mut h);
    assert_eq!(operation_shown(&h), NEW_COMPONENT);
    let name = h.app.session.doc.components.iter().find(|c| c.id == component).unwrap().name.clone();
    assert_eq!(h.app.dialog.as_ref().unwrap().extra.get("component_name").and_then(Value::as_str), Some(name.as_str()));
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert_eq!(component_of(&h, "Main"), component, "OK without a change keeps the component");

    open(&mut h);
    choose_operation(&mut h, 0);
    assert!(!shows_component_name(&h));
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert!(h.app.dialog.is_none());
    assert_eq!(component_of(&h, "Main"), 0);
    assert!(!h.app.session.doc.components.iter().any(|c| c.id == component));
}

/// The end of another sketch's line picked as To Object stays that sketch's point (#29553):
/// 0.59.0 sent the place it snapped to, so the extrude kept that height when a dimension moved
/// the point. The extrude here was saved that way, to (30, 0, 25). Reopened, the side sketch's
/// line is hovered, which wakes its ends, and its top end is clicked into To Object: the command
/// gets `{sketch, point}`, and the extrude follows the point to 40 mm. It reopens with the point.
#[test]
fn a_picked_sketch_point_to_object_follows_the_point() {
    use cad_values::Vec3;
    use solidcraft_engine::Sel;
    use solidcraft_engine::doc::construct::GeoRef;
    use solidcraft_engine::geom::Vec3Geom as _;
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    h.app.run("parameters.add", json!({"name":"H","expression":"25 mm"})).unwrap();
    // On XZ the sketch's y runs down the world's Z: the line stands from z 5 to z 25 at x 30.
    let side = h.app.run("sketch.create", json!({"plane":"XZ","name":"Side"})).unwrap()["sketch"].as_u64().unwrap();
    // A loose point drawn first where the line's top end is: the pick is the line's end, not it.
    let loose = h.app.run("sketch.point", json!({"point":[30,-25]})).unwrap()["point"].as_str().unwrap().to_string();
    h.app.run("sketch.line", json!({"points":[[30,-5],[30,-25]],"ids":["post"],"infer":false,"connect":false})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["origin","post.end"],"type":"horizontal","value":"30"})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["origin","post.end"],"type":"vertical","value":"H"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let state = crate::open_meshing::session_world(&h.app.session);
    let top = solidcraft_engine::doc::construct::sketch_point_position(&state, side, "post.end").unwrap();
    assert!(top.dist(Vec3::new(30.0, 0.0, 25.0)) < 1e-6, "{top:?}");
    let mut h = make_in(h, json!({"to":[30, 0, 25]}));
    assert_eq!(extent(&h).to_ref, None, "saved as the place");
    open(&mut h);
    let to = h.app.dialog.as_ref().unwrap().inputs.iter().position(|i| i.label == "To Object").expect("the To Object input");
    h.app.dialog.as_mut().unwrap().active = to;
    h.call("ui.view", json!({"view":"home"}));
    h.settle();
    h.app.cam.target = Vec3::new(15.0, 0.0, 12.0);
    h.app.cam.distance = 160.0;
    h.frames(4);
    // Over the line, then onto its top end, which the line woke.
    h.step(&json!({"move":{"world":[30, 0, 15]}})).unwrap();
    h.step(&json!({"move":{"world":[30, 0, 25]}})).unwrap();
    h.frames(2);
    // Only hovered, not picked: the saved place stays a place.
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["to"], json!([30.0, 0.0, 25.0]), "{commands:?}");
    let d = h.app.dialog.as_mut().unwrap();
    d.inputs[to].items.clear();
    d.active = to;
    h.step(&json!({"click":{"world":[30, 0, 25]}})).unwrap();
    h.frames(2);
    let d = h.app.dialog.as_ref().unwrap();
    // The reopened extrude is redefined with its parameters.
    let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["params"]["to"], json!({"sketch": side, "point": "post.end"}), "{commands:?}");
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
    assert_eq!(extent(&h).to_ref.map(|r| r.0), Some(GeoRef::SketchPoint { sketch: side, point: "post.end".into() }));
    h.app.run("parameters.change", json!({"name":"H","expression":"40 mm"})).unwrap();
    h.frames(2);
    let state = crate::open_meshing::session_world(&h.app.session);
    let volume = solidcraft_engine::doc::kernel::measure(&state.body("Main").unwrap().body).unwrap().volume;
    assert!((volume - 4000.0).abs() < 1e-6, "10 x 10 x 40 mm: {volume}");
    let left = solidcraft_engine::doc::construct::sketch_point_position(&state, side, &loose).unwrap();
    assert!(left.dist(Vec3::new(30.0, 0.0, 25.0)) < 1e-6, "the loose point stays: {left:?}");
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    let picked = d.inputs.iter().find(|i| i.label == "To Object").and_then(|i| i.items.first()).cloned();
    assert_eq!(picked, Some(Sel::ExternalSketchPoint { sketch: side, id: "post.end".into() }));
    // OK on the reopened extrude sends the point again, not where it is now.
    let commands = crate::dialogs::apply_commands(&h.app, d).unwrap();
    assert_eq!(commands[0].1["params"]["to"], json!({"sketch": side, "point": "post.end"}), "{commands:?}");
    // Two Sides: the second side's To Object takes the line's other end as its point too.
    let d = h.app.dialog.as_mut().unwrap();
    if let crate::dialogs::Kind::Extrude { direction, .. } = &mut d.kind {
        *direction = crate::dialogs::TWO_SIDES;
    }
    crate::dialogs::set_object(&mut d.inputs, &mut d.active, crate::dialogs::TO_OBJECT2, true);
    h.frames(2);
    h.step(&json!({"move":{"world":[30, 0, 20]}})).unwrap();
    h.step(&json!({"move":{"world":[30, 0, 5]}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"world":[30, 0, 5]}})).unwrap();
    h.frames(2);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["to2"], json!({"sketch": side, "point": "post.start"}), "{commands:?}");
}

/// An extrude To Next opens with To Next chosen and keeps it on OK; choosing Distance takes it off.
#[test]
fn extent_type_to_next_is_kept_on_an_edit() {
    let mut h = Harness::new();
    h.app.run("solid.box", json!({"length":20,"width":20,"height":2,"corner":[-5,-5,20],"body_name":"Lid"})).unwrap();
    let mut h = make_in(h, json!({"to_next":true}));
    assert!(extent(&h).to_next);
    open(&mut h);
    let d = h.app.dialog.as_ref().unwrap();
    assert_eq!(d.extra.get("to_next"), Some(&json!(true)));
    let (_, p) = crate::dialogs::apply_commands(&h.app, d).unwrap().remove(0);
    assert_eq!(p["params"].get("to_next"), Some(&json!(true)), "{p}");
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    assert!(extent(&h).to_next, "OK keeps To Next");
}

/// The texts in the value box in the view, left to right: its label, then its value.
fn view_box_texts(h: &Harness) -> Vec<String> {
    fn walk(shape: &egui::Shape, area: egui::Rect, out: &mut Vec<(f32, String)>) {
        match shape {
            egui::Shape::Text(t) if area.contains(t.pos) && !t.galley.job.text.trim().is_empty() => {
                out.push((t.pos.x, t.galley.job.text.trim().to_string()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, area, out)),
            _ => {}
        }
    }
    let area = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_canvas_area"))).expect("the value box in the view");
    let mut texts = Vec::new();
    h.shapes.iter().for_each(|s| walk(&s.shape, area, &mut texts));
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts.into_iter().map(|(_, text)| text).collect()
}

/// #31135: grabbing the taper handle puts Taper Angle in the view's box, where it can be typed;
/// grabbing the distance arrow brings Distance back, and the angle typed stays.
#[test]
fn the_view_box_follows_the_taper_handle_and_back_to_the_arrow() {
    let mut h = new_extrude_over_a_box();
    let texts = view_box_texts(&h);
    assert!(texts.iter().any(|t| t == "Distance") && !texts.iter().any(|t| t == "Taper angle"), "{texts:?}");
    drag_taper(&mut h);
    let dragged = taper(&h).unwrap();
    assert_ne!(dragged, "0 deg", "the drag tilts the walls");
    let texts = view_box_texts(&h);
    assert!(texts.iter().any(|t| t == "Taper angle") && texts.contains(&dragged), "the box shows the taper: {texts:?}");
    // Typed into the box, the angle goes to the window's Taper Angle.
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the box has the keyboard");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "3 deg"})).unwrap();
    h.frames(3);
    assert_eq!(taper(&h).as_deref(), Some("3 deg"), "the typed angle is the taper");
    let distance = |h: &Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Extrude { distance, .. }) => distance.clone(),
        _ => String::new(),
    };
    let before = distance(&h);
    // The distance arrow grabbed: the box is Distance's again.
    let at = crate::scenario::handle_at("arrow").unwrap();
    h.step(&json!({"drag":[[at.x, at.y],[at.x, at.y - 40.0]], "steps": 6})).unwrap();
    h.frames(3);
    assert_ne!(distance(&h), before, "the arrow drag changes the distance");
    let texts = view_box_texts(&h);
    assert!(texts.iter().any(|t| t == "Distance") && !texts.iter().any(|t| t == "Taper angle"), "{texts:?}");
    assert_eq!(taper(&h).as_deref(), Some("3 deg"), "the angle typed stays");
}

#[test]
fn rib_depth_handle_preserves_width_sketch_and_cancel() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"corner":[0,0,0],"length":40,"width":20,"height":3,"body_name":"Base"})).unwrap();
        // Both midpoint rays hit, but only the plate below supports the entire path.
        h.app.run("solid.box", json!({"corner":[19,8,18],"length":2,"width":4,"height":2,"body_name":"Top"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","offset":15,"name":"Route"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[5,10],[35,10]],"ids":["line"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(4);
        let before = h.app.session.doc.to_json();
        let sketch = h.app.session.doc.features.last().unwrap().id;
        for cancel in [true, false] {
            h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: "line".into(), sketch: Some(sketch) }];
            h.app.start(command);
            let crate::dialogs::Kind::Rib { direction, depth, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("{command}") };
            *direction = 1;
            *depth = "8 mm".into();
            h.frames(6);
            assert!(crate::scenario::handle_at("thickness").is_some());
            h.step(&json!({"drag":[{"handle":"depth"},{"world":[20,10,3]}]})).unwrap();
            let d = h.app.dialog.as_ref().unwrap();
            let crate::dialogs::Kind::Rib { thickness, depth, .. } = &d.kind else { panic!("{command}") };
            let mm = |v: &str| crate::length_input::eval(&h.app.session.doc, v, solidcraft_engine::doc::expr::Kind::Length).unwrap();
            assert_eq!((mm(thickness), mm(depth)), (2., 12.), "{command}");
            assert_eq!(h.app.session.doc.to_json(), before);
            if cancel {
                h.step(&json!({"key":"Escape"})).unwrap();
            } else {
                h.step(&json!({"widget":"OK"})).unwrap();
                assert!((volume(&h, "Base") - (40. * 20. * 3. + 30. * 2. * 12.)).abs() < 1e-6);
                h.app.run("edit.undo", json!({})).unwrap();
            }
            assert!(h.app.dialog.is_none());
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }
}

/// #31409: Rib and Web take a name as they are made, from a sketch curve selected before the
/// window opens.
#[test]
fn rib_and_web_take_a_name_as_the_feature_is_made() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0]})).unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 20, "height": 40, "corner": [0, 0, 0], "operation": "join"})).unwrap();
        h.app.run("sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[5, 25], [25, 5]], "ids": ["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(2);
        let sketch = h.app.session.doc.features.iter().find(|f| f.name == "RibSketch").unwrap().id;
        h.app.session.selection = vec![solidcraft_engine::Sel::SketchCurve { id: "l1".into(), sketch: Some(sketch) }];
        h.app.start(command);
        h.frames(8);
        let d = h.app.dialog.as_mut().unwrap_or_else(|| panic!("{command}: a window"));
        assert_eq!(d.inputs[0].items.len(), 1, "{command}: the selected curve is taken");
        d.extra.insert("feature_edit_name".into(), json!("  Mine "));
        h.frames(2);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{command}: {:?}", h.app.dialog.as_ref().map(|d| d.error.clone()));
        assert_eq!(h.app.session.doc.features.last().map(|f| f.name.as_str()), Some("Mine"), "{command}");
    }
}

#[test]
fn rib_draft_and_pull_survive_opening_the_feature_editor() {
    for command in ["solid.rib", "solid.web"] {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 40, "height": 5, "corner": [0, 0, 0]})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 15, "name": "R"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[10, 20], [30, 20]], "ids": ["l1"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app
            .run(command, json!({"sketch":"R", "curves":["l1"], "direction":"normal", "thickness":2, "draft":"2 deg", "pull":"Z", "name":"Fin"}))
            .unwrap();
        h.frames(4);
        h.step(&json!({"call":"ui.editFeature","params":{"feature":"Fin"}})).unwrap();
        h.frames(6);
        let d = h.app.dialog.as_ref().unwrap();
        let crate::dialogs::Kind::Rib { draft, pull, .. } = &d.kind else { panic!("rib") };
        assert!(!draft.is_empty());
        assert_eq!(serde_json::from_str::<Value>(pull).unwrap(), json!([0.0, 0.0, 1.0]));
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none());
        let fin = h.app.session.doc.find_feature("Fin").unwrap();
        assert!(matches!(fin.kind, FeatureKind::Rib { draft: Some(_), pull: Some(_), .. }));
    }
}

/// The distance typed in the Extrude window.
fn window_distance(h: &Harness) -> String {
    match h.app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Extrude { distance, .. }) => distance.clone(),
        _ => panic!("extrude"),
    }
}

/// With the window's Distance field clicked into first, a taper drag still leaves the keyboard in
/// the view's box, so the number typed next is the angle (#31135).
#[test]
fn a_taper_drag_keeps_the_keyboard_from_the_windows_distance_field() {
    let mut h = new_extrude_over_a_box();
    h.step(&json!({"widget": "10 mm", "near": "Distance"})).unwrap();
    h.frames(3);
    let field = h.ctx.memory(|m| m.focused());
    assert!(field.is_some() && field != Some(egui::Id::unique("sc_canvas_value")), "the window's field has the keyboard: {field:?}");
    let before = window_distance(&h);
    drag_taper(&mut h);
    h.frames(6);
    assert_eq!(h.ctx.memory(|m| m.focused()), Some(egui::Id::unique("sc_canvas_value")), "the view's box has the keyboard");
    h.step(&json!({"key": "A", "cmd": true})).unwrap();
    h.step(&json!({"text": "3 deg"})).unwrap();
    h.frames(3);
    assert_eq!(taper(&h).as_deref(), Some("3 deg"), "the typed angle is the taper");
    assert_eq!(window_distance(&h), before, "the distance is left alone");
}

/// Only the primary button grabs the taper handle: a right or middle press on it leaves the
/// view's box on Distance (#31135).
#[test]
fn another_button_on_the_taper_handle_leaves_the_view_box_on_distance() {
    for button in ["right", "middle"] {
        let mut h = new_extrude_over_a_box();
        let before = taper(&h);
        let at = crate::scenario::handle_at("taper").unwrap();
        h.step(&json!({"click": [at.x, at.y], "button": button})).unwrap();
        h.frames(3);
        let texts = view_box_texts(&h);
        assert!(texts.iter().any(|t| t == "Distance") && !texts.iter().any(|t| t == "Taper angle"), "{button}: {texts:?}");
        assert_eq!(taper(&h), before, "{button}: the angle is left alone");
    }
}

/// #32041: with a component active, the Extrude window from a sketch on a moved part inside it
/// joins that part's body.
#[test]
fn extrude_from_the_parent_onto_a_moved_parts_face_joins_it() {
    let mut h = Harness::new();
    h.app.home.open = false;
    let gimbal = h.app.run("component.create", json!({"name":"gimbal"})).unwrap();
    let holder = h.app.run("component.create", json!({"name":"holder","grounded":false})).unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Body2"})).unwrap();
    h.app.run("component.activate", json!({"component":gimbal["component"]})).unwrap();
    h.app.run("occurrence.move", json!({"occurrence":holder["occurrence"],"translate":[30,5,2]})).unwrap();
    h.app.run("component.capture_position", json!({})).unwrap();
    h.app.run("sketch.create", json!({"plane":{"face":[35,10,12]},"project_edges":false,"name":"Top"})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[35,10],"radius":2})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.frames(4);
    h.app.start("solid.extrude");
    h.frames(8);
    let d = h.app.dialog.as_mut().unwrap();
    let crate::dialogs::Kind::Extrude { distance, .. } = &mut d.kind else { panic!("extrude") };
    *distance = "7 mm".into();
    h.settle();
    h.frames(8);
    let d = h.app.dialog.as_ref().unwrap();
    let crate::dialogs::Kind::Extrude { operation, .. } = &d.kind else { panic!("extrude") };
    assert_eq!((*operation, target_bodies(&h)), (1, Some(vec!["Body2".to_string()])), "{:?}", d.inputs.first().map(|i| &i.items));
    h.step(&json!({"widget":"OK"})).unwrap();
    assert!(h.app.dialog.is_none());
    let want = 1000.0 + std::f64::consts::PI * 4.0 * 7.0;
    assert_eq!(h.app.session.model.state().bodies.len(), 1, "no new body");
    assert!((volume(&h, "Body2") - want).abs() < 1e-3 * want, "{}", volume(&h, "Body2"));
}

/// An extrude made without picking profiles, from a square with a round hole, saves the default
/// as a rule (`drawn_material_filled`) that follows the sketch (#33362). Edited with its picks
/// unchanged, it keeps the rule, so a later redraw of the outline still builds; picking a profile
/// saves that pick instead.
#[test]
fn an_unchanged_edit_keeps_the_default_profile_rule() {
    use solidcraft_engine::doc::ProfileSel;
    let mut h = Harness::new();
    let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap()["sketch"].as_u64().unwrap();
    h.app.run("sketch.line", json!({"points":[[0,0],[40,0],[40,40],[0,40]],"closed":true})).unwrap();
    h.app.run("sketch.circle.center", json!({"center":[20,20],"radius":5})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("solid.extrude", json!({"sketch":"Base","distance":"5 mm","name":"Depth","body_name":"Main"})).unwrap();
    let profiles = |h: &Harness| {
        let FeatureKind::Extrude { profiles, .. } = &h.app.session.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
        profiles.clone()
    };
    assert_eq!(profiles(&h), ProfileSel::DrawnMaterialFilled);
    open(&mut h);
    let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["params"]["profiles"], json!({"type":"drawn_material_filled"}), "{:?}", commands[0]);
    h.step(&json!({"widget":"OK"})).unwrap();
    h.frames(4);
    assert_eq!(profiles(&h), ProfileSel::DrawnMaterialFilled);
    // Picking the plate's region again is a pick: it is saved as that pick.
    let id = h.app.session.doc.find_feature("Depth").unwrap().id;
    let mut d = crate::dialogs::for_feature(&h.app, id, None).unwrap();
    d.active = 0;
    let plate = solidcraft_engine::Sel::Profile { sketch, index: 0 };
    d.take_box(&h.app.session, vec![plate], false);
    let commands = crate::dialogs::apply_commands(&h.app, &d).unwrap();
    assert!(commands[0].1["params"]["profiles"].is_array(), "{:?}", commands[0]);
}

/// Follow Sketch (#8200): off, an Extrude of every profile of its sketch keeps those profiles; on, a
/// profile drawn later is part of it. Its editor shows it ticked, unticking it saves the profiles
/// the sketch has then, and picking a profile by hand unticks it.
#[test]
fn an_extrude_can_follow_what_is_drawn_in_its_sketch_later() {
    let draw = |h: &mut Harness, x: i32| {
        h.app.run("sketch.edit", json!({"sketch":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[x,0],"p1":[x + 10,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.frames(4);
    };
    let volume = |h: &Harness| -> f64 {
        let state = h.app.session.world_state().unwrap();
        state.bodies.iter().map(|b| solidcraft_engine::doc::kernel::measure(&b.body).unwrap().volume).sum()
    };
    let follows = |h: &Harness| {
        let FeatureKind::Extrude { profiles, .. } = &h.app.session.doc.find_feature("Depth").unwrap().kind else { panic!("extrude") };
        profiles.is_drawn_material()
    };
    let ticked = |h: &Harness| crate::follow_sketch::on(&h.app.session, h.app.dialog.as_ref().unwrap());
    let tick = |h: &mut Harness| h.step(&json!({"click":{"handle":"dialog:ui.follow_sketch"}})).unwrap();
    for follow in [false, true] {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Base"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[20,0],"p1":[30,10]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.find_feature("Base").unwrap().id;
        h.app.session.selection = vec![solidcraft_engine::Sel::Profile { sketch, index: 0 }];
        h.app.start("solid.extrude");
        let dialog = h.app.dialog.as_mut().unwrap();
        if let crate::dialogs::Kind::Extrude { distance, .. } = &mut dialog.kind {
            *distance = "10 mm".into();
        }
        dialog.extra.insert("name".into(), json!("Depth"));
        h.frames(8);
        assert!(!ticked(&h), "off at the start");
        if follow {
            tick(&mut h);
            assert!(ticked(&h));
            assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items.len(), 2, "both profiles are taken");
        }
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.session.log);
        assert_eq!(follows(&h), follow);
        assert!((volume(&h) - if follow { 2000.0 } else { 1000.0 }).abs() < 1e-7, "{}", volume(&h));
        draw(&mut h, 40);
        assert!((volume(&h) - if follow { 3000.0 } else { 1000.0 }).abs() < 1e-7, "{}", volume(&h));
        if !follow {
            continue;
        }
        // An edit that leaves it alone keeps it.
        open(&mut h);
        assert!(ticked(&h), "the editor shows it");
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(follows(&h));
        // Picking a profile by hand unticks it.
        open(&mut h);
        let mut dialog = h.app.dialog.take().unwrap();
        let first = dialog.inputs[0].items[0].clone();
        dialog.active = 0;
        dialog.pick(&h.app.session, first);
        h.app.dialog = Some(dialog);
        assert!(!ticked(&h));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        // Unticked, it stays with what is drawn now.
        open(&mut h);
        tick(&mut h);
        assert!(!ticked(&h));
        h.step(&json!({"widget":"OK"})).unwrap();
        assert!(!follows(&h));
        draw(&mut h, 60);
        assert!((volume(&h) - 3000.0).abs() < 1e-7, "{}", volume(&h));
    }
}
