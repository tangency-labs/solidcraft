//! OK off the window thread: a feature that takes longer than the app's wait is computed beside
//! the window, the dialog saying so, and applied once it is in; Cancel drops it.

use std::time::Duration;

use serde_json::json;

use crate::scenario::Harness;

/// A 60 × 20 × 10 block and, just finished on its top, a 10 × 10 square: Extrude takes it.
fn square_on_a_block() -> Harness {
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
    h.frames(2);
    // The window's own operation check would hand OK its Join already evaluated (#6901): these
    // tests are about OK computing it.
    if let Some(d) = h.app.dialog.as_mut() {
        d.op_auto.manual = true;
    }
    h.app.op_check = Default::default();
    h
}

/// Frames until OK's evaluation is in and applied (a few seconds at most).
fn until_applied(h: &mut Harness) {
    for _ in 0..500 {
        if h.app.applying.is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.frames(1);
}

/// An evaluated result held behind a channel, so widget assertions do not race the worker.
pub(crate) fn hold_result(h: &mut Harness, different_commands: bool) -> std::sync::mpsc::Sender<Result<solidcraft_engine::ComputedCommands, String>> {
    let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    let (finish, done) = std::sync::mpsc::channel();
    h.app.applying = Some(crate::dialogs::Applying {
        done,
        ready: None,
        seen: true,
        started: crate::now_ms(),
        cmds: if different_commands { Vec::new() } else { cmds },
        progress: Default::default(),
        quality: Default::default(),
    });
    finish
}

fn result(h: &Harness) -> Result<solidcraft_engine::ComputedCommands, String> {
    let dialog = h.app.dialog.as_ref().unwrap();
    let commands = crate::dialogs::apply_commands(&h.app, dialog).unwrap();
    match &h.app.editing_state {
        Some(state) => h.app.session.scratch().compute_editor_commands(&commands, &state.source, state.original.scratch()),
        None => h.app.session.scratch().compute_commands(&commands, dialog.editing.map(|(_, marker)| marker)),
    }
    .map_err(|e| e.to_string())
}

#[test]
fn ok_computes_off_the_window_thread_saying_so_then_applies() {
    let mut h = square_on_a_block();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.frames(1);
    assert!(h.widget("Computing\u{2026} 0 s").is_some(), "the dialog says it computes");
    h.step(&json!({"key": "Enter"})).unwrap();
    finish.send(prepared).ok().unwrap();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_applied(&mut h));
    assert_eq!(window.features(), (0, 0), "adoption does not evaluate the model");
    assert!(h.app.dialog.is_none());
    h.step(&json!({"expect": {"bodies": 1, "volume": 13000}})).unwrap();
    assert_eq!(h.app.session.doc.features.len(), 4);
}

#[test]
fn pipe_keeps_its_path_while_ok_computes() {
    let mut h = Harness::new();
    let mut sketch = || {
        let id = h.app.run("sketch.create", json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[0,40]],"ids":["path"]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        id
    };
    let (first, second) = (sketch(), sketch());
    h.app.start("solid.pipe");
    assert!(crate::browser::pick_sketch_into_dialog(&mut h.app, first));
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.viewport.hover =
        Some(crate::viewport::Hit::SketchCurve { sketch: first, id: "path".into(), straight: true, point: cad_values::Vec3::ZERO, ink_frame: None });
    assert!(!crate::sketch_modify_ui::double_click_entities(&mut h.app));
    assert!(!crate::browser::pick_sketch_into_dialog(&mut h.app, second));
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [crate::selection::curve_pick("path", first, None)]);
    finish.send(prepared).ok().unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.model.state().bodies.len(), 1);
}

#[test]
fn cancel_while_computing_applies_nothing() {
    let mut h = square_on_a_block();
    let prepared = result(&h);
    let features = h.app.session.doc.features.len();
    let finish = hold_result(&mut h, false);
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    h.step(&json!({"key": "Escape"})).unwrap();
    assert!(h.app.applying.is_none() && h.app.dialog.is_none());
    assert!(progress.is_cancelled());
    assert!(finish.send(prepared).is_err());
    h.frames(5);
    assert_eq!(h.app.session.doc.features.len(), features);
}

#[test]
fn applying_a_rectangular_hole_pattern_after_skipping_a_copy_finishes_on_the_worker() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.run("solid.box", json!({"length":90,"width":60,"height":8,"body_name":"Plate"})).unwrap();
    h.app.run("solid.hole", json!({"position":[10,10,8],"diameter":8,"depth":8,"name":"Seed hole"})).unwrap();
    h.app
        .run(
            "solid.pattern.rectangular",
            json!({"features":["Seed hole"],"dir1":[1,0,0],"count1":3,"spacing1":20,"dir2":[0,1,0],"count2":2,"spacing2":20,"name":"Grid"}),
        )
        .unwrap();
    h.call("ui.editFeature", json!({"feature":"Grid"}));
    h.call("ui.view", json!({"view":"top"}));
    h.call("ui.camera", json!({"target":[49,30,0],"distance":185}));
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:section:Direction 2"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:ui.pattern_skip"}})).unwrap();
    h.settle();
    h.step(&json!({"click":{"handle":"pattern:instance:3"}})).unwrap();
    let skips = crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap());
    assert_eq!(skips, [3]);
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none());
    let faces = h.app.run("model.faces", json!({"body":"Plate"})).unwrap();
    let bores = faces["faces"].as_array().unwrap().iter().filter(|face| face.get("cylinder").is_some_and(|c| !c.is_null())).count();
    assert_eq!(bores, 5);
}

#[test]
fn a_pattern_marker_cannot_change_the_copies_after_ok() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Seed"})).unwrap();
    h.app
        .run("solid.pattern.rectangular", json!({"bodies": ["Seed"], "dir1": [1, 0, 0], "count1": 3, "spacing1": 20, "name": "Copies", "skip": [3]}))
        .unwrap();
    h.call("ui.editFeature", json!({"feature": "Copies"}));
    h.settle();
    let dialog = h.app.dialog.as_ref().unwrap();
    assert!(dialog.pattern_skip_active());
    assert_eq!(crate::pattern_skip::skipped_handles(&h.app, dialog), [3]);

    let _finish = hold_result(&mut h, false);
    crate::pattern_skip::apply_picks(&mut h.app, [2].into_iter(), true);
    assert_eq!(crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap()), [3]);

    h.app.applying = None;
    crate::pattern_skip::apply_picks(&mut h.app, [2].into_iter(), true);
    assert_eq!(crate::pattern_skip::skipped_handles(&h.app, h.app.dialog.as_ref().unwrap()), [2, 3]);
}

#[test]
fn removing_the_edited_feature_discards_its_pending_result() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"name":"Block"})).unwrap();
    h.call("ui.editFeature", json!({"feature":"Block"}));
    h.frames(2);
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    h.app.run("edit.undo", json!({})).unwrap();
    let document = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.frames(2);
    assert!(h.app.dialog.is_none() && h.app.applying.is_none() && h.app.editing_state.is_none());
    assert!(progress.is_cancelled());
    assert!(finish.send(prepared).is_err(), "the removed editor cannot adopt a late result");
    h.frames(2);
    assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
}

#[test]
fn a_ready_transaction_waits_one_frame_before_adoption() {
    let mut h = square_on_a_block();
    let features = h.app.session.doc.features.len();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.applying.as_mut().unwrap().seen = false;
    finish.send(prepared).ok().unwrap();
    h.frames(1);
    assert_eq!(h.app.session.doc.features.len(), features);
    assert!(h.app.applying.is_some());
    until_applied(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features + 1);
}

#[test]
fn restarting_the_same_command_discards_the_previous_dialog_job() {
    let mut h = square_on_a_block();
    let document = h.app.session.doc.clone();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    h.app.start("solid.extrude");
    assert!(h.app.applying.is_none());
    assert!(h.app.dialog.is_some());
    assert!(progress.is_cancelled());
    assert!(finish.send(prepared).is_err());
    h.frames(2);
    assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
}

#[test]
fn switching_tabs_cancels_the_transaction_without_changing_either_document() {
    let mut h = square_on_a_block();
    let original = h.app.session.doc.clone();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    let other = solidcraft_engine::Session::default();
    let other_doc = other.doc.clone();
    crate::documents::open_tab(&mut h.app, other).unwrap();
    assert!(progress.is_cancelled());
    assert!(finish.send(prepared).is_err());
    assert!(h.app.applying.is_none() && h.app.dialog.is_none() && h.app.editing_state.is_none());
    h.frames(2);
    assert!(std::sync::Arc::ptr_eq(&other_doc, &h.app.session.doc));
    crate::documents::switch(&mut h.app, 0);
    assert!(std::sync::Arc::ptr_eq(&original, &h.app.session.doc));
}

/// With "Keep dialogs and tools open when switching designs", a switch while OK computes still
/// cancels the feature, but Parameters and Design Properties stay with their design, with what
/// was typed in them: they hold no part of the feature (#26352).
#[test]
fn switching_tabs_while_ok_computes_keeps_parameters_and_design_properties_with_the_preference() {
    let mut h = square_on_a_block();
    h.app.preferences.keep_work_on_tab_switch = true;
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    crate::params_dialog::open(&mut h.app);
    h.app.params.as_mut().unwrap().editing.insert("width".into(), "90 mm".into());
    crate::design_properties::open(&mut h.app);
    *h.app.design_properties.as_mut().unwrap().fields.first_mut().unwrap() = "Typed, not saved".into();
    crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
    assert!(progress.is_cancelled(), "the feature still computing is cancelled");
    assert!(finish.send(prepared).is_err());
    assert!(h.app.applying.is_none() && h.app.dialog.is_none());
    assert!(h.app.params.is_none() && h.app.design_properties.is_none(), "both windows stay with the first design");
    crate::documents::switch(&mut h.app, 0);
    assert!(h.app.dialog.is_none(), "the cancelled feature's dialog does not come back");
    let held = h.app.params.as_ref().and_then(|d| d.editing.get("width")).map(String::as_str);
    assert_eq!(held, Some("90 mm"), "Parameters is open again with its held edit");
    let typed = h.app.design_properties.as_ref().and_then(|d| d.fields.first()).map(String::as_str);
    assert_eq!(typed, Some("Typed, not saved"), "Design Properties is open again with what was typed");
}

/// #2929: the feature must not appear in the frame OK starts computing in. The window thread
/// can be held up between starting the evaluation and the check that takes it up, and the
/// feature then appears where the dialog says it is computing - which is what made
/// `cancel_while_computing_applies_nothing` fail under load.
#[test]
fn ok_computing_off_the_window_thread_does_not_apply_in_the_frame_it_starts() {
    let mut h = square_on_a_block();
    h.app.apply_off_thread = Some(Duration::ZERO);
    // Held past OK's wait (the evaluation is in the cache), then let go before the next frame.
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let features = h.app.session.doc.features.len();
    h.step(&json!({"key": "Enter"})).unwrap();
    assert!(h.app.applying.is_some(), "the dialog is computing");
    finish.send(()).unwrap();
    assert_eq!(h.app.session.doc.features.len(), features, "nothing applied in the frame it started");
    // A frame later the evaluation is in and the feature is applied.
    until_applied(&mut h);
    assert_eq!(h.app.session.doc.features.len(), features + 1);
}

#[test]
fn the_dialog_holds_its_inputs_while_ok_computes() {
    let mut h = square_on_a_block();
    h.app.fit_view();
    h.frames(2);
    let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.step(&json!({"click": {"world": [10, 10, 10]}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, picked);
    finish.send(prepared).ok().unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none());
    h.step(&json!({"expect": {"bodies": 1, "volume": 13000}})).unwrap();
}

#[test]
fn inputs_changed_while_ok_computes_are_computed_off_the_thread_too() {
    let mut h = square_on_a_block();
    h.app.apply_off_thread = Some(Duration::ZERO);
    let features = h.app.session.doc.features.len();
    let prepared = result(&h);
    let finish = hold_result(&mut h, true);
    finish.send(prepared).ok().unwrap();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_applied(&mut h));
    assert_eq!(window.features(), (0, 0));
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.features.len(), features + 1);
    h.step(&json!({"expect": {"bodies": 1, "volume": 13000}})).unwrap();
}

#[test]
fn changed_document_rejects_a_completed_result() {
    let mut h = square_on_a_block();
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.run("solid.box", json!({"length":2,"width":2,"height":2})).unwrap();
    let current = h.app.session.doc.clone();
    finish.send(prepared).ok().unwrap();
    until_applied(&mut h);
    assert!(std::sync::Arc::ptr_eq(&current, &h.app.session.doc));
    assert!(h.app.dialog.as_ref().unwrap().error.is_some());
}

#[test]
fn hole_ok_adopts_real_cut_without_window_evaluation() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.set_origin_shown(false);
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.call("ui.view", json!({"view":"top"}));
    h.app.fit_view();
    h.settle();
    let undo = h.app.session.undo.len();
    h.step(&json!({"start":"solid.hole"})).unwrap();
    h.step(&json!({"click":{"world":[12,9,20]}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Diameter"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"4 mm"})).unwrap();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || {
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        until_applied(&mut h);
    });
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(window.features(), (0, 0));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!(volume < 23990.0 && volume > 23000.0, "the hole removed actual material: {volume}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.step(&json!({"expect":{"volume":24000,"bodies":1}})).unwrap();
}

fn cut_chain() -> (Harness, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(std::time::Duration::ZERO);
    h.app.run("solid.box", json!({"length":80,"width":50,"height":20,"body_name":"Stock"})).unwrap();
    let mut target = 0;
    for index in 0..6 {
        let sketch = format!("Circle{}", index + 1);
        h.app.run("sketch.create", json!({"plane":"XY","offset":20,"name":sketch})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[10 + 10 * index,25],"diameter":4})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let result = h
            .app
            .run(
                "solid.extrude",
                json!({"sketch":sketch,"profiles":"all","distance":6,"direction":"negative","operation":"cut","name":format!("Cut{}", index+1)}),
            )
            .unwrap();
        if index == 0 {
            target = result["feature"].as_u64().unwrap();
        }
    }
    (h, target)
}

#[test]
fn changed_first_cut_adopts_its_entire_suffix_without_window_evaluation() {
    let (mut h, target) = cut_chain();
    let before = h.app.run("inspect.measure", json!({})).unwrap();
    let undo = h.app.session.undo.len();
    h.call("ui.editFeature", json!({"feature":target}));
    h.frames(3);
    assert!(h.app.session.feature_edit_sketch.is_some(), "the edited Extrude keeps its input sketch visible");
    h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"9 mm"})).unwrap();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || {
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        for _ in 0..5000 {
            h.frames(1);
            if h.app.dialog.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    });
    assert_eq!(window.features(), (0, 0), "the complete changed suffix is adopted without UI evaluation");
    assert!(h.app.dialog.is_none(), "changed edit did not complete");
    assert_eq!(h.app.session.feature_edit_sketch, None, "Apply clears the temporary sketch override");
    let after = h.app.run("inspect.measure", json!({})).unwrap();
    let before_volume = before["total"]["volume_mm3"].as_f64().unwrap();
    let after_volume = after["total"]["volume_mm3"].as_f64().unwrap();
    assert!(before_volume - after_volume > 30.0, "the edit must change actual geometry: {before_volume} -> {after_volume}");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    assert_eq!(h.app.session.doc.marker, None);
    h.app.run("edit.undo", json!({})).unwrap();
    let restored = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((restored - before_volume).abs() < 0.001);
    h.app.run("edit.redo", json!({})).unwrap();
    let redone = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((redone - after_volume).abs() < 0.001);
}

/// An edit in a dialog without a live preview (Offset Plane) is computed off the window thread
/// too: OK evaluates nothing here, the features after the plane included.
#[test]
fn an_edit_without_a_preview_adopts_its_suffix_without_window_evaluation() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("construct.plane.offset", json!({"base":"XY","offset":10,"name":"Shelf"})).unwrap();
    h.app.run("solid.box", json!({"length":40,"width":30,"height":20})).unwrap();
    h.app.run("solid.box", json!({"corner":[5,5,20],"length":10,"width":10,"height":5,"operation":"join"})).unwrap();
    let plane = h.app.session.doc.find_feature("Shelf").unwrap().id;
    let undo = h.app.session.undo.len();
    h.call("ui.editFeature", json!({"feature":plane}));
    h.frames(2);
    assert!(h.app.dialog.as_ref().is_some_and(|d| !d.previews()), "Offset Plane has no live preview");
    if let Some(crate::dialogs::Kind::OffsetPlane { offset }) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
        *offset = "15".into();
    }
    // The worker's result is held until OK has been seen computing: the click settles over a few
    // frames, and a window thread held up under load would find it in and apply it at once.
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || {
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        assert!(h.app.applying.is_some(), "computing beside the window");
        finish.send(()).unwrap();
        until_applied(&mut h);
    });
    assert_eq!(window.features(), (0, 0), "nothing evaluated on the window thread");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.doc.marker, None);
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let shelf = &h.app.session.doc.feature(plane).unwrap().kind;
    assert!(
        matches!(shelf, solidcraft_engine::doc::FeatureKind::ConstructionPlane { plane: solidcraft_engine::doc::PlaneRef::Offset { distance, .. } } if *distance == "15"),
        "{shelf:?}"
    );
    h.step(&json!({"expect":{"bodies":1,"volume":24500}})).unwrap();
}

#[test]
fn cancelling_an_edit_restores_pinned_geometry_without_evaluating_an_evicted_suffix() {
    let (mut h, target) = cut_chain();
    h.app.run("solid.box", json!({"corner":[100,0,0],"length":2,"width":2,"height":2})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    let before = h.app.session.world_state().unwrap();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    let visibility = h.app.session.visibility.clone();
    h.call("ui.editFeature", json!({"feature":target}));
    crate::dialogs::sync_feature_edit(&mut h.app);
    let sketch = h.app.session.feature_edit_sketch.expect("edited Extrude exposes its sketch");
    assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    *h.app.session.model.cache.lock().unwrap() = Default::default();
    // Picks are view state: cancellation keeps a newer selection.
    h.app.session.selection = vec![solidcraft_engine::Sel::Axis { name: "X".into(), feature: None }];
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || {
        h.step(&json!({"key":"Escape"})).unwrap();
    });
    assert_eq!(window.features(), (0, 0), "Cancel never rebuilds the old suffix on the window thread");
    assert!(h.app.dialog.is_none() && h.app.applying.is_none() && h.app.editing_state.is_none());
    assert!(finish.send(prepared).is_err());
    assert_eq!(h.app.session.feature_edit_sketch, None, "Cancel clears the temporary sketch override");
    assert_eq!(h.app.session.visibility, visibility, "temporary sketch display does not change stored visibility");
    assert_eq!(h.app.session.doc.marker, None);
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.world_state().unwrap()));
    assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Axis { name: "X".into(), feature: None }]);
}

#[test]
fn replacing_a_document_discards_pending_apply_and_editor_backup() {
    let (mut h, target) = cut_chain();
    h.call("ui.editFeature", json!({"feature":target}));
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.run("file.new", json!({})).unwrap();
    assert!(h.app.dialog.is_none() && h.app.applying.is_none() && h.app.editing_state.is_none());
    assert!(finish.send(prepared).is_err());
    h.frames(3);
    assert!(h.app.session.doc.features.is_empty());
}

#[test]
fn cancelling_a_stale_editor_preserves_the_newer_document() {
    let (mut h, target) = cut_chain();
    h.call("ui.editFeature", json!({"feature":target}));
    h.app.session.execute("solid.box", &json!({"length":2,"width":2,"height":2})).unwrap();
    let document = h.app.session.doc.clone();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
    assert!(h.app.dialog.is_none());
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
}

#[test]
fn hiding_an_origin_plane_during_feature_edit_allows_ok_and_cancel() {
    for apply in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (command, params) in [
            ("sketch.create", json!({"plane":"XY"})),
            ("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[30,20]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance":10,"operation":"new"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        h.call("ui.editFeature", json!({"feature":"Extrude1"}));
        h.frames(2);
        h.step(&json!({"click":{"handle":"dialog:Distance"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"20 mm"})).unwrap();
        h.step(&json!({"click":{"handle":"fold:Origin"}})).unwrap();
        h.step(&json!({"click":{"handle":"eye:XY"}})).unwrap();
        assert!(h.app.session.visibility.hidden_origin.iter().any(|name| name == "XY"));
        if apply {
            h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
            until_applied(&mut h);
        } else {
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|dialog| dialog.error.as_ref()));
        assert!(h.app.status.as_ref().is_none_or(|(_, _, error)| !error), "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.marker, None);
        assert!(h.app.session.visibility.hidden_origin.iter().any(|name| name == "XY"));
        h.step(&json!({"expect":{"bodies":1,"volume":if apply {12000} else {6000}}})).unwrap();
        if apply {
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.marker, None);
            assert!(h.app.session.visibility.hidden_origin.iter().any(|name| name == "XY"));
        }
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.marker, None, "undoing the eye click keeps the complete timeline");
        assert!(!h.app.session.visibility.hidden_origin.iter().any(|name| name == "XY"));
        h.step(&json!({"expect":{"bodies":1,"volume":6000}})).unwrap();
    }
}

#[test]
fn a_worker_error_then_cancel_preserves_original_world_history_redo_and_selection() {
    let (mut h, target) = cut_chain();
    h.app.run("solid.box", json!({"corner":[100,0,0],"length":2,"width":2,"height":2})).unwrap();
    h.app.run("edit.undo", json!({})).unwrap();
    let world = h.app.session.world_state().unwrap();
    let document = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.app.session.selection = vec![solidcraft_engine::Sel::Feature { id: target }];
    let selection = h.app.session.selection.clone();
    h.call("ui.editFeature", json!({"feature":target}));
    let prefix = h.app.session.doc.clone();
    let dialog = h.app.dialog.as_mut().unwrap();
    if let crate::dialogs::Kind::Extrude { distance, .. } = &mut dialog.kind {
        *distance = "missing_extent".into();
    }
    let dialog = dialog.clone();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || {
        // Exercise the production worker directly: a preview may disable the OK widget
        // for this deliberately invalid expression before a synthetic click reaches it.
        h.app.applying = crate::dialogs::begin_applying(&h.app, &dialog);
        assert!(h.app.applying.is_some(), "the real apply worker was started");
        until_applied(&mut h);
        assert!(h.app.dialog.as_ref().and_then(|d| d.error.as_ref()).is_some_and(|error| error.contains("missing_extent")), "{:?}", h.app.dialog);
        assert!(std::sync::Arc::ptr_eq(&prefix, &h.app.session.doc), "worker failure leaves the live prefix untouched");
        h.step(&json!({"key":"Escape"})).unwrap();
    });
    assert_eq!(window.features(), (0, 0));
    assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
    assert!(std::sync::Arc::ptr_eq(&world, &h.app.session.world_state().unwrap()));
    assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
    assert_eq!(h.app.session.selection, selection);
}

#[test]
fn another_interactive_command_closes_the_editor_without_rebuilding_its_old_suffix() {
    let (mut h, target) = cut_chain();
    let document = h.app.session.doc.clone();
    h.call("ui.editFeature", json!({"feature":target}));
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || h.app.start("solid.hole"));
    assert_eq!(window.features(), (0, 0));
    assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
    assert!(h.app.editing_state.is_none());
    assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_none() && matches!(d.kind, crate::dialogs::Kind::Hole { .. })));
}

#[test]
fn a_changed_display_quality_warms_the_result_without_replaying_commands() {
    let mut h = square_on_a_block();
    h.app.apply_off_thread = Some(Duration::ZERO);
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.preferences.display_quality = "fine".into();
    finish.send(prepared).ok().unwrap();
    h.frames(1);
    let progress = h.app.applying.as_ref().expect("the new display plans run off the window thread").progress.clone();
    until_applied(&mut h);
    assert_eq!(progress.features(), (0, 0), "changing display quality does not replay the geometry commands");
    assert!(h.app.dialog.is_none());
    h.step(&json!({"expect":{"bodies":1,"volume":13000}})).unwrap();
}

/// OK's result waits for the display quality this window draws at, not for the process-wide
/// level: another window in the process (every other test's, on a busy test run) setting its own
/// level each frame kept the result waiting until `until_applied` gave up.
#[test]
fn a_result_warmed_for_a_new_display_quality_is_adopted_while_another_window_draws_at_its_own() {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    let mut h = square_on_a_block();
    h.app.apply_off_thread = Some(Duration::ZERO);
    let prepared = result(&h);
    let finish = hold_result(&mut h, false);
    h.app.preferences.display_quality = "fine".into();
    let _other = crate::dialogs::other_window_draws_at(DisplayQuality::Normal);
    finish.send(prepared).ok().unwrap();
    h.frames(1);
    let progress = h.app.applying.as_ref().expect("the new display plans run off the window thread").progress.clone();
    until_applied(&mut h);
    assert!(h.app.applying.is_none(), "the warmed result is still waiting for the process-wide display quality");
    assert_eq!(progress.features(), (0, 0), "changing display quality does not replay the geometry commands");
    assert!(h.app.dialog.is_none());
    h.step(&json!({"expect":{"bodies":1,"volume":13000}})).unwrap();
}

/// The open design in tab `tab`.
fn slot(h: &mut Harness, tab: u64) -> &mut crate::documents::DocSlot {
    h.app.docs.slot_for_tab_mut(tab).expect("the first design's tab")
}

/// The desktop app, an agent's design change running here, with a 10 mm box in a tab that went
/// to the background with its SMLib checks running. Its document id, tab and revision, the closure
/// that ends the checks, and the channel the agent's requests come on. Only the test ends the
/// checks: a frame that waits for them on the window thread hangs, and the test runner's timeout
/// fails the test.
fn a_background_design_being_checked()
-> (Harness, String, u64, serde_json::Value, Box<dyn FnOnce() + Send>, std::sync::mpsc::Sender<crate::ControlRequest>) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = false;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.session.settle_feature_checks(true);
    h.frames(1);
    let doc_a = h.app.session.document_id.clone();
    let tab_a = h.app.docs.current_tab();
    crate::documents::new_tab(&mut h.app);
    h.frames(1);
    assert_ne!(h.app.session.document_id, doc_a);
    let before = slot(&mut h, tab_a).session.execute("document.revision", &json!({})).unwrap();
    // Boxed: the closure is `'static`, but it comes from a borrow of the harness, which an
    // `impl FnOnce` returned from here could not name.
    let end: Box<dyn FnOnce() + Send> = Box::new(slot(&mut h, tab_a).session.model.running_feature_checks_for_tests(Duration::ZERO));
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    (h, doc_a, tab_a, before, end, tx)
}

/// An agent's design change on the background design `doc`: a second, separate 5 mm box.
fn second_box(doc: &str) -> (crate::ControlRequest, std::sync::mpsc::Receiver<serde_json::Value>) {
    crate::ControlRequest::new(
        "engine.execute",
        json!({
            "document": doc,
            "command": "solid.box",
            "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}
        }),
    )
}

/// Frames until `reply` comes.
fn frames_until_answered(h: &mut Harness, reply: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
    for _ in 0..3000 {
        h.frames(1);
        if let Ok(got) = reply.try_recv() {
            return got;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("not answered once the check ended")
}

/// Like #29136, for a design in a tab in the background: the agent's requests on it that come
/// while that design's SMLib checks run (it went to the background with them running) wait for
/// them held in its tab's queue, not on the window thread. Frames return with the check still
/// running and nothing answered; once it ends, the requests run in the order they came, with the
/// answers they got when the window waited, every feature checked.
#[test]
fn requests_for_a_background_tab_wait_held_for_its_running_feature_checks() {
    let (mut h, doc_a, tab_a, before, end, tx) = a_background_design_being_checked();
    let revision = || json!({"document": doc_a, "command": "document.revision", "params": {}});
    let (first_read, first_reply) = crate::ControlRequest::new("engine.execute", revision());
    let (change, change_reply) = second_box(&doc_a);
    let (read, read_reply) = crate::ControlRequest::new("engine.execute", revision());
    for req in [first_read, change, read] {
        tx.send(req).unwrap();
    }
    h.frames(2);
    assert!(slot(&mut h, tab_a).session.model.checking_features(), "no frame waited for the background design's check");
    assert!(
        first_reply.try_recv().is_err() && change_reply.try_recv().is_err() && read_reply.try_recv().is_err(),
        "nothing answered before the check ends"
    );
    assert_eq!(slot(&mut h, tab_a).jobs.chat_jobs.held.len(), 3, "the requests wait held in the tab's queue");
    assert_eq!(slot(&mut h, tab_a).session.model.state().bodies.len(), 1, "the design is as it was");
    end();
    let read_got = frames_until_answered(&mut h, &read_reply);
    let first_got = first_reply.try_recv().expect("the first read was answered");
    let change_got = change_reply.try_recv().expect("the design change was answered");
    assert!(!slot(&mut h, tab_a).session.model.checking_features());
    assert!(slot(&mut h, tab_a).jobs.chat_jobs.held.is_empty());
    assert_eq!(first_got["ok"], true, "{first_got}");
    assert_eq!(first_got["result"], before, "the first read came before the change");
    assert_eq!(change_got["ok"], true, "{change_got}");
    assert_eq!(slot(&mut h, tab_a).session.model.state().bodies.len(), 2);
    let after = slot(&mut h, tab_a).session.execute("document.revision", &json!({})).unwrap();
    assert_ne!(after, before);
    assert_eq!(read_got["ok"], true, "{read_got}");
    assert_eq!(read_got["result"], after, "the read came after the change and read it");
    assert_ne!(h.app.session.document_id, doc_a, "the shown tab stayed");
}

/// A design change held for a background design's checks, the checks ended before a frame has run
/// it, then the agent's read `command` on that design. The app, the design's tab, its revision
/// before the change and the read's answer, the change answered before it.
fn a_read_after_a_change_held_for_the_checks(command: &str, params: serde_json::Value) -> (Harness, u64, serde_json::Value, serde_json::Value) {
    let (mut h, doc_a, tab_a, before, end, tx) = a_background_design_being_checked();
    let (change, change_reply) = second_box(&doc_a);
    tx.send(change).unwrap();
    h.frames(2);
    assert!(change_reply.try_recv().is_err(), "the design change waits for the check");
    assert_eq!(slot(&mut h, tab_a).jobs.chat_jobs.held.len(), 1);
    // The checks end, as a frame finds them, before the read comes.
    end();
    slot(&mut h, tab_a).session.settle_feature_checks(true);
    assert!(!slot(&mut h, tab_a).session.model.checking_features());
    assert_eq!(slot(&mut h, tab_a).jobs.chat_jobs.held.len(), 1, "no frame has run the design change yet");
    let (read, read_reply) = crate::ControlRequest::new("engine.execute", json!({"document": doc_a, "command": command, "params": params}));
    tx.send(read).unwrap();
    let read_got = frames_until_answered(&mut h, &read_reply);
    let change_got = change_reply.try_recv().expect("the design change was answered before the read");
    assert_eq!(change_got["ok"], true, "{change_got}");
    assert_eq!(slot(&mut h, tab_a).session.model.state().bodies.len(), 2, "the second box is in");
    (h, tab_a, before, read_got)
}

/// A design change held for a background design's checks keeps its place once they end: a read
/// that comes before a frame has run it waits behind it in the tab's queue and reads the design
/// changed, as when the window waited for the checks.
#[test]
fn a_read_after_a_change_held_for_a_background_tabs_checks_reads_the_change() {
    let (mut h, tab_a, before, read_got) = a_read_after_a_change_held_for_the_checks("document.revision", json!({}));
    let after = slot(&mut h, tab_a).session.execute("document.revision", &json!({})).unwrap();
    assert_ne!(after, before);
    assert_eq!(read_got["ok"], true, "{read_got}");
    assert_eq!(read_got["result"], after, "the read came after the change and read it");
}

/// The same for a read answered on a copy of the design (`model.faces`): it waits behind the held
/// change too, so the copy it reads has the second box.
#[test]
fn a_read_on_a_copy_after_a_change_held_for_a_background_tabs_checks_reads_the_change() {
    let (_h, _tab_a, _before, read_got) = a_read_after_a_change_held_for_the_checks("model.faces", json!({"body": "Body2"}));
    assert_eq!(read_got["ok"], true, "the read found the second box's body: {read_got}");
    assert_eq!(read_got["result"]["body"], "Body2", "{read_got}");
    let areas: Vec<f64> = read_got["result"]["faces"].as_array().expect("its faces").iter().filter_map(|f| f["area"].as_f64()).collect();
    assert!(areas.len() == 6 && areas.iter().all(|a| (a - 25.0).abs() < 1e-6), "the six 5 x 5 faces of the second box: {areas:?}");
}

/// #2698: Section Stack fits a sketch for every plane, which takes seconds on a large scan, so OK
/// computes it beside the window though the dialog has no live preview, and adopts it as one
/// undo step.
#[test]
fn a_section_stack_is_computed_beside_the_window() {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let body = solidcraft_engine::kernel::box_solid(cad_values::Vec3::ZERO, cad_values::Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.session = solidcraft_engine::Session::new(doc);
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Mesh".into() }];
    h.app.start("mesh.section_stack");
    h.frames(2);
    let d = h.app.dialog.as_mut().expect("the Section Stack dialog");
    d.inputs[1].items = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
    if let crate::dialogs::Kind::MeshSectionStack { spacing, .. } = &mut d.kind {
        *spacing = "10 mm".into();
    }
    let undo = h.app.session.undo.len();
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
    assert!(h.app.applying.is_some(), "computing beside the window");
    finish.send(()).unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(h.app.session.undo.len(), undo + 1);
    let sketches = h.app.session.doc.features.iter().filter(|f| matches!(f.kind, FeatureKind::Sketch { .. })).count();
    assert_eq!(sketches, 4, "0.001, 10.001, 20.001 and 29.999");
}

/// An imported 10 × 20 × 30 box mesh, selected, with the Convert Mesh dialog open on it.
fn imported_mesh_for_conversion() -> Harness {
    use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
    let body = solidcraft_engine::kernel::box_solid(solidcraft_kernel::api::Vec3::ZERO, solidcraft_kernel::api::Vec3::new(10., 20., 30.)).unwrap();
    let mesh = body.mesh(&solidcraft_engine::kernel::MeshTolerance::chord(0.01)).unwrap();
    let mut doc = Document::default();
    doc.add_feature(
        FeatureKind::MeshImport {
            file: "box.stl".into(),
            meshes: vec![MeshData {
                name: "Mesh".into(),
                positions: mesh.positions.iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
                triangles: mesh.triangles.iter().flatten().copied().collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Imported mesh"),
    )
    .unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.session = solidcraft_engine::Session::new(doc);
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Mesh".into() }];
    h.app.start("mesh.convert");
    h.frames(1);
    assert!(!h.app.dialog.as_ref().unwrap().previews(), "Convert Mesh has no live preview");
    h
}

/// Check Mesh picked in the command search repairs a copy of the mesh, which takes seconds on a
/// large scan: beside the window too. The window's run then finds the report kept.
#[test]
fn check_mesh_picked_in_the_window_is_computed_beside_it() {
    let mut h = imported_mesh_for_conversion();
    crate::dialogs::cancel(&mut h.app);
    h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Mesh".into() }];
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    h.app.start("mesh.check");
    assert!(h.app.computing_since().is_some(), "computing beside the window");
    for _ in 0..3000 {
        if h.app.session.has_mesh_check("Mesh") {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.app.session.has_mesh_check("Mesh"), "repaired by the worker");
    assert!(h.app.computing_since().is_some(), "the window waits for it");
    finish.send(()).unwrap();
    for _ in 0..3000 {
        h.frames(1);
        if h.app.computing_since().is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(h.app.computing_since().is_none(), "done");
    assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "{:?}", h.app.status);
}

/// Convert Mesh has no preview but takes seconds on a large mesh: OK computes it beside the
/// window, which goes on drawing, and applies it once it is in, without evaluating it again.
#[test]
fn convert_mesh_is_computed_beside_the_window() {
    let mut h = imported_mesh_for_conversion();
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let before = h.app.session.doc.to_json();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.applying.is_some(), "OK computes beside the window");
    assert_eq!(h.app.session.doc.to_json(), before, "nothing applied in the frame OK starts");
    finish.send(()).unwrap();
    let window = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    solidcraft_engine::doc::progress::watch(window.clone(), || until_applied(&mut h));
    assert_eq!(window.features(), (0, 0), "adoption does not evaluate on the window thread");
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert!(!h.app.session.model.state().body("Mesh").unwrap().body.is_mesh(), "rebuilt as faces");
}

/// Cancel while Convert Mesh computes stops it and leaves the imported mesh and the design as they were.
#[test]
fn cancelling_convert_mesh_while_it_computes_keeps_the_mesh() {
    let mut h = imported_mesh_for_conversion();
    let (finish, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
    let before = h.app.session.doc.to_json();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.applying.is_some());
    let progress = h.app.applying.as_ref().unwrap().progress.clone();
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.applying.is_none() && h.app.dialog.is_none());
    assert!(progress.is_cancelled(), "the worker is told to stop");
    finish.send(()).ok();
    h.frames(2);
    assert_eq!(h.app.session.doc.to_json(), before);
    assert!(h.app.session.model.state().body("Mesh").unwrap().body.is_mesh());
}

/// Frames until the window's preview of exactly what OK runs is in.
fn until_previewed(h: &mut Harness) {
    // The preview's round runs on a worker thread; the ceiling is only for one that never comes.
    let began = std::time::Instant::now();
    loop {
        h.frame();
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        if h.app.preview.evaluated_for(&cmds, h.app.session.revision).is_some() {
            break;
        }
        assert!(h.app.preview.busy || h.app.preview.error.is_none(), "the preview failed: {:?}", h.app.preview.error);
        assert!(began.elapsed() < Duration::from_secs(300), "no preview");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Open the round `Round` for editing, set its radius to `radius` mm and wait for its preview
/// of exactly what OK will run (#27101). The preview of the round as it was is waited for first,
/// so no preview left behind for older inputs still builds afterwards.
fn edit_round(h: &mut Harness, radius: &str) {
    h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Round"}})).unwrap();
    until_previewed(h);
    let Some(crate::dialogs::Kind::Fillet { radius: r, .. }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the round's window") };
    *r = radius.into();
    until_previewed(h);
}

/// Features built so far by this design's models: the window's, its previews', OK's (they
/// share one evaluation cache, [`solidcraft_engine::doc::EvalCache::built`]).
fn built(h: &Harness) -> usize {
    h.app.session.model.cache.lock().unwrap().built
}

/// Whether this machine has one core, saying that `test` is skipped there: with one core the
/// feature checks run in line, and OK builds a round again rather than take its preview's build
/// (#27101), whose check it could only run beside the evaluation.
fn one_core(test: &str) -> bool {
    let one = std::thread::available_parallelism().map_or(1, usize::from) < 2;
    if one {
        eprintln!("{test}: skipped: one core, the feature checks run in line and OK builds the round again");
    }
    one
}

/// #27101: OK after a fillet's live preview takes the preview's round and only checks it: the
/// edit builds the round once, for the preview, and OK builds it no more. The round is the one
/// asked for: the rim's round takes the ring outside a quarter circle of radius r off the corner,
/// its area r²(1 - π/4), its centroid r/(6(1 - π/4)) out from the round's centre line (Pappus).
#[test]
fn ok_takes_the_previews_round_and_builds_it_no_more() {
    if one_core("ok_takes_the_previews_round_and_builds_it_no_more") {
        return;
    }
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("solid.cylinder", json!({"radius": 20, "height": 30, "name": "Post"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[20, 0, 30]], "radius": 2, "name": "Round"})).unwrap();
    h.frames(2);
    let edit = built(&h);
    edit_round(&mut h, "5");
    let ok = built(&h);
    assert!(ok > edit, "the preview builds the round");
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(built(&h), ok, "OK built the round again: the edit builds it only for its preview");
    assert_eq!(h.app.session.doc.marker, None);
    let volume = h.app.run("inspect.measure", json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    let (big, r) = (20.0_f64, 5.0_f64);
    let area = r * r * (1.0 - std::f64::consts::FRAC_PI_4);
    let centroid = big - r + r / (6.0 * (1.0 - std::f64::consts::FRAC_PI_4));
    let expected = std::f64::consts::PI * big * big * 30.0 - 2.0 * std::f64::consts::PI * centroid * area;
    assert!((volume - expected).abs() < expected * 1e-5, "{volume} != {expected}");
}

/// Open Shell on the block's top face with a wall of `thickness` mm, its preview in.
fn shell_window(h: &mut Harness, thickness: &str) {
    h.app.run("select.set", json!({"items": [{"type": "face", "body": "Block", "point": [20, 15, 20]}]})).unwrap();
    h.app.start("solid.shell");
    h.frames(2);
    shell_wall(h, thickness);
    until_previewed(h);
}

fn shell_wall(h: &mut Harness, mm: &str) {
    let Some(crate::dialogs::Kind::Shell { thickness }) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the Shell window") };
    *thickness = mm.into();
}

/// A block with two upright edges rounded a hair more than a wall of 2 mm, whose Shell then says that
/// the corners inside stay sharp.
fn rounded_block() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"})).unwrap();
    h.app.run("solid.fillet", json!({"edges": [[0, 0, 10], [40, 30, 10]], "radius": 2.00001})).unwrap();
    h.frames(2);
    h
}

/// #46184: OK after a Shell's live preview takes the preview's Shell and builds it no more, and the
/// design is the one the command makes: the same faces by name, the same size and warning, one Undo
/// step, and the same when saved and opened again. With the wall changed after the preview, OK
/// builds the wall the window shows.
#[test]
fn ok_takes_the_previews_shell_and_builds_it_no_more() {
    if one_core("ok_takes_the_previews_shell_and_builds_it_no_more") {
        return;
    }
    let part = |h: &mut Harness| {
        let faces = h.app.run("model.faces", json!({"body": "Block"})).unwrap();
        let warnings: Vec<_> = h.app.session.model.results.iter().map(|r| (r.error.clone(), r.warning.clone())).collect();
        (faces, h.app.run("inspect.measure", json!({})).unwrap()["total"].clone(), warnings)
    };
    for (previewed, wanted) in [("2", "2"), ("2", "3")] {
        let mut h = rounded_block();
        let (undo, before) = (h.app.session.undo.len(), part(&mut h));
        shell_window(&mut h, previewed);
        let ok = built(&h);
        shell_wall(&mut h, wanted);
        // (OK itself, with no frame between: a frame would preview the new wall first)
        let d = h.app.dialog.as_ref().unwrap();
        let mut applying = crate::dialogs::begin_applying(&h.app, d).expect("OK computes beside the window");
        let prepared = match applying.ready.take() {
            Some(ready) => ready,
            None => applying.done.recv_timeout(Duration::from_secs(300)).expect("OK answers"),
        };
        drop(applying);
        assert_eq!(built(&h) - ok, usize::from(previewed != wanted), "a wall of {wanted} previewed at {previewed}");
        h.app.session.accept_commands(prepared.unwrap()).unwrap();
        h.app.dialog = None;
        h.frames(2);
        let made = part(&mut h);

        let mut by_command = rounded_block();
        by_command.app.run("solid.shell", json!({"faces": [[20, 15, 20]], "thickness": wanted, "body": "Block"})).unwrap();
        assert_eq!(made, part(&mut by_command), "a wall of {wanted} previewed at {previewed}");
        let told = made.2.iter().any(|(_, warning)| warning.is_some());
        assert_eq!(told, wanted == "2", "the sharp corners inside are told: {:?}", made.2);

        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(part(&mut h), before);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(part(&mut h), made);

        let path = h.dir.join("shelled.solidcraft");
        h.app.session.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
        let mut opened = Harness::new();
        opened.app.session.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(part(&mut opened), made, "saved and opened again");
    }
}

/// #46184: the same through the window's own OK button.
#[test]
fn the_ok_button_applies_the_previews_shell() {
    if one_core("the_ok_button_applies_the_previews_shell") {
        return;
    }
    let mut h = rounded_block();
    shell_window(&mut h, "2");
    let ok = built(&h);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
    assert_eq!(built(&h), ok, "OK built the Shell again");
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
}

/// Block `A` past both sides of the YZ plane, with the cut `Pocket` in its top, and block `B`
/// overlapping its far end.
fn block_to_copy() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("solid.box", json!({"corner": [-10, 0, 0], "length": 40, "width": 30, "height": 20, "body_name": "A"})).unwrap();
    h.app.run("solid.cylinder", json!({"base": [-5, 5, 10], "radius": 1.5, "height": 20, "operation": "cut", "name": "Pocket"})).unwrap();
    h.app.run("solid.box", json!({"corner": [25, 5, 5], "length": 20, "width": 10, "height": 10, "body_name": "B"})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.frames(2);
    h
}

/// #46248: OK in the windows of Combine, Mirror and Rectangular Pattern takes what the live preview
/// built and builds nothing, and the design is the one the same commands make without a preview: the
/// same faces by name, sizes and warnings, one Undo step, Undo and Redo, and the same when saved and
/// opened again.
#[test]
fn ok_takes_the_previews_combine_mirror_and_pattern() {
    use solidcraft_engine::Sel;
    if one_core("ok_takes_the_previews_combine_mirror_and_pattern") {
        return;
    }
    let part = |h: &mut Harness| {
        let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let faces: Vec<_> = names.iter().map(|name| h.app.run("model.faces", json!({"body": name})).unwrap()).collect();
        let told: Vec<_> = h.app.session.model.results.iter().map(|r| (r.error.clone(), r.warning.clone())).collect();
        (names, faces, h.app.run("inspect.measure", json!({})).unwrap()["total"].clone(), told)
    };
    let body = |name: &str| vec![Sel::Body { name: name.into() }];
    for window in ["solid.combine", "solid.mirror", "solid.pattern.rectangular"] {
        let mut h = block_to_copy();
        let (undo, before) = (h.app.session.undo.len(), part(&mut h));
        let pocket = h.app.session.doc.find_feature("Pocket").unwrap().id;
        h.app.start(window);
        h.frames(4);
        if window == "solid.pattern.rectangular" {
            h.step(&json!({"click": {"handle": "dialog:Object Type"}})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:Object Type:Features"}})).unwrap();
        }
        let d = h.app.dialog.as_mut().unwrap();
        match &mut d.kind {
            crate::dialogs::Kind::PatternRect { spacing, .. } => {
                *spacing = "7".into();
                d.inputs[0].items = vec![Sel::Feature { id: pocket }];
                d.inputs[1].items = vec![Sel::Axis { name: "X".into(), feature: None }];
            }
            _ if window == "solid.mirror" => {
                d.inputs[0].items = body("A");
                d.inputs[1].items = vec![Sel::Plane { name: "YZ".into(), feature: None }];
                d.extra.insert("combine".into(), json!(true));
            }
            _ => {
                d.inputs[0].items = body("A");
                d.inputs[1].items = body("B");
            }
        }
        until_previewed(&mut h);
        let cmds = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let ok = built(&h);
        h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
        until_applied(&mut h);
        assert!(h.app.dialog.is_none(), "{window}: {:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        assert_eq!(built(&h), ok, "{window}: OK built it again");
        let made = part(&mut h);
        assert_ne!(made.2, before.2, "{window}: the part changed");
        assert!(made.3.iter().all(|(error, _)| error.is_none()), "{window}: {:?}", made.3);

        let mut by_command = block_to_copy();
        for (command, params) in &cmds {
            by_command.app.session.execute(command, params).unwrap();
        }
        assert_eq!(made, part(&mut by_command), "{window}");

        assert_eq!(h.app.session.undo.len(), undo + 1, "{window}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(part(&mut h), before, "{window}");
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(part(&mut h), made, "{window}");

        let path = h.dir.join("copied.solidcraft");
        h.app.session.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
        let mut opened = Harness::new();
        opened.app.session.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(part(&mut opened), made, "{window}: saved and opened again");
    }
}

/// #27101: a round on a part SMLib's check already refuses (an imported block with an edge off
/// its face) previews, unchecked; OK takes that build, its check refuses it, and the window says
/// exactly what OK says when it builds the round itself.
#[test]
fn ok_refuses_the_previews_round_with_the_words_building_it_gives() {
    if one_core("ok_refuses_the_previews_round_with_the_words_building_it_gives") {
        return;
    }
    let dir = std::env::temp_dir().join(format!("solidcraft-27101-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("block.step");
    std::fs::copy(solidcraft_kernel::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH, &path).unwrap();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.insert_path_with(&path.to_string_lossy(), &Default::default(), false).unwrap();
    let import = h.app.session.doc.features.iter().find(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Import { .. })).unwrap().id;
    h.app.session.model.result(import).and_then(|r| r.import_report.clone()).expect("the import's check").settled().expect("the check ends");
    h.frames(2);
    // Made with the check off: on this part the check refuses a round (its input already fails it).
    h.app.preferences.validation = solidcraft_engine::kernel::Validation::Off;
    h.frames(1);
    h.app.run("solid.fillet", json!({"edges": [[10, 30, 10]], "radius": 1, "body": "Bloco", "name": "Round"})).unwrap();
    h.app.preferences.validation = solidcraft_engine::kernel::Validation::EachFeature;
    h.frames(1);
    edit_round(&mut h, "1.5");
    let ok = built(&h);
    h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
    until_applied(&mut h);
    let refused = h.app.dialog.as_ref().and_then(|d| d.error.clone()).expect("OK is refused");
    assert!(refused.contains("SMLib's check refuses the result"), "{refused}");
    assert_eq!(built(&h), ok, "OK took the preview's round");
    // The same OK without the preview, on an emptied cache, builds the round and refuses it so.
    *h.app.session.model.cache.lock().unwrap() = Default::default();
    assert_eq!(result(&h).err(), Some(refused));
    assert!(built(&h) >= 1, "built without the preview");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Frames until the reply to a request computing off the window thread comes (its worker's
/// answer is in: a few seconds at most).
fn answered(h: &mut Harness, reply: &std::sync::mpsc::Receiver<serde_json::Value>) -> serde_json::Value {
    for _ in 0..3000 {
        h.app.poll_control_jobs(&h.ctx);
        if let Ok(v) = reply.try_recv() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    reply.try_recv().expect("answered")
}

/// #13480: the reported plate must be built beside the window, including adoption of each
/// successive modelled thread. Count evaluations on the window instead of timing frames.
/// Priming reuses feature results while still visiting the timeline. The cumulative
/// recomputed counter counts actual feature builds, unlike Progress::features(), which
/// counts visits even when a primed result supplies the exact geometry.
#[test]
fn four_modelled_plate_threads_do_not_evaluate_on_the_window() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let mut commands = vec![("solid.box", json!({"length": "60", "width": "40", "height": "5"}))];
    for (x, y) in [(15, 10), (45, 10), (15, 30), (45, 30)] {
        commands.push(("solid.hole", json!({"position": [x, y, 5], "diameter": "5"})));
    }
    for (x, y) in [(12.5, 10), (42.5, 10), (12.5, 30), (42.5, 30)] {
        commands.push(("solid.thread", json!({"face": [x, y, 2.5], "designation": "M6", "modeled": true})));
    }
    for (index, (command, params)) in commands.into_iter().enumerate() {
        let built_before = h.app.session.model.recomputed;
        {
            let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
            assert!(req.ticket.take());
            let left = h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App);
            assert!(left.is_none(), "{command} computes beside the window");
            let response = answered(&mut h, &reply);
            assert_eq!(response["ok"], true, "{command}: {response}");
        }
        // Model::evaluate increments recomputed only on a cache/primed miss that builds
        // a feature. Progress counts every timeline visit, so its nonzero count cannot
        // establish window-thread geometry work. No feature needs rebuilding on adoption.
        assert_eq!(h.app.session.model.recomputed, built_before, "{command}: adoption must reuse the worker's geometry");
        assert_eq!(h.app.session.doc.features.len(), index + 1);
    }
    h.step(&json!({"expect": {"bodies": 1}})).unwrap();
}

/// A reply without its times (`ms`, `*_ms`), which differ from one run to the next.
fn untimed(v: &serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    match v {
        Value::Object(o) => {
            Value::Object(o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms")).map(|(k, v)| (k.clone(), untimed(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(untimed).collect()),
        _ => v.clone(),
    }
}

/// An agent checking an assembly sends its readings in one batch: the clearance at a gap, the
/// free occurrences, the centre of mass. Sent alone, each was read on a copy; in a batch they all
/// ran on the window thread, which froze for three to nine minutes on an assembly of about a
/// thousand bodies. They are now answered ahead on a copy, and the window's run of the batch takes
/// those answers: the clearance check says it reused no pair, though a check run here then finds
/// every pair measured (by the copy, whose pair cache the session shares), so the window measured
/// none. The reply, the design and its history are those of the batch run at once on the window
/// thread. The mass properties and the centre of mass sent alone are read on a copy too, and
/// answer as on the window.
#[test]
fn a_batch_that_only_reads_is_answered_beside_the_window() {
    let step = |command: &str, params: serde_json::Value| json!({"command": command, "params": params});
    let clearance = json!({"clearance": 50});
    let request = json!({"commands": [
        step("inspect.clearance", clearance.clone()),
        step("inspect.free_occurrences", json!({})),
        step("inspect.center_of_mass", json!({})),
    ]});
    let send = |h: &mut Harness, method: &str, params: &serde_json::Value| {
        let (req, reply) = crate::control::ControlRequest::new(method, params.clone());
        assert!(req.ticket.take());
        (h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App), reply)
    };

    let (mut h, ..) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let base = h.app.session.doc.clone();
    let (left, reply) = send(&mut h, "engine.batch", &request);
    assert!(left.is_none(), "the batch leaves the window thread");
    assert!(std::sync::Arc::ptr_eq(&base, &h.app.session.doc), "nothing runs while it computes");
    let beside = answered(&mut h, &reply);
    assert_eq!(beside["result"]["completed"], 3, "{beside}");
    let check = &beside["result"]["results"][0];
    let tested = check["pairs_tested"].as_u64().unwrap_or_default();
    assert!(tested > 0, "the clearance check tests pairs: {check}");
    assert_eq!(check["pairs_reused"].as_u64(), Some(0), "measured once, on the copy: {check}");
    let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
    let here = h.app.run("inspect.clearance", clearance).unwrap();
    assert_eq!(here["pairs_reused"].as_u64(), Some(tested), "the window's own check finds every pair measured: {here}");

    let (mut twin, ..) = crate::control::tests::joint_drive_design();
    twin.app.home.open = false;
    twin.app.apply_off_thread = None;
    assert!(*base == *twin.app.session.doc, "the design the batch was sent for");
    let (req, at_once) = send(&mut twin, "engine.batch", &request);
    twin.app.run_control(&twin.ctx, req.expect("runs at once"));
    let at_once = at_once.try_recv().expect("answered at once");
    assert_eq!(untimed(&beside), untimed(&at_once));
    assert!(*doc == *twin.app.session.doc, "the same design");
    assert_eq!(history, twin.app.session.undo.len(), "the same history");

    for command in ["assembly.mass_properties", "inspect.center_of_mass"] {
        let request = json!({"command": command, "params": {}});
        let (probe, _) = crate::control::ControlRequest::new("engine.execute", request.clone());
        assert!(crate::control_job::copy_read_for(&h.app.session, &probe).is_some(), "{command} only reads the design");
        let (left, reply) = send(&mut h, "engine.execute", &request);
        assert!(left.is_none(), "{command} is read on a copy");
        let beside = answered(&mut h, &reply);
        let here = h.app.run(command, json!({})).unwrap();
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{command}");
    }
}

/// With a motion preview active (`drag_preview`), `inspect.center_of_mass` and
/// `assembly.mass_properties` sent alone read the parts where the preview shows them, matching the
/// window.
#[test]
fn center_of_mass_sent_alone_reflects_motion_preview() {
    let send = |h: &mut Harness, method: &str, params: &serde_json::Value| {
        let (req, reply) = crate::control::ControlRequest::new(method, params.clone());
        assert!(req.ticket.take());
        (h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App), reply)
    };
    let (mut h, ..) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;

    let before = h.app.run("inspect.center_of_mass", json!({})).unwrap();
    let occ = h.app.session.doc.occurrences.last().cloned().expect("moving occurrence");
    let mut moved = occ.transform;
    moved[3][0] += 50.0;
    h.app.session.drag_preview =
        Some(solidcraft_engine::DragPreview { design: std::sync::Arc::clone(&h.app.session.doc), moves: [(occ.id, moved)].into_iter().collect() });
    let here_com = h.app.run("inspect.center_of_mass", json!({})).unwrap();
    assert_ne!(untimed(&here_com), untimed(&before), "preview shifted the centre of mass");

    for command in ["inspect.center_of_mass", "assembly.mass_properties"] {
        let request = json!({"command": command, "params": {}});
        let (left, reply) = send(&mut h, "engine.execute", &request);
        assert!(left.is_none(), "{command} is read on a copy");
        let beside = answered(&mut h, &reply);
        let here = h.app.run(command, json!({})).unwrap();
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{command}");
    }
}

/// `inspect.where_used` and `assembly.propagate` read the designs under a folder (a real
/// propagation saves those above the changed one), never the design open here: on a large folder
/// each call held the window thread 14 to 21 s. They run on a copy, answer as they do here, and the
/// copy still leaves the design open here alone.
#[test]
fn where_used_and_propagate_run_beside_the_window() {
    let send = |h: &mut Harness, params: &serde_json::Value| {
        let (req, reply) = crate::control::ControlRequest::new("engine.execute", params.clone());
        assert!(req.ticket.take());
        (h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App), reply)
    };
    let dir = std::env::temp_dir().join(format!("solidcraft-where-used-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (child, sub, master) = (dir.join("child.sc"), dir.join("sub.sc"), dir.join("master.sc"));
    let save = |path: &std::path::Path, id: &str, params: serde_json::Value| {
        let mut s = solidcraft_engine::Session::default();
        s.execute(id, &params).unwrap();
        s.execute("file.save", &json!({"path": path})).unwrap();
    };
    save(&child, "solid.box", json!({"length": 10, "width": 20, "height": 30}));
    save(&sub, "component.insert_design", json!({"path": child}));
    save(&master, "component.insert_design", json!({"path": sub}));
    // The child gets taller; nothing above it knows yet.
    save(&child, "solid.box", json!({"length": 10, "width": 20, "height": 45}));

    let mut h = Harness::new();
    h.app.open_path(&master.to_string_lossy());
    assert!(h.app.session.path.is_some(), "the master is open here");
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let master_before = std::fs::read(&master).unwrap();

    for (command, params) in
        [("inspect.where_used", json!({"path": child, "root": dir})), ("assembly.propagate", json!({"path": child, "root": dir}))]
    {
        let (left, reply) = send(&mut h, &json!({"command": command, "params": params}));
        assert!(left.is_none(), "{command} runs beside the window");
        let beside = answered(&mut h, &reply);
        let here = h.app.run(command, params).unwrap();
        assert_eq!(untimed(&beside["result"]), untimed(&here), "{command}: {beside}");
    }

    let base = h.app.session.doc.clone();
    let (left, reply) = send(&mut h, &json!({"command": "assembly.propagate", "params": {"path": child, "root": dir, "dry_run": false}}));
    assert!(left.is_none(), "a real propagation runs beside the window too");
    let r = answered(&mut h, &reply);
    let steps = r["result"]["steps"].as_array().cloned().unwrap_or_default();
    let statuses: Vec<&str> = steps.iter().map(|step| step["status"].as_str().unwrap_or_default()).collect();
    assert_eq!(statuses, ["updated", "skipped"], "{r}");
    assert!(steps[1]["error"].as_str().is_some_and(|e| e.contains("open in the session")), "{r}");
    assert_eq!(std::fs::read(&master).unwrap(), master_before, "the design open here is not written");
    assert!(*base == *h.app.session.doc, "the design open here is unchanged");
    let _ = std::fs::remove_dir_all(&dir);
}

/// When the first reading of a batch fails on the copy, `ReadAnswers::compute` and the ahead
/// evaluation after it stop right there without running later steps, and the window produces the
/// same failure reply as a synchronous run.
#[test]
fn a_batch_whose_first_reading_fails_stops_copy_work_and_matches_the_window() {
    let step = |command: &str, params: serde_json::Value| json!({"command": command, "params": params});
    let clearance = json!({"clearance": 50});
    let request = json!({"commands": [
        step("inspect.center_of_mass", json!({"bodies": ["NoSuchBody"]})),
        step("inspect.clearance", clearance.clone()),
        step("solid.box", json!({"length": 5, "width": 5, "height": 5})),
    ]});
    let send = |h: &mut Harness, method: &str, params: &serde_json::Value| {
        let (req, reply) = crate::control::ControlRequest::new(method, params.clone());
        assert!(req.ticket.take());
        (h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App), reply)
    };

    let (mut h, ..) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let base = h.app.session.doc.clone();
    let (left, reply) = send(&mut h, "engine.batch", &request);
    assert!(left.is_none(), "the batch leaves the window thread");
    let beside = answered(&mut h, &reply);
    assert_eq!(beside["result"]["completed"], json!(0), "{beside}");
    assert_eq!(beside["result"]["failed"]["index"], json!(0), "{beside}");
    assert_eq!(beside["result"]["failed"]["command"], json!("inspect.center_of_mass"), "{beside}");

    // Neither `ReadAnswers::compute` nor `ahead.evaluate_counting` ran step 1 on the copy, so the
    // shared clearance pair cache stayed cold.
    let here = h.app.run("inspect.clearance", clearance).unwrap();
    let tested = here["pairs_tested"].as_u64().unwrap_or_default();
    assert!(tested > 0, "the clearance check tests pairs: {here}");
    assert_eq!(here["pairs_reused"].as_u64(), Some(0), "copy must not have measured pairs after step 0 failed: {here}");

    let (mut twin, ..) = crate::control::tests::joint_drive_design();
    twin.app.home.open = false;
    twin.app.apply_off_thread = None;
    assert!(*base == *twin.app.session.doc);
    let (req, at_once) = send(&mut twin, "engine.batch", &request);
    twin.app.run_control(&twin.ctx, req.expect("runs at once"));
    let at_once = at_once.try_recv().expect("answered at once");
    assert_eq!(untimed(&beside), untimed(&at_once));
    assert_eq!(h.app.session.undo.len(), twin.app.session.undo.len());
}

/// The readings of an agent's batch, the batch's own checkpoint first: a checkpoint, the free
/// occurrences and the clearance at a gap.
fn readings_batch() -> Vec<serde_json::Value> {
    let step = |command: &str, params: serde_json::Value| json!({"command": command, "params": params});
    vec![step("edit.checkpoint", json!({})), step("inspect.free_occurrences", json!({})), step("inspect.clearance", json!({"clearance": 50}))]
}

/// The mechanism of `joint_drive_design` in a tab behind a new design that is shown, its
/// requests coming over the control channel; `off_thread`: the app computes beside the window.
fn mechanism_behind(off_thread: bool) -> (Harness, std::sync::mpsc::Sender<crate::control::ControlRequest>, String) {
    let (mut h, ..) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = off_thread.then_some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    let document = h.app.session.document_id.clone();
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1), "the mechanism is in the tab behind");
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    (h, tx, document)
}

/// A second agent checks the design of a tab behind the shown one (`document`), with its readings
/// in one batch: unlike a batch on the shown design, its readings ran on the window thread, which
/// froze for every tab and every agent until they were done. They are now answered ahead on a
/// copy as there: the clearance step says it reused no pair, though a check of that tab's design
/// then finds every pair measured (by the copy), so the window measured none. The reply, the
/// design and its history are those of the batch computed at once on the window thread.
#[test]
fn a_batch_of_readings_sent_to_a_tab_behind_is_answered_beside_the_window() {
    let (mut h, tx, document) = mechanism_behind(true);
    let base = h.app.docs.slot(0).unwrap().session.doc.clone();
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"document": document, "commands": readings_batch()}));
    tx.send(req).unwrap();
    h.app.drain_control(&h.ctx);
    let slot = h.app.docs.slot(0).unwrap();
    assert!(slot.jobs.chat_jobs.job.is_some(), "the batch leaves the window thread");
    assert!(std::sync::Arc::ptr_eq(&base, &slot.session.doc), "nothing runs while it computes");
    let beside = answered(&mut h, &reply);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 3, "{beside}");
    let check = &beside["result"]["results"][2];
    let tested = check["pairs_tested"].as_u64().unwrap_or_default();
    assert!(tested > 0, "the clearance check tests pairs: {check}");
    assert_eq!(check["pairs_reused"].as_u64(), Some(0), "measured once, on the copy: {check}");
    assert_eq!(h.app.docs.active, 1, "the shown design stays shown");
    let slot = h.app.docs.slot_mut(0).unwrap();
    let (doc, history) = (slot.session.doc.clone(), slot.session.undo.len());
    let here = slot.session.execute("inspect.clearance", &json!({"clearance": 50})).unwrap();
    assert_eq!(here["pairs_reused"].as_u64(), Some(tested), "the tab's own check finds every pair measured: {here}");

    let (mut twin, tx, document) = mechanism_behind(false);
    assert!(*base == *twin.app.docs.slot(0).unwrap().session.doc, "the design the batch was sent for");
    let (req, at_once) = crate::control::ControlRequest::new("engine.batch", json!({"document": document, "commands": readings_batch()}));
    tx.send(req).unwrap();
    twin.app.drain_control(&twin.ctx);
    let at_once = at_once.try_recv().expect("answered at once");
    assert_eq!(untimed(&beside["result"]), untimed(&at_once["result"]));
    let slot = twin.app.docs.slot(0).unwrap();
    assert!(*doc == *slot.session.doc, "the same design");
    assert_eq!(history, slot.session.undo.len(), "the same history");
}

/// A batch of readings with its times asked for (`flag`: `timings` or `profile`), in the design
/// of [`crate::control::tests::joint_drive_design`]: a sweep of the arm (`sweep`), then the
/// clearance at a gap.
fn timed_readings(sweep: serde_json::Value, flag: &str) -> serde_json::Value {
    let step = |command: &str, params: serde_json::Value| json!({"command": command, "params": params});
    let mut request = json!({"commands": [
        step("inspect.sweep_clearance", sweep),
        step("inspect.clearance", json!({"clearance": 50})),
    ]});
    request[flag] = json!(true);
    request
}

/// Whether a timed batch's `total_ms` is at least the sum of its rows' `ms` (to their rounding).
fn counts_every_row(v: &serde_json::Value) -> bool {
    let sum: f64 = v["result"]["timings"].as_array().into_iter().flatten().filter_map(|row| row["ms"].as_f64()).sum();
    v["result"]["total_ms"].as_f64().is_some_and(|total| total + 0.01 >= sum)
}

/// A timed batch's reply without its timing rows, and those rows' steps (`index`, `command`).
fn without_rows(v: &serde_json::Value) -> (serde_json::Value, Vec<serde_json::Value>) {
    let mut v = v.clone();
    let rows = v["result"].as_object_mut().and_then(|o| o.remove("timings")).and_then(|rows| rows.as_array().cloned()).unwrap_or_default();
    (untimed(&v), rows.iter().map(|row| json!([row["index"], row["command"]])).collect())
}

/// An agent looking for its slow steps sends its readings with `"timings": true` (or `profile`):
/// such a batch of one `inspect.sweep_clearance` ran on the window thread, and held it for ten
/// minutes on a large assembly (#32483), while the same batch without times was answered on a
/// copy. Its readings are now answered ahead on a copy too: the batch leaves the window thread,
/// the clearance check says it reused no pair, though a check run here then finds every pair
/// measured (by the copy), so the window measured none; each reading's timing row is the copy's
/// time, which `total_ms` counts. The reply but for its times, the design and its history are
/// those of the batch run at once on the window thread.
#[test]
fn a_timed_batch_of_readings_is_answered_beside_the_window() {
    for flag in ["timings", "profile"] {
        let send = |h: &mut Harness, request: &serde_json::Value| {
            let (req, reply) = crate::control::ControlRequest::new("engine.batch", request.clone());
            assert!(req.ticket.take());
            (h.app.offload_control_into(&h.ctx, req, crate::control_job::JobTarget::App), reply)
        };
        let (mut h, arm, _) = crate::control::tests::joint_drive_design();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let request = timed_readings(json!({"occurrence": "Arm:1", "joint": arm, "from": 0, "to": 90, "step": 30}), flag);
        let base = h.app.session.doc.clone();
        let (left, reply) = send(&mut h, &request);
        assert!(left.is_none(), "{flag}: the batch leaves the window thread");
        assert!(std::sync::Arc::ptr_eq(&base, &h.app.session.doc), "{flag}: nothing runs while it computes");
        let beside = answered(&mut h, &reply);
        assert_eq!(beside["result"]["completed"], 2, "{flag}: {beside}");
        let check = &beside["result"]["results"][1];
        let tested = check["pairs_tested"].as_u64().unwrap_or_default();
        assert!(tested > 0, "{flag}: the clearance check tests pairs: {check}");
        assert_eq!(check["pairs_reused"].as_u64(), Some(0), "{flag}: measured once, on the copy: {check}");
        let rows = beside["result"]["timings"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 2, "{flag}: {beside}");
        for row in &rows {
            assert!(row["ms"].as_f64().is_some_and(|ms| ms >= 0.0), "{flag}: {row}");
            assert_eq!(row["profile"].is_object(), flag == "profile", "{flag}: {row}");
        }
        assert!(counts_every_row(&beside), "{flag}: total_ms counts the copy's time too: {beside}");
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let here = h.app.run("inspect.clearance", json!({"clearance": 50})).unwrap();
        assert_eq!(here["pairs_reused"].as_u64(), Some(tested), "{flag}: the window's own check finds every pair measured: {here}");

        let (mut twin, ..) = crate::control::tests::joint_drive_design();
        twin.app.home.open = false;
        twin.app.apply_off_thread = None;
        assert!(*base == *twin.app.session.doc, "the design the batch was sent for");
        let (req, at_once) = send(&mut twin, &request);
        twin.app.run_control(&twin.ctx, req.expect("runs at once"));
        let at_once = at_once.try_recv().expect("answered at once");
        assert_eq!(without_rows(&beside), without_rows(&at_once), "{flag}");
        assert!(*doc == *twin.app.session.doc, "{flag}: the same design");
        assert_eq!(history, twin.app.session.undo.len(), "{flag}: the same history");
    }
}

/// The same timed batch of readings sent to a tab behind the shown one is answered beside the
/// window too, as there.
#[test]
fn a_timed_batch_of_readings_sent_to_a_tab_behind_is_answered_beside_the_window() {
    let (mut h, tx, document) = mechanism_behind(true);
    let base = h.app.docs.slot(0).unwrap().session.doc.clone();
    let arm = base.assembly.joints[0].id;
    let request = |document: &str| {
        let sweep = json!({"occurrence": "Arm:1", "joint": arm, "from": 0, "to": 90, "step": 30});
        let mut request = timed_readings(sweep, "timings");
        request["document"] = json!(document);
        request
    };
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", request(&document));
    tx.send(req).unwrap();
    h.app.drain_control(&h.ctx);
    let slot = h.app.docs.slot(0).unwrap();
    assert!(slot.jobs.chat_jobs.job.is_some(), "the batch leaves the window thread");
    assert!(std::sync::Arc::ptr_eq(&base, &slot.session.doc), "nothing runs while it computes");
    let beside = answered(&mut h, &reply);
    assert_eq!(beside["ok"], true, "{beside}");
    assert_eq!(beside["result"]["completed"], 2, "{beside}");
    let check = &beside["result"]["results"][1];
    let tested = check["pairs_tested"].as_u64().unwrap_or_default();
    assert!(tested > 0, "the clearance check tests pairs: {check}");
    assert_eq!(check["pairs_reused"].as_u64(), Some(0), "measured once, on the copy: {check}");
    assert_eq!(beside["result"]["timings"].as_array().map(Vec::len), Some(2), "{beside}");
    assert!(counts_every_row(&beside), "total_ms counts the copy's time too: {beside}");
    let slot = h.app.docs.slot_mut(0).unwrap();
    let (doc, history) = (slot.session.doc.clone(), slot.session.undo.len());
    let here = slot.session.execute("inspect.clearance", &json!({"clearance": 50})).unwrap();
    assert_eq!(here["pairs_reused"].as_u64(), Some(tested), "the tab's own check finds every pair measured: {here}");

    let (mut twin, tx, document) = mechanism_behind(false);
    assert!(*base == *twin.app.docs.slot(0).unwrap().session.doc, "the design the batch was sent for");
    let (req, at_once) = crate::control::ControlRequest::new("engine.batch", request(&document));
    tx.send(req).unwrap();
    twin.app.drain_control(&twin.ctx);
    let at_once = at_once.try_recv().expect("answered at once");
    assert_eq!(without_rows(&beside), without_rows(&at_once));
    let slot = twin.app.docs.slot(0).unwrap();
    assert!(*doc == *slot.session.doc, "the same design");
    assert_eq!(history, slot.session.undo.len(), "the same history");
}

/// With the agent cursor shown, a batch the pointer acts out had only its design changes
/// computed ahead: the readings it starts with ran on the window thread once the pointer was
/// there. They are now answered ahead on a copy, as with the pointer hidden, and the reply is the
/// one the batch gives computed at once on the window thread.
#[test]
fn a_batch_of_readings_the_agent_cursor_acts_out_is_answered_beside_the_window() {
    let batch = || {
        let mut steps = readings_batch();
        steps.push(json!({"command": "solid.box", "params": {"corner": [0, 40, 0], "length": 5, "width": 5, "height": 5}}));
        json!({"commands": steps})
    };
    let (mut h, ..) = crate::control::tests::joint_drive_design();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    h.app.ui.agent_cursor = crate::agent_cursor::Settings { show: true, speed: crate::agent_cursor::Speed::Times(5.0), follow_camera: false };
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    h.frames(2);
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", batch());
    tx.send(req).unwrap();
    h.frames(1);
    assert!(h.app.agent.busy(), "the pointer acts the batch out");
    let mut acted = None;
    for _ in 0..1000 {
        if let Ok(v) = reply.try_recv() {
            acted = Some(v);
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    let acted = acted.expect("answered");
    assert_eq!(acted["ok"], true, "{acted}");
    assert_eq!(acted["result"]["completed"], 4, "{acted}");
    let check = &acted["result"]["results"][2];
    assert!(check["pairs_tested"].as_u64().unwrap_or_default() > 0, "the clearance check tests pairs: {check}");
    assert_eq!(check["pairs_reused"].as_u64(), Some(0), "measured once, on the copy: {check}");

    let (mut twin, ..) = crate::control::tests::joint_drive_design();
    twin.app.home.open = false;
    twin.app.apply_off_thread = None;
    let (req, at_once) = crate::control::ControlRequest::new("engine.batch", batch());
    assert!(req.ticket.take());
    twin.app.run_control(&twin.ctx, req);
    let at_once = at_once.try_recv().expect("answered at once");
    assert_eq!(untimed(&acted["result"]), untimed(&at_once["result"]));
    assert!(*h.app.session.doc == *twin.app.session.doc, "the same design");
    assert_eq!(h.app.session.undo.len(), twin.app.session.undo.len(), "the same history");
}

/// An agent's `engine.batch` sent through the control channel, run as `run_control` runs it: at
/// once on the window thread in a headless app (`apply_off_thread` unset), otherwise with the save
/// it ends with written on the save worker, as that save sent alone is (#29137). Its reply.
fn batch_ending_with_a_save(h: &mut Harness, steps: serde_json::Value, off_thread: bool) -> serde_json::Value {
    h.app.apply_off_thread = off_thread.then_some(Duration::ZERO);
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"commands": steps, "param_check": "warn"}));
    h.app.run_control(&h.ctx, req);
    if off_thread {
        // The steps before the save ran here. The save is under way on the worker, and only the
        // window's tick takes it up and answers the batch.
        assert_eq!(h.app.saving.as_ref().map(crate::save_job::Saving::command), Some("file.save"), "the save is written on the worker");
        assert!(reply.try_recv().is_err(), "answered once the save is taken up");
        crate::save_job::tick(&mut h.app, true);
    }
    assert!(h.app.saving.is_none());
    reply.try_recv().expect("the batch is answered")
}

/// A batch's reply, status line (text, error) and last echo, and whether the design is unsaved,
/// with the file it saved to written `<file>`.
type LeftByBatch = (serde_json::Value, Option<(String, bool)>, Option<String>, bool);

fn left_by_batch(h: &Harness, reply: &serde_json::Value, path: &std::path::Path) -> LeftByBatch {
    let path = path.to_string_lossy();
    let named = |text: &str| text.replace(path.as_ref(), "<file>");
    let mut reply = reply.clone();
    if let Some(save) = reply.pointer_mut("/result/results/1")
        && save.get("path").and_then(serde_json::Value::as_str) == Some(path.as_ref())
    {
        save["path"] = json!("<file>");
    }
    if let Some(err) = reply.pointer_mut("/result/failed/error")
        && let Some(s) = err.as_str()
    {
        *err = json!(named(s));
    }
    let status = h.app.status.as_ref().map(|(text, _, error)| (named(text), *error));
    (reply, status, h.app.session.log.last().map(|line| named(line)), h.app.session.is_dirty())
}

/// The entries of two `.sc` files that differ, apart from the saved model's manifest
/// (`cache/model.json`), which two saves by the same path already write differently (#28896).
/// Both files have the same entries.
fn sc_entries_differing(a: &std::path::Path, b: &std::path::Path) -> Vec<String> {
    use std::io::Read as _;
    let entries = |path: &std::path::Path| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (name, bytes)
            })
            .collect::<std::collections::BTreeMap<String, Vec<u8>>>()
    };
    let (a, b) = (entries(a), entries(b));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "the same entries");
    a.iter().filter(|(name, bytes)| name.as_str() != "cache/model.json" && b.get(*name) != Some(*bytes)).map(|(name, _)| name.clone()).collect()
}

/// An agent's batch that sets the design's properties and then saves it held the window while
/// the file was written, 3.5 to 4.7 s on a large assembly: a `file.save` sent alone is written on
/// the save worker (#29137), but one ending a batch was written on the window thread. The steps
/// before the save still run here; the save is now written on the worker, and the batch is
/// answered once it is taken up, with the reply, file, design, history, echo and status line of
/// the batch run at once on the window thread.
#[test]
fn a_batch_ending_with_a_save_writes_it_on_the_save_worker() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.agent_off_thread = true;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let file = |h: &Harness, folder: &str| {
        let dir = h.dir.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("Plate.sc")
    };
    // The design gets its name and a file; each batch below writes it again to another file.
    h.app.run("file.save", json!({"path": file(&h, "first")})).unwrap();
    let steps = |path: &std::path::Path| {
        json!([
            {"command": "document.metadata.set", "params": {"values": {"part_number": "P-100"}}},
            {"command": "file.save", "params": {"path": path}},
        ])
    };
    let (worker_file, here_file) = (file(&h, "worker"), file(&h, "here"));
    let worker = batch_ending_with_a_save(&mut h, steps(&worker_file), true);
    let worker_left = left_by_batch(&h, &worker, &worker_file);
    assert_eq!(h.app.session.path.as_deref(), worker_file.to_str());
    let (doc, history) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    // The same batch from the same design, at once on the window thread.
    h.app.run("edit.undo", json!({})).unwrap();
    let here = batch_ending_with_a_save(&mut h, steps(&here_file), false);
    let here_left = left_by_batch(&h, &here, &here_file);
    assert_eq!(worker["ok"], true, "{worker}");
    assert_eq!(worker["result"]["completed"], 2, "{worker}");
    assert_eq!(worker["param_check"], "warn", "{worker}");
    assert_eq!(worker_left, here_left);
    assert!(!worker_left.3, "saved");
    assert_eq!(h.app.session.doc.to_json(), doc);
    assert_eq!(h.app.session.undo.len(), history);
    assert_eq!(sc_entries_differing(&worker_file, &here_file), Vec::<String>::new());
}

/// A batch whose save, written on the save worker, fails answers as the batch run at once on the
/// window thread: failed at the save's step, its design back at the batch's checkpoint, nothing
/// written, and the same status line and echo.
#[test]
fn a_batch_whose_save_fails_on_the_save_worker_rolls_back_as_on_the_window_thread() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.agent_off_thread = true;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let bad = h.dir.join("missing").join("Plate.sc");
    let steps = json!([
        {"command": "document.metadata.set", "params": {"values": {"part_number": "P-100"}}},
        {"command": "file.save", "params": {"path": bad}},
    ]);
    let here = batch_ending_with_a_save(&mut h, steps.clone(), false);
    let here_left = left_by_batch(&h, &here, &bad);
    let (doc, history) = (h.app.session.doc.to_json(), h.app.session.undo.len());
    h.app.status = None;
    let worker = batch_ending_with_a_save(&mut h, steps, true);
    assert_eq!(worker["result"]["failed"]["index"], 1, "{worker}");
    assert_eq!(worker["result"]["rolled_back"], true, "{worker}");
    assert_eq!(left_by_batch(&h, &worker, &bad), here_left);
    assert!(here_left.1.as_ref().is_some_and(|(_, error)| *error), "{here_left:?}");
    assert_eq!(h.app.session.doc.to_json(), doc, "back at the checkpoint, as at once");
    assert_eq!(h.app.session.undo.len(), history);
    assert!(!bad.exists());
}

/// A batch that starts a new design over unsaved work runs in a tab of its own (#42238). When the save
/// it ends with fails on the worker, that tab closes and the unsaved design is shown as it was. (No other
/// tab can be shown while a save is under way.) What someone did in the new design by then is
/// kept: nothing is taken back, and the reply says so.
#[test]
fn a_new_design_whose_save_fails_leaves_the_unsaved_one_as_it_was() {
    let boxed = json!({"length": 10, "width": 10, "height": 10});
    for case in ["left alone", "worked on"] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_off_thread = true;
        h.app.run("file.new", json!({"new_tab": true})).unwrap();
        h.app.run("solid.box", boxed.clone()).unwrap();
        let (kept, history) = (h.app.session.document_id.clone(), crate::control::tests::undo_list(&h.app.session));
        let tabs = h.app.docs.count();
        h.app.apply_off_thread = Some(Duration::ZERO);
        let steps = json!([
            {"command": "file.new", "params": {}},
            {"command": "solid.box", "params": boxed},
            {"command": "file.save", "params": {"path": h.dir.join("missing").join("Plate.sc")}},
        ]);
        let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"commands": steps}));
        h.app.run_control(&h.ctx, req);
        assert!(h.app.saving.is_some() && reply.try_recv().is_err(), "{case}: the save is under way");
        assert_eq!(h.app.docs.count(), tabs + 1, "{case}");
        let made = h.app.session.document_id.clone();
        if case == "worked on" {
            h.app.session.execute("solid.box", &boxed).unwrap();
        }
        crate::save_job::tick(&mut h.app, true);
        let reply = reply.try_recv().expect("the batch is answered");
        assert_eq!(reply["result"]["failed"]["index"], 2, "{case}: {reply}");
        if case == "worked on" {
            assert_eq!(reply["result"]["rolled_back"], false, "{reply}");
            assert!(reply["result"]["note"].as_str().is_some_and(|note| note.contains("stays open")), "{reply}");
            assert_eq!(reply["result"]["kept_open"]["document_id"], json!(kept), "{reply}");
            assert_eq!((h.app.docs.count(), &h.app.session.document_id), (tabs + 1, &made), "{reply}");
            assert_eq!(h.app.session.doc.features.len(), 2, "{reply}");
            continue;
        }
        assert_eq!(reply["result"]["rolled_back"], true, "{case}: {reply}");
        assert_eq!(h.app.docs.count(), tabs, "{case}: the batch's tab is gone");
        assert_eq!(h.app.session.document_id, kept, "{case}: {reply}");
        assert!(h.app.session.is_dirty() && h.app.session.doc.features.len() == 1, "{case}: {reply}");
        assert_eq!(crate::control::tests::undo_list(&h.app.session), history, "{case}: {reply}");
    }
}

/// A dry run that starts a new design over unsaved work and ends with a save written on the worker leaves
/// no tab behind either, and says it was discarded, as one saved at once does. A tab someone worked
/// on in the meantime stays.
#[test]
fn a_dry_run_that_ends_in_a_save_closes_its_tab() {
    let boxed = json!({"length": 10, "width": 10, "height": 10});
    for worked_on in [false, true] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.agent_off_thread = true;
        h.app.run("solid.box", boxed.clone()).unwrap();
        let kept = h.app.session.document_id.clone();
        h.app.apply_off_thread = Some(Duration::ZERO);
        let steps = json!([
            {"command": "file.new", "params": {}},
            {"command": "solid.box", "params": boxed},
            {"command": "file.save", "params": {"path": h.dir.join("Dry.sc")}},
        ]);
        let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"commands": steps, "discard": true}));
        h.app.run_control(&h.ctx, req);
        assert!(h.app.saving.is_some() && reply.try_recv().is_err(), "the save is under way");
        if worked_on {
            h.app.session.execute("solid.box", &boxed).unwrap();
        }
        crate::save_job::tick(&mut h.app, true);
        let reply = reply.try_recv().expect("the batch is answered");
        assert_eq!(reply["result"]["discarded"] == true, !worked_on, "{reply}");
        assert_eq!((h.app.docs.count(), h.app.session.document_id == kept), if worked_on { (2, false) } else { (1, true) }, "{reply}");
    }
}

#[test]
fn a_batch_save_preserves_design_also_export_and_error_as_on_window_thread() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.agent_off_thread = true;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.app.run("document.metadata.set", json!({"key": "also_export", "value": ["stl"]})).unwrap();
    let file = |h: &Harness, folder: &str| {
        let dir = h.dir.join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("Plate.sc")
    };
    h.app.run("file.save", json!({"path": file(&h, "first")})).unwrap();
    let steps = |path: &std::path::Path| {
        json!([
            {"command": "document.metadata.set", "params": {"values": {"part_number": "P-101"}}},
            {"command": "file.save", "params": {"path": path}},
        ])
    };
    let (worker_file, here_file) = (file(&h, "worker"), file(&h, "here"));
    let worker = batch_ending_with_a_save(&mut h, steps(&worker_file), true);
    assert!(h.app.also_exports.is_empty(), "worker batch must write also_export inline, not start after_save twice");
    assert!(worker_file.with_extension("stl").is_file(), "STL export must exist when batch save answers");
    h.app.run("edit.undo", json!({})).unwrap();
    let here = batch_ending_with_a_save(&mut h, steps(&here_file), false);

    let norm_export = |v: &serde_json::Value, dir: &std::path::Path| -> serde_json::Value {
        let unquote = |p: std::path::PathBuf| {
            let j = serde_json::to_string(&p).unwrap();
            j[1..j.len() - 1].to_string()
        };
        let s = v.to_string().replace(&unquote(dir.join("Plate.sc")), "<sc>").replace(&unquote(dir.join("Plate.stl")), "<stl>");
        let mut v: serde_json::Value = serde_json::from_str(&s).unwrap();
        // The design file's own size: its picture is drawn by the renderer of the whole process,
        // which another test may have swapped between the two saves (#41382).
        let bytes = v.as_object_mut().and_then(|v| v.remove("bytes"));
        assert!(bytes.is_some_and(|bytes| bytes.as_u64() > Some(0)), "{s}");
        v
    };
    let w_save = &worker["result"]["results"][1];
    let h_save = &here["result"]["results"][1];
    assert!(w_save["also_exported"].as_array().is_some_and(|a| !a.is_empty()), "{worker}");
    assert_eq!(norm_export(w_save, worker_file.parent().unwrap()), norm_export(h_save, here_file.parent().unwrap()));

    // Directory blocking the STL export path reports `also_exported[0].error` identically to inline.
    let worker_bad = file(&h, "worker_bad");
    std::fs::create_dir_all(worker_bad.with_extension("stl")).unwrap();
    let here_bad = file(&h, "here_bad");
    std::fs::create_dir_all(here_bad.with_extension("stl")).unwrap();
    let wb_reply = batch_ending_with_a_save(&mut h, steps(&worker_bad), true);
    h.app.run("edit.undo", json!({})).unwrap();
    let hb_reply = batch_ending_with_a_save(&mut h, steps(&here_bad), false);
    assert!(wb_reply["result"]["results"][1]["also_exported"][0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{wb_reply}");
    assert_eq!(
        norm_export(&wb_reply["result"]["results"][1], worker_bad.parent().unwrap()),
        norm_export(&hb_reply["result"]["results"][1], here_bad.parent().unwrap()),
    );
}

#[test]
fn a_batch_whose_save_fails_rolls_back_even_when_file_load_is_queued() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.preferences.agent_off_thread = true;
    h.app.preferences.file_operations_wait = true;
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    let other_file = h.dir.join("other.sc");
    h.app.run("file.save", json!({"path": other_file})).unwrap();
    let before_doc = h.app.session.doc.to_json();
    let before_history = h.app.session.undo.len();

    let bad = h.dir.join("missing").join("Plate.sc");
    let steps = json!([
        {"command": "document.metadata.set", "params": {"values": {"part_number": "P-202"}}},
        {"command": "file.save", "params": {"path": bad}},
    ]);
    h.app.apply_off_thread = Some(Duration::ZERO);
    let (req, reply) = crate::control::ControlRequest::new("engine.batch", json!({"commands": steps}));
    h.app.run_control(&h.ctx, req);
    assert!(h.app.saving.is_some());

    // Queue a file load while the batch's save is in flight (`file_operations_wait` holds it).
    crate::file_load::begin(&mut h.app, other_file.to_str().unwrap(), false);
    assert!(h.app.file_load.busy(), "load queued while save is in flight");

    crate::save_job::tick(&mut h.app, true);
    let got = reply.try_recv().expect("batch answers after save fails");
    assert_eq!(got["result"]["rolled_back"], json!(true), "{got}");
    assert_eq!(h.app.session.doc.to_json(), before_doc);
    assert_eq!(h.app.session.undo.len(), before_history);
    assert!(h.app.file_load.busy(), "queued load stays queued after rollback");
}

/// A model render (`ui.render`) of the active design, with its bodies labelled or not or hidden
/// for that picture only, and of a design in a background tab: the desktop app draws it beside
/// the window. The frames that take it answer nothing, the render waiting beside the window; its
/// answer, once in, is the one the window gave drawing it itself, and so is its picture.
#[test]
fn a_model_render_is_drawn_beside_the_window_as_the_window_drew_it() {
    use std::sync::{Arc, Mutex};

    use serde_json::Value;

    use crate::control::ControlRequest;

    crate::gpu::install_cpu_picture_renderer();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.settle_feature_checks(true);
    h.frames(1);
    let design = h.app.session.document_id.clone();
    let undo = h.app.session.undo.len();
    let dir = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-render-beside-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    // The reply without the file it names.
    let unnamed = |mut v: Value| {
        if let Some(r) = v.get_mut("result").and_then(Value::as_object_mut) {
            r.remove("path");
        }
        if let Some(o) = v.as_object_mut() {
            o.remove("path");
        }
        v
    };
    // Other tests install their renderers for the whole process: a case drawn by two is drawn again.
    let renderer = || solidcraft_engine::capture::installed().map(|r| Arc::as_ptr(&r).cast::<()>().addr());
    let cases = [
        ("active", json!({})),
        ("labelled", json!({"labels": "bodies"})),
        ("hidden", json!({"hide": ["Body1"]})),
        ("background", json!({"document": design})),
    ];
    for (case, extra) in cases {
        if case == "background" {
            crate::documents::new_tab(&mut h.app);
            h.frames(1);
            assert_ne!(h.app.session.document_id, design);
        }
        let ask = |name: &str| {
            let mut p = json!({"path": dir.join(format!("{case}-{name}.png")).to_string_lossy(), "width": 32, "height": 32});
            for (k, v) in extra.as_object().into_iter().flatten() {
                p[k.as_str()] = v.clone();
            }
            p
        };
        for attempt in 0.. {
            let drawn_by = renderer();
            // Drawn on the window's thread, in the frame that takes it, as before.
            h.app.apply_off_thread = None;
            h.app.apply_gate = None;
            let (req, reply) = ControlRequest::new("ui.render", ask("here"));
            tx.send(req).unwrap();
            h.frames(1);
            let here = reply.try_recv().unwrap_or_else(|_| panic!("{case}: not answered in the frame"));
            // The desktop app, the render held beside the window until the test lets it go on.
            h.app.apply_off_thread = Some(Duration::ZERO);
            let (go_on, gate) = std::sync::mpsc::channel();
            h.app.apply_gate = Some(Arc::new(Mutex::new(gate)));
            let (req, reply) = ControlRequest::new("ui.render", ask("beside"));
            tx.send(req).unwrap();
            h.frames(2);
            assert!(reply.try_recv().is_err(), "{case}: the window drew the render itself");
            let waiting = h.app.control_answering.len() + h.app.docs.background_slots().map(|s| s.jobs.chat_jobs.answering.len()).sum::<usize>();
            assert_eq!(waiting, 1, "{case}: the render waits beside the window");
            go_on.send(()).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            let beside = loop {
                h.frames(1);
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                assert!(std::time::Instant::now() < deadline, "{case}: no answer from beside the window");
                std::thread::sleep(Duration::from_millis(5));
            };
            h.app.apply_gate = None;
            if renderer() != drawn_by && attempt < 5 {
                continue;
            }
            assert_eq!(here["ok"], true, "{case}: {here}");
            assert_eq!(beside["ok"], true, "{case}: {beside}");
            assert_eq!(unnamed(beside.clone()), unnamed(here.clone()), "{case}: another answer beside the window");
            let picture = |name: &str| std::fs::read(dir.join(format!("{case}-{name}.png"))).unwrap();
            assert!(picture("beside") == picture("here"), "{case}: another picture beside the window");
            break;
        }
        if case == "hidden" {
            // Left out of that picture only: the design still shows it, with no undo step.
            let picture = |case: &str| std::fs::read(dir.join(format!("{case}-here.png"))).unwrap();
            assert!(picture("hidden") != picture("active"), "the hidden body is drawn");
            assert!(h.app.session.body_visible("Body1") && h.app.session.undo.len() == undo, "{:?}", h.app.session.visibility.hidden_bodies);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The answer of a model render (`ui.render`) of a small box at `width` × `height`.
fn model_render_answer(width: f64, height: f64) -> serde_json::Value {
    use crate::control::ControlRequest;

    crate::gpu::install_cpu_picture_renderer();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.settle_feature_checks(true);
    h.frames(1);
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    let (req, reply) = ControlRequest::new("ui.render", json!({"width": width, "height": height}));
    tx.send(req).unwrap();
    h.frames(1);
    let answer = reply.try_recv().unwrap_or_else(|_| panic!("{width}x{height}: not answered in the frame"));
    assert_eq!(answer["ok"], true, "{width}x{height}: {answer}");
    answer["result"].clone()
}

fn render_size(reply: &serde_json::Value) -> (Option<u64>, Option<u64>) {
    (reply["width"].as_u64(), reply["height"].as_u64())
}

fn render_warns_of(reply: &serde_json::Value, text: &str) -> bool {
    reply["warning"].as_str().is_some_and(|w| w.contains(text))
}

/// A model render (`ui.render`) says the size it drew: a side outside 16..8192 is drawn at the
/// nearest limit and the reply's `width` and `height` say so, and its `warning` names the side.
#[test]
fn a_model_render_reports_its_clamped_width() {
    let reply = model_render_answer(100_000.0, 24.0);
    assert_eq!(render_size(&reply), (Some(8192), Some(24)), "{reply}");
}

#[test]
fn a_model_render_reports_its_clamped_height() {
    let reply = model_render_answer(32.0, 3.0);
    assert_eq!(render_size(&reply), (Some(32), Some(16)), "{reply}");
}

#[test]
fn a_model_render_warns_of_a_clamped_width() {
    let reply = model_render_answer(100_000.0, 24.0);
    assert!(render_warns_of(&reply, "`width` 100000"), "{reply}");
    assert!(!render_warns_of(&reply, "`height`"), "{reply}");
}

#[test]
fn a_model_render_warns_of_a_clamped_height() {
    let reply = model_render_answer(32.0, 3.0);
    assert!(render_warns_of(&reply, "`height` 3"), "{reply}");
    assert!(!render_warns_of(&reply, "`width`"), "{reply}");
}

#[test]
fn a_model_render_inside_the_limits_reports_its_own_size_without_a_clamp_warning() {
    let reply = model_render_answer(48.0, 32.0);
    assert_eq!(render_size(&reply), (Some(48), Some(32)), "{reply}");
    assert!(!render_warns_of(&reply, "`width`") && !render_warns_of(&reply, "`height`"), "{reply}");
}

/// Cancelling a `ui.render` waiting beside the window (active design or background tab): when the
/// request names a `path`, the stopped reply warns that its file may still be written; without a
/// `path`, it reports that nothing was applied.
#[test]
fn a_cancelled_gated_model_render_with_path_says_file_may_be_written() {
    use std::sync::{Arc, Mutex};

    use crate::control::ControlRequest;
    use crate::control_job::Cancel;

    crate::gpu::install_cpu_picture_renderer();
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
    h.app.session.settle_feature_checks(true);
    h.frames(1);
    let design = h.app.session.document_id.clone();
    let dir = h.dir.join("render-beside-cancel");
    std::fs::create_dir_all(&dir).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);
    h.app.apply_off_thread = Some(Duration::ZERO);
    for (case, writes_file, params) in [
        ("active-path", true, json!({"path": dir.join("active.png").to_string_lossy(), "width": 32, "height": 32})),
        ("active-inline", false, json!({"width": 32, "height": 32})),
        ("background-path", true, json!({"document": design, "path": dir.join("background.png").to_string_lossy(), "width": 32, "height": 32})),
        ("background-inline", false, json!({"document": design, "width": 32, "height": 32})),
    ] {
        if case == "background-path" {
            crate::documents::new_tab(&mut h.app);
            h.frames(1);
            assert_ne!(h.app.session.document_id, design);
        }
        let (go_on, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(Mutex::new(gate)));
        let (req, reply) = ControlRequest::new("ui.render", params);
        let ticket = req.ticket.clone();
        tx.send(req).unwrap();
        h.frames(2);
        assert!(reply.try_recv().is_err(), "{case}: the window drew the render itself");
        let waiting = h.app.control_answering.len() + h.app.docs.background_slots().map(|s| s.jobs.chat_jobs.answering.len()).sum::<usize>();
        assert_eq!(waiting, 1, "{case}: the render waits beside the window");
        assert_eq!(ticket.cancel(), Cancel::Stopped { writes_file }, "{case}: ticket cancel");
        h.frames(1);
        let stopped = reply.try_recv().unwrap_or_else(|_| panic!("{case}: cancelled render was not answered"));
        assert_eq!(stopped["ok"], false, "{case}: {stopped}");
        assert_eq!(stopped["stopped"], true, "{case}: {stopped}");
        let err = stopped["error"].as_str().unwrap_or("");
        if writes_file {
            assert!(err.contains("file may still be written"), "{case}: {stopped}");
            assert!(!err.contains("nothing was applied"), "{case}: {stopped}");
        } else {
            assert!(err.contains("nothing was applied"), "{case}: {stopped}");
            assert!(!err.contains("file may still be written"), "{case}: {stopped}");
        }
        let _ = go_on.send(());
        h.app.apply_gate = None;
    }
}

/// Frames until nothing computes off the window thread (a few seconds at most).
fn until_computed(h: &mut Harness) {
    for _ in 0..1000 {
        if h.app.computing_since().is_none() {
            break;
        }
        h.frames(1);
        std::thread::sleep(Duration::from_millis(10));
    }
    h.frames(1);
}

/// Ticket 7072: a kernel switch (Preferences' Kernel) builds the shown design again off the
/// window thread, as Compute All does, so a kernel that never answers leaves the window working:
/// the switch returns with the rebuild computing and the window's model as it was, and the
/// design is built anew once it is in. The design in another tab is not built on the window
/// thread either: it is built anew, off the window thread, when it is next shown.
#[test]
fn a_kernel_switch_builds_the_designs_again_off_the_window_thread() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
    h.frames(1);
    let tab_a = h.app.docs.current_tab();
    crate::documents::new_tab(&mut h.app);
    h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 10})).unwrap();
    h.frames(1);
    let shown = h.app.session.model.state();
    let hidden = slot(&mut h, tab_a).session.model.state();
    let hidden_evaluations = slot(&mut h, tab_a).session.evaluation_count();

    crate::prefs::rebuild_open_designs(&mut h.app);
    assert!(std::sync::Arc::ptr_eq(&shown, &h.app.session.model.state()), "the window thread built the shown design");
    assert!(h.app.computing_since().is_some(), "the rebuild computes off the window thread");
    assert_eq!(slot(&mut h, tab_a).session.evaluation_count(), hidden_evaluations, "the hidden design was built on the window thread");
    assert!(slot(&mut h, tab_a).kernel_rebuild_owed);
    until_computed(&mut h);
    assert!(!std::sync::Arc::ptr_eq(&shown, &h.app.session.model.state()), "the shown design was not built anew");
    h.step(&json!({"expect":{"bodies":1,"volume":2000}})).unwrap();

    assert!(crate::documents::select_tab(&mut h.app, tab_a));
    assert!(std::sync::Arc::ptr_eq(&hidden, &h.app.session.model.state()), "showing the design built it on the window thread");
    assert!(h.app.computing_since().is_some(), "the design shown again is built anew off the window thread");
    until_computed(&mut h);
    assert!(!std::sync::Arc::ptr_eq(&hidden, &h.app.session.model.state()), "the design shown again was not built anew");
    h.step(&json!({"expect":{"bodies":1,"volume":1000}})).unwrap();
}

/// A 40 × 30 × 20 block with its bottom face picked, and Parting Draft started on it: the bottom
/// is its plane (a flat-back pattern), so every side is a wall to draft.
fn parting_draft_on_a_block() -> Harness {
    use solidcraft_engine::Sel;
    use solidcraft_engine::doc::naming;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [-20, -15, 0], "body_name": "Part"})).unwrap();
    let state = h.app.session.model.state();
    let part = state.body("Part").unwrap();
    let point = cad_values::Vec3::new(0.0, 0.0, 0.0);
    let name = naming::face_name_at_body(part, point).unwrap();
    let (index, _) = naming::face_on_body(part, &name, point).unwrap();
    h.app.session.selection = vec![Sel::Face { body: "Part".into(), index, point }];
    h.app.start("solid.parting_draft");
    h
}

/// C56: OK pressed on a Parting Draft while its preview is still computing does what OK does on
/// every dialog with a preview: it computes the feature itself, as one transaction beside the
/// window, and applies it once it is in. It doesn't wait for the preview, and it doesn't apply a
/// half-done one.
#[test]
fn ok_on_a_parting_draft_while_its_preview_computes_computes_and_applies_it() {
    let mut h = parting_draft_on_a_block();
    h.frames(1);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::PartingDraft { .. })));
    let features = h.app.session.doc.features.len();
    // the preview still computing, as on a slow body
    h.app.preview.busy = true;
    h.step(&json!({"key": "Enter"})).unwrap();
    until_applied(&mut h);
    assert!(h.app.dialog.is_none(), "OK applied the feature and closed the dialog");
    assert_eq!(h.app.session.doc.features.len(), features + 1);
    assert!(matches!(h.app.session.doc.features.last().map(|f| &f.kind), Some(solidcraft_engine::doc::FeatureKind::PartingDraft { .. })));
    assert!(h.app.session.model.results.iter().all(|r| r.error.is_none()));
}

/// An Undo offered by an earlier notice is dropped when OK adopts a computed result: left up, its
/// button would undo what the dialog just made.
#[test]
fn ok_that_adopts_a_computed_result_drops_an_earlier_notices_undo() {
    for wait in [None, Some(Duration::ZERO)] {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = wait;
        h.app.start("gear.insert");
        h.frames(2);
        h.app.set_status("an earlier move", false);
        h.app.status_undo = true;
        h.step(&json!({"key": "Enter"})).unwrap();
        until_applied(&mut h);
        assert!(h.app.dialog.is_none(), "{wait:?}: OK did not apply: {:?}", h.app.dialog);
        h.step(&json!({"expect": {"bodies": 1}})).unwrap();
        assert!(!h.app.status_undo, "{wait:?}: the earlier Undo is still offered: {:?}", h.app.status);
        assert!(!h.app.status.as_ref().is_some_and(|(text, ..)| text.contains("an earlier move")), "{wait:?}: {:?}", h.app.status);
    }
}

/// #44490: OK on an edited web ended the app on Linux. Its worker had the 2 MiB a thread gets by
/// default, and took more. A stack overflow ends the whole process, and `cargo xtask test` gives
/// every thread 8 MiB by `RUST_MIN_STACK`, so this runs in a child process without that variable.
/// The build without solidcore makes no webs, and its threads ask for no stack.
#[cfg(feature = "solidcore")]
#[test]
fn ok_on_an_edited_web_has_the_stack_it_needs() {
    /// `depth` frames that each hold 64 KiB of stack, twice that unoptimised.
    #[inline(never)]
    #[allow(clippy::large_stack_arrays)]
    fn hold(depth: usize) -> usize {
        let frame = std::hint::black_box([1u8; 64 << 10]);
        let below = if depth > 1 { hold(depth - 1) } else { 0 };
        std::hint::black_box(&frame);
        below + 1
    }

    const TEST: &str = "apply_off_thread_tests::ok_on_an_edited_web_has_the_stack_it_needs";
    const CHILD: &str = "SOLIDCRAFT_APPLY_STACK_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .env_remove("RUST_MIN_STACK")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{}\n{stdout}\n{stderr}", output.status);
        assert!(stdout.contains("test result: ok. 1 passed; 0 failed;"), "the child must run the test: {stdout}");
        return;
    }

    // The window's part, on a stack like the app's main thread has: only its workers are tested.
    let window = solidcraft_engine::kernel::kernel_thread("window").spawn(|| {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(Duration::ZERO);
        h.app.run("solid.box", json!({"length": 40, "width": 50, "height": 3})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "offset": 15, "name": "Walls"})).unwrap();
        for (id, y) in [("a", 5), ("b", 35)] {
            h.app.run("sketch.line", json!({"points": [[5, y], [35, y]], "ids": [id]})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        let web = json!({"sketch": "Walls", "curves": ["a", "b"], "direction": "normal", "thickness": 2, "operation": "new"});
        let feature = h.app.run("solid.web", web).unwrap()["feature"].as_u64().unwrap();
        // The plate, and two walls of 30 × 2 × (15 - 3) mm.
        h.step(&json!({"expect": {"bodies": 2, "volume": 6000 + 2 * 720}})).unwrap();

        h.call("ui.editFeature", json!({"feature": feature}));
        let dialog = h.app.dialog.as_mut().unwrap();
        let crate::dialogs::Kind::Rib { thickness, .. } = &mut dialog.kind else { panic!("the web's dialog") };
        *thickness = "3".into();
        let dialog = dialog.clone();
        h.app.applying = crate::dialogs::begin_applying(&h.app, &dialog);
        assert!(h.app.applying.is_some(), "OK computes on its worker");
        until_applied(&mut h);
        assert!(h.app.dialog.is_none(), "OK did not apply: {:?}", h.app.dialog);
        // The walls are 3 mm thick now.
        h.step(&json!({"expect": {"bodies": 2, "volume": 6000 + 2 * 1080}})).unwrap();
    });
    window.unwrap().join().unwrap();

    // How much the web takes depends on the build, so the size is checked too: 2.5 MiB, more
    // than the default, fit on the worker (5 MiB unoptimised).
    let (tx, held) = std::sync::mpsc::channel();
    let _applying = crate::dialogs::start_applying(Vec::new(), Default::default(), 0.0, Duration::ZERO, move || {
        let _ = tx.send(hold(40));
        Err("only the stack is tested".into())
    });
    assert_eq!(held.recv_timeout(Duration::from_secs(60)), Ok(40));
}

fn background_dry_run_setup() -> (Harness, String, u64) {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.app.apply_off_thread = Some(Duration::ZERO);
    h.app.preferences.agent_off_thread = true;
    h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "body_name": "Base"})).unwrap();
    h.frames(1);
    let (doc, tab) = (h.app.session.document_id.clone(), h.app.docs.current_tab());
    crate::documents::new_tab(&mut h.app);
    h.frames(1);
    assert_ne!(h.app.session.document_id, doc);
    (h, doc, tab)
}

fn measure_volume(session: &mut solidcraft_engine::Session) -> f64 {
    session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
}

fn background_dry_batch(doc: &str) -> (crate::control::ControlRequest, std::sync::mpsc::Receiver<serde_json::Value>) {
    crate::control::ControlRequest::new(
        "engine.batch",
        json!({
            "document": doc,
            "rollback": true,
            "discard": true,
            "commands": [
                {"command": "inspect.measure", "params": {}},
                {"command": "solid.box", "params": {"corner": [30, 0, 0], "length": 30, "width": 30, "height": 30, "body_name": "DryBox"}},
                {"command": "inspect.measure", "params": {}},
            ],
        }),
    )
}

#[test]
fn background_dry_run_batch_leaves_doc_revision_undo_and_measure_intact() {
    use std::sync::{Arc, Mutex};

    let (mut h, doc, tab) = background_dry_run_setup();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);

    let (before_doc, before_rev, before_undo, before_volume) = {
        let s = &mut slot(&mut h, tab).session;
        (s.doc.clone(), s.revision, s.undo.len(), measure_volume(s))
    };
    assert!((before_volume - 4000.0).abs() < 1e-3, "expected 4000 mm3 base box, got {before_volume}");

    let (go_on, gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(Arc::new(Mutex::new(gate)));
    let (req, answered) = background_dry_batch(&doc);
    tx.send(req).unwrap();
    h.frames(2);

    assert!(answered.try_recv().is_err(), "dry-run batch must wait behind apply_gate on copy worker");
    {
        let bg = slot(&mut h, tab);
        assert!(bg.jobs.chat_jobs.job.is_none(), "dry-run batch must not enqueue Work::Ahead on background session");
        assert_eq!(bg.jobs.chat_jobs.answering.len(), 1, "dry-run batch runs in chat_jobs.answering");
        assert!(Arc::ptr_eq(&bg.session.doc, &before_doc));
        assert_eq!((bg.session.revision, bg.session.undo.len()), (before_rev, before_undo));
    }

    go_on.send(()).unwrap();
    let got = frames_until_answered(&mut h, &answered);
    h.app.apply_gate = None;
    assert_eq!(got["ok"], true, "{got}");
    assert_eq!(got["result"]["discarded"], true, "{got}");
    let v0 = got["result"]["results"][0]["total"]["volume_mm3"].as_f64().unwrap();
    let v2 = got["result"]["results"][2]["total"]["volume_mm3"].as_f64().unwrap();
    assert!((v0 - 4000.0).abs() < 1e-3, "initial reading in copy: {v0}");
    assert!((v2 - 31000.0).abs() < 1e-3, "dry-run step measured added box in copy: {v2}");

    let s = &mut slot(&mut h, tab).session;
    assert!(Arc::ptr_eq(&s.doc, &before_doc), "doc must remain intact after discarded background batch");
    assert_eq!((s.revision, s.undo.len()), (before_rev, before_undo), "revision and undo must remain intact");
    assert!((measure_volume(s) - before_volume).abs() < 1e-3, "background session measure must remain intact");
}

#[test]
fn background_dry_run_batch_holds_at_front_when_answering_is_full() {
    use std::sync::{Arc, Mutex};

    use crate::control::ControlRequest;

    crate::gpu::install_cpu_picture_renderer();
    let (mut h, doc, tab) = background_dry_run_setup();
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.control_rx = Some(rx);

    let (before_doc, before_rev, before_undo) = {
        let s = &slot(&mut h, tab).session;
        (s.doc.clone(), s.revision, s.undo.len())
    };
    let (go_renders, render_gate) = std::sync::mpsc::channel();
    h.app.apply_gate = Some(Arc::new(Mutex::new(render_gate)));
    let mut render_replies = Vec::new();
    for _ in 0..crate::control_job::MAX_ANSWERING {
        let (r, r_rx) = ControlRequest::new("ui.render", json!({"document": doc, "width": 32, "height": 32}));
        tx.send(r).unwrap();
        render_replies.push(r_rx);
    }
    h.frames(2);
    assert_eq!(slot(&mut h, tab).jobs.chat_jobs.answering.len(), crate::control_job::MAX_ANSWERING);

    let (dry_req, dry_reply) = background_dry_batch(&doc);
    let (real_req, real_reply) = ControlRequest::new(
        "engine.execute",
        json!({"document": doc, "command": "solid.box", "params": {"corner": [30, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "RealBox"}}),
    );
    tx.send(dry_req).unwrap();
    tx.send(real_req).unwrap();
    h.frames(2);

    {
        let bg = slot(&mut h, tab);
        assert_eq!(bg.jobs.chat_jobs.held.len(), 2, "dry-run batch must wait at front of held when answering is full");
        assert_eq!(bg.jobs.chat_jobs.held.front().map(|r| r.method.as_str()), Some("engine.batch"));
        assert!(bg.jobs.chat_jobs.job.is_none());
        assert!(Arc::ptr_eq(&bg.session.doc, &before_doc));
        assert_eq!((bg.session.revision, bg.session.undo.len()), (before_rev, before_undo));
    }

    // Clear the gate before releasing the renders so the held dry-run batch starting as soon as a
    // render finishes does not inherit `render_gate` and wait for an extra token.
    h.app.apply_gate = None;
    for _ in 0..crate::control_job::MAX_ANSWERING {
        go_renders.send(()).unwrap();
    }
    drop(go_renders);
    for r_rx in render_replies {
        assert_eq!(frames_until_answered(&mut h, &r_rx)["ok"], true);
    }

    let got_dry = frames_until_answered(&mut h, &dry_reply);
    let got_real = frames_until_answered(&mut h, &real_reply);
    assert_eq!(got_dry["ok"], true, "{got_dry}");
    assert_eq!(got_dry["result"]["discarded"], true, "{got_dry}");
    let dry_v0 = got_dry["result"]["results"][0]["total"]["volume_mm3"].as_f64().unwrap();
    assert!((dry_v0 - 4000.0).abs() < 1e-3, "held dry-run ran before later box command: {dry_v0}");
    assert_eq!(got_real["ok"], true, "{got_real}");

    let final_volume = measure_volume(&mut slot(&mut h, tab).session);
    assert!((final_volume - 5000.0).abs() < 1e-3, "only the real 1000 mm3 box should persist, got {final_volume}");
}
