//! The Plugins menu and its entry dialog: schema fields, selection fields picked in the viewport,
//! required gating, and a run through the dialog matching `plugin.run`.
use super::*;
use crate::scenario::Harness;
#[path = "../tests/support/raster.rs"]
mod raster;
use std::collections::BTreeSet;

/// Wait on the validator's channel, without timing or driving the design. A cancelled old
/// request can finish first; the next pass then validates the current inputs.
fn checked_prefill(app: &SolveApp) {
    for dialog in app.plugin_menu.dialogs.iter().filter(|d| d.form_guard.is_some()) {
        for _ in 0..3 {
            let _ = dialog.field_errors(app);
            let running = dialog.validation.lock().unwrap().running.take();
            let Some(running) = running else { break };
            let errors = running.reply.recv().expect("validation worker finished");
            if !running.progress.is_cancelled() {
                dialog.validation.lock().unwrap().cached = Some(CachedValidation { key: running.key.clone(), errors });
            }
        }
        assert!(dialog.validation.lock().unwrap().running.is_none());
    }
}

/// Inspect UI shapes without uploading textures; clear those deltas before any assertion
/// can unwind, as required by the egui test backend.
fn form_frame(ctx: &egui::Context, paint: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut output = ctx.run_ui(Default::default(), paint);
    output.textures_delta.clear();
    output
}

/// A harness whose first frames' scan of its plugins folder has ended. The scan asks for a frame when
/// it ends, and on a busy machine that came while a test counted a dialog's frames at rest.
fn harness_after_plugin_scan() -> Harness {
    let mut h = Harness::new();
    crate::plugin_slots::wait_for_discovery(&mut h.app);
    h
}

/// The frames drawn in a second at rest, once plugins have heard of the design's last change. They
/// hear it on a worker a tenth of a second of frame time after it, and the window draws every 50 ms
/// until the worker answers: counted meanwhile, the frames say how busy the machine is (#42219).
/// Each frame here waits for the answer, so it takes the same frames on any machine.
fn frames_at_rest_after_plugin_events(h: &mut Harness) -> usize {
    let heard = (0..30).any(|_| {
        h.frame();
        crate::plugin_events::drain(&mut h.app).unwrap();
        crate::plugin_events::idle(&h.app)
    });
    assert!(heard, "plugins hear of a design at rest within 30 frames (0.5 s of frame time)");
    h.frames_at_rest(1.0, 0.016)
}

fn gear_schema() -> Value {
    json!({"type":"object","required":["module","teeth"],"properties":{
        "module":{"type":"number","title":"Module","description":"Tooth size","unit":"mm","exclusiveMinimum":0,"maximum":50,"default":2},
        "teeth":{"type":"integer","title":"Teeth","minimum":6,"maximum":400,"default":20},
        "pressure_angle":{"type":"string","title":"Pressure angle","enum":["14.5","20","25"],"default":"20"},
        "hub":{"type":"boolean","title":"Hub"},
        "name":{"type":"string","maxLength":8},
        "bore":{"type":"number","minimum":0}
    }})
}

#[test]
fn edit_form_prefills_values_picks_conditions_and_draws_field_errors() {
    let mut h = box_and_pick_plugin();
    h.app.home.open = false;
    let before = h.app.session.doc.clone();
    open_form(&mut h.app, "inserts", "seats", &json!({"edges":[{"type":"edge","body":"gone","index":0,"point":[0,0,0]}],"body":[]})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(!dialog.preview, "opening a populated form runs no entry until Apply or an explicit Preview request");
    assert_eq!(picks(&h)[0], vec![Sel::Edge { body: "gone".into(), index: 0, point: cad_values::Vec3::ZERO }]);
    assert!(dialog.ready(&h.app).is_err());
    h.frames(2);
    assert_eq!(h.app.session.doc, before, "prefill and preview never commit");
    h.app.plugin_menu.dialogs.clear();
    crate::dialogs::cancel(&mut h.app);
    assert_eq!(h.app.session.doc, before, "Cancel leaves the design equal");

    let mut command = entry("cabinet", "edit", json!([]));
    command.input_schema = cabinet_schema();
    command.input_schema["properties"]["operation_id"] = json!({"type":"string"});
    command.input_schema["additionalProperties"] = json!(true);
    h.app.plugin_menu.listed = vec![listed("cabinet", vec![command])];
    open_form(
        &mut h.app,
        "cabinet",
        "cabinet",
        &json!({"storage":"drawers","drawer_count":9.0,"length":42,"size":"large","operation_id":"","saved_metadata":{"source":"stored"}}),
    )
    .unwrap();
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert_eq!(params(fields).unwrap()["drawer_count"], 9);
    assert_eq!(
        fields.iter().find(|(f, _)| f.key == "drawer_count").unwrap().1,
        Input::Integer(9),
        "schema-valid integral JSON floats prefill integer fields"
    );
    assert_eq!(params(fields).unwrap()["length"], 42.0);
    assert_eq!(params(fields).unwrap()["operation_id"], "", "explicit empty values survive prefill");
    assert!(params(fields).unwrap().get("shelf_count").is_none());
    checked_prefill(&h.app);
    assert_eq!(
        h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["saved_metadata"],
        json!({"source":"stored"}),
        "schema-allowed extra values survive Apply"
    );
}

#[test]
fn prefilled_validation_runs_off_thread_and_discards_changed_inputs() {
    let mut h = box_and_pick_plugin();
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2,"edges":[],"body":[]})).unwrap();
    let before = h.app.session.doc.clone();
    let (release, wait) = std::sync::mpsc::channel();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.validation_gate = Some(Arc::new(std::sync::Mutex::new(wait)));
    dialog.preview = false;
    // This returns while the worker waits on the channel: the window can edit or cancel.
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap_err(), tr!(h.app, "ui.plugin_edit_checking"));
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "depth").unwrap().1 = Input::Number(9.0);
    dialog.validation_gate = None;
    release.send(()).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let values = dialog.validation.lock().unwrap().cached.as_ref().unwrap().key.values.clone();
    assert_eq!(values["depth"], 9.0, "the old validation result is discarded");
    assert_eq!(h.app.session.doc, before);
    // A cancelled reply can arrive after inputs return to its original key. It must still
    // be discarded, rather than caching its cancellation as an error for the current inputs.
    let key = dialog.validation.lock().unwrap().cached.as_ref().unwrap().key.clone();
    let progress = Arc::new(solidcraft_engine::doc::progress::Progress::default());
    progress.cancel();
    let (reply, received) = std::sync::mpsc::channel();
    reply.send(validation_failed()).unwrap();
    {
        let mut validation = dialog.validation.lock().unwrap();
        validation.cached = None;
        validation.running = Some(Checking { key, progress, reply: received });
    }
    checked_prefill(&h.app);
    assert!(!h.app.plugin_menu.dialog().unwrap().field_errors(&h.app).contains_key("params"));
    let (release, wait) = std::sync::mpsc::channel();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "depth").unwrap().1 = Input::Number(10.0);
    dialog.validation_gate = Some(Arc::new(std::sync::Mutex::new(wait)));
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err());
    let progress = h.app.plugin_menu.dialog().unwrap().validation.lock().unwrap().running.as_ref().unwrap().progress.clone();
    h.app.plugin_menu.dialogs.clear();
    assert!(progress.is_cancelled(), "Cancel stops in-flight validation");
    release.send(()).unwrap();
    assert_eq!(h.app.session.doc, before, "Cancel commits no validation work");
}

#[test]
fn preflight_omits_absent_optional_selections_but_keeps_explicit_empty_values() {
    let mut h = box_and_pick_plugin();
    let schema = &mut h.app.plugin_menu.listed[0].entries[0].input_schema;
    schema["required"] = json!([]);
    schema["properties"]["edges"]["minItems"] = json!(1);
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(dialog.ready(&h.app).is_ok(), "{:?}", dialog.field_errors(&h.app));
    assert!(dialog.ready(&h.app).unwrap().get("edges").is_none());
    h.app.plugin_menu.dialogs.clear();
    crate::dialogs::cancel(&mut h.app);
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2,"edges":[]})).unwrap();
    checked_prefill(&h.app);
    assert!(h.app.plugin_menu.dialog().unwrap().field_errors(&h.app).contains_key("edges"));
}

#[test]
fn optional_stored_selections_can_be_explicitly_unset() {
    for empty in [false, true] {
        let mut h = box_and_pick_plugin();
        let name = h.app.session.model.state().bodies.first().unwrap().name.clone();
        let saved = if empty { json!([]) } else { json!([{"type":"body","name":name}]) };
        let schema = &mut h.app.plugin_menu.listed[0].entries[0].input_schema;
        schema["required"] = json!([]);
        schema["properties"]["body"]["minItems"] = json!(1);
        open_form(&mut h.app, "inserts", "seats", &json!({"depth":2,"body":saved})).unwrap();
        checked_prefill(&h.app);
        if !empty {
            // A saved pick stays in the field, and is sent, until it is explicitly unset.
            assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["body"], saved);
        } else {
            assert!(
                h.app.plugin_menu.dialog().unwrap().field_errors(&h.app).contains_key("body"),
                "a stored empty pick list stays present until explicitly unset"
            );
        }
        h.frames(3);
        h.step(&json!({"click":{"handle":"plugin_dialog:unset:body"}})).unwrap();
        checked_prefill(&h.app);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.ready(&h.app).unwrap().get("body").is_none(), "Unset omits the optional field despite minItems");
        assert!(!dialog.fields.as_ref().unwrap().iter().find(|(field, _)| field.key == "body").unwrap().0.prefilled);
        assert!(
            h.app.dialog.as_ref().unwrap().inputs.iter().all(|input| input.items.is_empty()),
            "the viewport picker cannot restore an unset value"
        );
    }
}

#[test]
fn validation_worker_disconnect_retries_and_field_errors_stay_cached() {
    let mut h = box_and_pick_plugin();
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let key = dialog.validation.lock().unwrap().cached.as_ref().unwrap().key.clone();
    let (sender, reply) = std::sync::mpsc::channel();
    drop(sender);
    {
        let mut validation = dialog.validation.lock().unwrap();
        validation.cached = None;
        validation.running = Some(Checking { key: key.clone(), progress: Default::default(), reply });
    }
    assert_eq!(dialog.field_errors(&h.app)["params"], tr!(h.app, "ui.plugin_start_failed"));
    checked_prefill(&h.app);
    assert!(!dialog.field_errors(&h.app).contains_key("params"), "a stopped worker must be retryable without editing inputs");
    let errors = [("edges".into(), solidcraft_engine::schema::plugin::FormFieldError::MissingPick)].into();
    dialog.validation.lock().unwrap().cached = Some(CachedValidation { key, errors });
    assert!(dialog.field_errors(&h.app).contains_key("edges"));
    assert!(dialog.validation.lock().unwrap().running.is_none(), "actual field errors stay cached");
}

fn deliver_form_reply(app: &mut SolveApp, value: Value) {
    let (request, reply) = solidcraft_control::ControlRequest::new("engine.execute", json!({}));
    request.reply.send(value).unwrap();
    let source_guard =
        solidcraft_engine::schema::plugin::FormGuard { document_id: app.session.document_id.clone(), revision: app.session.design_revision() };
    app.plugin_menu.dialogs.last_mut().unwrap().running =
        Some(Running { serial: request.serial, reply, ticket: request.ticket, received: None, source_guard: Some(source_guard) });
}

#[test]
fn validation_reply_records_the_checked_revision() {
    let mut h = box_and_pick_plugin();
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2})).unwrap();
    let revision = h.app.session.design_revision();
    h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
    assert_ne!(revision, h.app.session.design_revision());
    deliver_form_reply(&mut h.app, json!({"ok":true,"result":{"form_validation":{"revision":revision,"changed":true}}}));
    poll(&mut h.app);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().form_guard.as_ref().unwrap().revision, revision);
}

#[test]
fn completed_form_replies_wait_for_the_originating_session() {
    for kind in ["read", "edit", "validation"] {
        let mut h = box_and_pick_plugin();
        open_form(&mut h.app, "inserts", "seats", &json!({"depth":2})).unwrap();
        let session = h.app.session.uid;
        let revision = h.app.session.design_revision();
        h.app.plugin_menu.dialogs.last_mut().unwrap().read = kind == "read";
        let value = if kind == "validation" {
            json!({"ok":true,"result":{"form_validation":{"revision":revision,"changed":true}}})
        } else {
            json!({"ok":true,"result":{"result":{},"forms":[{"plugin":"inserts","entry":"seats","params":{"depth":7}}]}})
        };
        deliver_form_reply(&mut h.app, value);
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        let other = h.app.session.doc.clone();
        poll(&mut h.app);
        assert_eq!(h.app.plugin_menu.dialogs.len(), 1, "{kind}: no forms on the other tab");
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert_eq!(dialog.session, session);
        assert!(dialog.running.is_some(), "{kind}: keep the reply until its design is active");
        assert_eq!(dialog.form_guard.as_ref().unwrap().revision, revision);
        assert_eq!(h.app.session.doc, other);
        crate::documents::switch(&mut h.app, 0);
        poll(&mut h.app);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.running.is_none());
        assert_eq!(dialog.session, session);
        if kind != "validation" {
            assert_eq!(dialog.fields.as_ref().unwrap().iter().find(|(field, _)| field.key == "depth").unwrap().1, Input::Number(7.0));
        }
    }
}

#[test]
fn requested_forms_keep_the_dispatch_revision_across_edits_and_deferred_replies() {
    for read in [false, true] {
        for deferred in [false, true] {
            let mut h = box_and_pick_plugin();
            h.app.plugin_menu.listed[0].entries[0].input_schema["properties"]["edges"]["minItems"] = json!(0);
            open_entry(&mut h.app, 0, 0);
            h.app.plugin_menu.dialogs.last_mut().unwrap().read = read;
            let queued_revision = h.app.session.design_revision();
            run(&mut h.app).unwrap();
            let request = h.app.control_held.pop_front().unwrap();
            h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
            check_dispatch(&mut h.app, &request).unwrap();
            let first_dispatch = h.app.plugin_menu.dialog().unwrap().running.as_ref().unwrap().source_guard.as_ref().unwrap().revision;
            assert_ne!(first_dispatch, queued_revision, "the queue-time design is not the run's design");
            // Held requests can pass dispatch checking again before their worker copies the session.
            h.app.run("solid.box", json!({"length":2,"width":1,"height":1})).unwrap();
            check_dispatch(&mut h.app, &request).unwrap();
            let source_revision = h.app.session.design_revision();
            assert_ne!(source_revision, first_dispatch);
            assert_eq!(h.app.plugin_menu.dialog().unwrap().running.as_ref().unwrap().source_guard.as_ref().unwrap().revision, source_revision);
            assert!(take_interactive_run(&mut h.app, request.serial));
            h.app.run("solid.box", json!({"length":3,"width":1,"height":1})).unwrap();
            assert_ne!(source_revision, h.app.session.design_revision());
            let reply = json!({"ok":true,"result":{"result":{},"forms":[{"plugin":"inserts","entry":"seats","params":{"depth":7}}]}});
            request.reply.send(reply).unwrap();
            if deferred {
                crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
                poll(&mut h.app);
                let running = h.app.plugin_menu.dialog().unwrap().running.as_ref().unwrap();
                assert!(running.received.is_some(), "the completed reply waits for its original session");
                assert_eq!(running.source_guard.as_ref().unwrap().revision, source_revision);
                crate::documents::switch(&mut h.app, 0);
            }
            poll(&mut h.app);
            checked_prefill(&h.app);
            let dialog = h.app.plugin_menu.dialog().unwrap();
            let guard = dialog.form_guard.as_ref().unwrap();
            assert_eq!(guard.document_id, h.app.session.document_id);
            assert_eq!(guard.revision, source_revision, "the requested values belong to the worker's design");
            assert!(dialog.changed, "a requested form from an earlier revision immediately requires review");
            assert!(!dialog.revalidated);
            assert_eq!(dialog.ready(&h.app).unwrap()["depth"], 7.0, "values still valid on the current design remain usable");
            // Apply forwards the old guard, so the engine revalidates before executing the entry.
            run(&mut h.app).unwrap();
            let apply = h.app.control_held.pop_front().unwrap();
            assert_eq!(apply.params.pointer("/params/form_guard/revision"), Some(&json!(source_revision)));
        }
    }
}

#[test]
fn corrected_raw_selection_preserves_picker_field_identity() {
    let mut h = box_and_pick_plugin();
    h.app.plugin_menu.listed[0].entries[0].input_schema["properties"]["edges"]["minItems"] = json!(0);
    let name = h.app.session.model.state().bodies.first().unwrap().name.clone();
    let body = json!({"type":"body","name":name});
    open_form(&mut h.app, "inserts", "seats", &json!({"edges":"malformed","body":[body]})).unwrap();
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let picker = h.app.dialog.as_ref().unwrap();
    assert_eq!(picker.inputs.len(), 1);
    let fields = dialog.fields.as_mut().unwrap();
    let (field, input) = fields.iter_mut().find(|(f, _)| f.key == "edges").unwrap();
    *input = stored_input(field, &json!([])).unwrap();
    take_picks(&mut dialog, picker, &h.app.session.doc);
    let values = params(dialog.fields.as_ref().unwrap()).unwrap();
    assert_eq!(values["edges"], json!([]));
    assert_eq!(values["body"], json!([body]));
    h.app.dialog.as_mut().unwrap().listed = Some(0);
    h.app.plugin_menu.dialogs.push(dialog);
    h.frames(2);
    let picker = h.app.dialog.as_ref().unwrap();
    assert!(picker.inputs[0].items.is_empty());
    assert_eq!(picker.inputs[1].items, vec![Sel::Body { name }]);
    assert_eq!(picker.active, 1, "the active Body field follows its key");
    assert_eq!(picker.listed, Some(1), "the open pick list follows its field too");
}

#[test]
fn design_change_notice_only_requests_another_apply_after_stale_reply() {
    let mut h = box_and_pick_plugin();
    h.app.plugin_menu.listed[0].entries[0].input_schema["properties"]["edges"]["minItems"] = json!(0);
    open_form(&mut h.app, "inserts", "seats", &json!({"depth":2})).unwrap();
    h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let (release, wait) = std::sync::mpsc::channel();
    dialog.validation_gate = Some(Arc::new(std::sync::Mutex::new(wait)));
    let mut output = None;
    for _ in 0..3 {
        output = Some(form_frame(&h.ctx, |ui| {
            show_dialog(&mut h.app, ui.ctx(), &mut dialog, true);
        }));
    }
    let output = output.unwrap();
    let immediate = "The design changed. Review the inputs against the current design.";
    assert!(crate::test_support::text_shapes(&output).any(|t| t.galley.text() == immediate));
    assert!(crate::test_support::text_shapes(&output).any(|t| t.galley.text() == tr!(h.app, "ui.plugin_edit_checking")));
    assert!(!crate::test_support::text_shapes(&output).any(|t| t.galley.text() == tr!(h.app, "ui.plugin_edit_revalidated")));
    dialog.validation_gate = None;
    release.send(()).unwrap();
    h.app.plugin_menu.dialogs.push(dialog);
    checked_prefill(&h.app);
    let revision = h.app.session.design_revision();
    deliver_form_reply(&mut h.app, json!({"ok":true,"result":{"form_validation":{"revision":revision,"changed":true}}}));
    poll(&mut h.app);
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let output = form_frame(&h.ctx, |ui| {
        show_dialog(&mut h.app, ui.ctx(), &mut dialog, true);
    });
    assert!(crate::test_support::text_shapes(&output).any(|t| t.galley.text() == tr!(h.app, "ui.plugin_edit_revalidated")));
    let id = dialog.id;
    h.app.plugin_menu.dialogs.push(dialog);
    run_dialog(&mut h.app, id).unwrap();
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let output = form_frame(&h.ctx, |ui| {
        show_dialog(&mut h.app, ui.ctx(), &mut dialog, true);
    });
    assert!(!crate::test_support::text_shapes(&output).any(|t| t.galley.text() == tr!(h.app, "ui.plugin_edit_revalidated")));
}

#[test]
fn empty_forms_draw_checking_and_worker_failure_status() {
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("empty", "edit", json!([]));
    command.input_schema = json!({"type":"object","properties":{}});
    h.app.plugin_menu.listed = vec![listed("empty", vec![command])];
    h.app.plugin_menu.loaded = true;
    open_form(&mut h.app, "empty", "empty", &json!({})).unwrap();
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    for key in ["ui.plugin_edit_checking", "ui.plugin_start_failed"] {
        let why = h.app.tr_by_id(key).to_owned();
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, &mut dialog, Some(&why), &mut None, &mut None);
        });
        assert!(crate::test_support::text_shapes(&output).any(|t| t.galley.text() == why), "{key} must be visible without fields");
    }
}

/// #23388: an entry's dialog leaves out the plugin's name, version and description, which say what
/// the plugin does rather than this form; an entry whose schema has a description shows that.
/// What the host's own checks find wrong is said at the field it is about, not in one line at
/// the foot of the form: the required field Run waits for, until it is filled.
/// An edit form whose required text was stored empty asks for it to be filled in, as a run form
/// does, rather than calling the empty text out of range because of its `minLength`.
#[test]
fn an_edit_form_asks_for_an_empty_required_text() {
    let mut h = box_and_pick_plugin();
    let mut command = entry("label", "edit", json!([]));
    command.input_schema = json!({"type":"object","required":["name"],"properties":{"name":{"type":"string","title":"Name","minLength":1}}});
    h.app.plugin_menu.listed = vec![listed("labels", vec![command])];
    open_form(&mut h.app, "labels", "label", &json!({"name":""})).unwrap();
    checked_prefill(&h.app);
    let errors = h.app.plugin_menu.dialog().unwrap().field_errors(&h.app);
    assert_eq!(errors.get("name").map(String::as_str), Some(tr!("ui.plugin_dialog_missing", field = "Name").as_str()));
}

#[test]
fn a_required_empty_field_says_so_at_the_field_until_it_is_filled() {
    let mut h = crate::scenario::Harness::new();
    let mut label = entry("label", "edit", json!([]));
    label.input_schema = json!({
        "type":"object",
        "required":["name"],
        "properties":{"name":{"type":"string","title":"Name"},"size":{"type":"number","title":"Size","default":3}}
    });
    h.app.plugin_menu.listed = vec![listed("labels", vec![label])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let missing = tr!("ui.plugin_dialog_missing", field = "Name");
    let frame = |h: &mut crate::scenario::Harness, dialog: &mut EntryDialog| {
        let mut output = None;
        for _ in 0..2 {
            output = Some(form_frame(&h.ctx, |ui| {
                show_dialog(&mut h.app, ui.ctx(), dialog, true);
            }));
        }
        output.unwrap()
    };
    let output = frame(&mut h, &mut dialog);
    let y = |text: &str| crate::test_support::text_shapes(&output).filter(|t| t.galley.text().starts_with(text)).map(|t| t.pos.y).collect::<Vec<_>>();
    let (message, name, size) = (y(&missing), y("Name"), y("Size"));
    assert_eq!(message.len(), 1, "said once, at the field, not again at the foot: {message:?}");
    assert!(name[0] < message[0] && message[0] < size[0], "between Name ({name:?}) and the next field ({size:?}): {message:?}");
    assert_eq!(dialog.ready(&h.app), Err(missing.clone()), "Run stays off");

    set_input(dialog.fields.as_mut().unwrap(), "name", Input::Text("Gear".into()));
    let output = frame(&mut h, &mut dialog);
    assert!(!crate::test_support::text_shapes(&output).any(|t| t.galley.text() == missing), "filled, it says nothing");
    assert!(dialog.ready(&h.app).is_ok(), "Run is on");
}

#[test]
fn entry_dialogs_show_the_entrys_purpose_not_the_plugins_about_line() {
    let mut h = crate::scenario::Harness::new();
    let mut setup = entry("job-setup", "edit", json!([]));
    setup.input_schema = json!({"type":"object","description":"Set the stock size and the zero point.","properties":{}});
    let mut toolpath = entry("toolpath", "edit", json!([]));
    toolpath.input_schema = json!({"type":"object","properties":{}});
    let mut carve = listed("carve", vec![setup, toolpath]);
    carve.description = "Cut your designs on a CNC router.".into();
    h.app.plugin_menu.listed = vec![carve];
    h.app.plugin_menu.loaded = true;
    for (index, purpose) in [(0, Some("Set the stock size and the zero point.")), (1, None)] {
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, index);
        let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, &mut dialog, None, &mut None, &mut None);
        });
        let texts: Vec<String> = crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_owned()).collect();
        assert!(!texts.iter().any(|t| t.contains("0.1.0") || t.contains("CNC router") || t.contains("carve plugin")), "{texts:?}");
        assert_eq!(purpose.is_some_and(|p| texts.iter().any(|t| t == p)), purpose.is_some(), "{texts:?}");
    }
}

/// #25298: an entry whose schema says `"x-solidcraft-preview": false` saves something outside the
/// design, so its dialog has no Preview box and the viewport never previews it.
#[test]
fn an_entry_can_leave_the_preview_box_out_of_its_dialog() {
    let mut h = crate::scenario::Harness::new();
    let schema = json!({"type":"object","properties":{"diameter":{"type":"number","title":"Diameter","default":6}}});
    let mut previewed = entry("make", "edit", json!([]));
    previewed.input_schema = schema.clone();
    let mut edit_tool = entry("edit-tool", "edit", json!([]));
    edit_tool.input_schema = schema;
    edit_tool.input_schema["x-solidcraft-preview"] = json!(false);
    h.app.plugin_menu.listed = vec![listed("carve", vec![previewed, edit_tool])];
    h.app.plugin_menu.loaded = true;
    for (index, has_box) in [(0, true), (1, false)] {
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, index);
        assert_eq!(preview_commands(&h.app).is_some(), has_box, "entry {index}");
        let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
        assert_eq!(dialog.preview, has_box, "entry {index}");
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, &mut dialog, None, &mut None, &mut None);
        });
        let texts: Vec<String> = crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_owned()).collect();
        assert!(texts.iter().any(|t| t == "Diameter"), "{texts:?}");
        assert_eq!(texts.iter().any(|t| t == "Preview"), has_box, "entry {index}: {texts:?}");
    }
}

/// #27019: a command with no settings whose schema says `"x-solidcraft-dialog": false` runs when
/// its button is pressed, and no dialog saying "This entry has no settings." is drawn. Its reply is
/// taken as a panel action's is. Without the key, with fields, or as a form the plugin asks for,
/// the dialog opens as before.
#[test]
fn a_command_with_no_settings_can_run_without_its_dialog() {
    let mut h = crate::scenario::Harness::new();
    let no_dialog = json!({"type":"object","properties":{},"x-solidcraft-dialog":false});
    let mut toolpaths = entry("toolpaths", "read", json!([]));
    toolpaths.input_schema = no_dialog.clone();
    let mut setup = entry("setup", "edit", json!([]));
    setup.input_schema = no_dialog;
    let mut plain = entry("plain", "edit", json!([]));
    plain.input_schema = json!({"type":"object","properties":{}});
    let mut sized = entry("sized", "edit", json!([]));
    sized.input_schema =
        json!({"type":"object","properties":{"diameter":{"type":"number","title":"Diameter","default":6}},"x-solidcraft-dialog":false});
    h.app.plugin_menu.listed = vec![listed("carve", vec![toolpaths, setup, plain, sized])];
    h.app.plugin_menu.loaded = true;
    let no_settings = tr!("ui.plugin_dialog_no_inputs").to_owned();
    let drawn = |h: &mut crate::scenario::Harness| -> Vec<String> {
        let output = form_frame(&h.ctx.clone(), |ui| show(&mut h.app, ui.ctx()));
        crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_owned()).collect()
    };
    // Each press queues one run of the entry, at once; a second press while it runs adds none.
    let press = |h: &mut crate::scenario::Harness, e: usize| {
        let queued = h.app.control_held.len();
        open_entry(&mut h.app, 0, e);
        open_entry(&mut h.app, 0, e);
        assert_eq!(h.app.control_held.len(), queued + 1, "entry {e}");
        let request = h.app.control_held.pop_back().unwrap();
        assert_eq!((request.params["command"].as_str(), request.params["params"]["params"].clone()), (Some("plugin.run"), json!({})));
        check_dispatch(&mut h.app, &request).unwrap();
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.quiet && dialog.running.is_some() && !dialog.preview, "entry {e}");
        request
    };

    // The read: nothing is drawn while it runs, and its result shows no dialog either.
    let request = press(&mut h, 0);
    assert_eq!(request.params["params"]["entry"], "toolpaths");
    drawn(&mut h);
    let texts = drawn(&mut h);
    assert!(!texts.contains(&no_settings), "{texts:?}");
    assert_eq!(h.app.plugin_menu.dialogs.len(), 1, "the unseen dialog carries the run");
    request.reply.send(json!({"ok":true,"result":{"result":{"rows":3}}})).unwrap();
    let texts = drawn(&mut h);
    assert!(h.app.plugin_menu.dialogs.is_empty() && !texts.iter().any(|t| t.contains("rows")), "{texts:?}");
    // Its design was closed before the reply came: nothing is held for it.
    let request = press(&mut h, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().session = u64::MAX;
    request.reply.send(json!({"ok":true,"result":{}})).unwrap();
    poll(&mut h.app);
    assert!(h.app.plugin_menu.dialogs.is_empty());

    // The edit: done in the status bar; a refusal is said plainly, a failure as an error.
    let request = press(&mut h, 1);
    request.reply.send(json!({"ok":true,"result":{}})).unwrap();
    poll(&mut h.app);
    assert!(h.app.plugin_menu.dialogs.is_empty());
    assert!(h.app.status.clone().is_some_and(|(_, _, is_error)| !is_error));
    let refusal =
        json!({"ok":false,"error":"set the stock first","plugin_error":{"kind":"invalid_input","field":"stock","reason":"set the stock first"}});
    for (reply, said, is_error) in [
        (refusal, "set the stock first".to_owned(), false),
        (json!({"ok":false,"error":"plugin: trapped"}), tr!("ui.plugin_dialog_failed", error = "trapped"), true),
    ] {
        h.app.status = None;
        press(&mut h, 1).reply.send(reply).unwrap();
        poll(&mut h.app);
        assert!(h.app.plugin_menu.dialogs.is_empty());
        let (message, _, error) = h.app.status.clone().unwrap();
        assert_eq!((message, error), (said, is_error));
    }

    // Without the key, or with a field, the button opens the dialog and runs nothing.
    for (e, note) in [(2, true), (3, false)] {
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, e);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(!dialog.quiet && dialog.running.is_none(), "entry {e}");
        assert!(h.app.control_held.is_empty(), "entry {e}");
        // A new window's first frame only measures it.
        drawn(&mut h);
        let texts = drawn(&mut h);
        assert_eq!(texts.contains(&no_settings), note, "entry {e}: {texts:?}");
        assert_eq!(texts.iter().any(|t| t == "Diameter"), !note, "entry {e}: {texts:?}");
    }
    // An unseen run leaves the preview with the form on screen.
    let sized = h.app.plugin_menu.dialog().unwrap().id;
    assert_eq!(preview_commands(&h.app).map(|(id, ..)| id), Some(sized));
    let _running = press(&mut h, 1);
    assert_eq!(preview_commands(&h.app).map(|(id, ..)| id), Some(sized));

    // A form the plugin asks for opens even for an entry that skips its dialog.
    h.app.plugin_menu.dialogs.clear();
    open_form(&mut h.app, "carve", "setup", &json!({})).unwrap();
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(!dialog.quiet && dialog.running.is_none());
    assert!(h.app.control_held.is_empty());
}

#[test]
fn invalid_prefilled_values_and_conditional_choices_are_not_replaced_on_draw() {
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("cabinet", "edit", json!([]));
    command.input_schema = cabinet_schema();
    h.app.plugin_menu.listed = vec![listed("cabinet", vec![command])];
    h.app.plugin_menu.loaded = true;
    open_form(&mut h.app, "cabinet", "cabinet", &json!({"storage":"drawers","drawer_count":-1,"size":"small","length":9007199254740993_u64}))
        .unwrap();
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(3);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let fields = dialog.fields.as_ref().unwrap();
    assert_eq!(fields.iter().find(|(f, _)| f.key == "size").unwrap().1, Input::Choice(Some(0)));
    assert_eq!(fields.iter().find(|(f, _)| f.key == "drawer_count").unwrap().1, Input::Typed("-1".into()));
    checked_prefill(&h.app);
    let errors = dialog.field_errors(&h.app);
    assert!(errors.contains_key("size") && errors.contains_key("drawer_count"), "{errors:?}");
    assert!(errors.contains_key("length"));
    assert_eq!(
        fields.iter().find(|(f, _)| f.key == "length").unwrap().1,
        Input::Raw("9007199254740993".into()),
        "unrepresentable values are retained as field errors"
    );
}

#[test]
fn edit_form_ui_start_opens_values_and_engine_execute_refuses_dialogs() {
    let mut h = box_and_pick_plugin();
    let args = json!({"plugin":"inserts","entry":"seats","params":{"depth":6,"edges":[],"body":[]}});
    let before = h.app.session.doc.clone();
    let refused = h.call("engine.execute", json!({"command":"plugin.edit","params":args}));
    assert_eq!(refused["ok"], false, "{refused}");
    assert_eq!(refused["plugin_error"]["kind"], "interactive_required");
    assert!(h.app.plugin_menu.dialogs.is_empty());
    let opened = h.call("ui.start", json!({"command":"plugin.edit","params":args}));
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap().iter().find(|(f, _)| f.key == "depth").unwrap().1, Input::Number(6.0));
    assert_eq!(h.app.session.doc, before);
}

#[test]
fn edit_form_renders_prefilled_values_and_missing_pick_error() {
    let mut h = box_and_pick_plugin();
    h.app.home.open = false;
    h.ctx = crate::fonts::test_context();
    solidcraft_theme::apply(&h.ctx);
    let state = h.app.session.model.state();
    let body = state.bodies.first().unwrap();
    let point = cad_values::Vec3::new(10.0, 0.0, 0.0);
    let index = solidcraft_engine::kernel::blend_edges(&body.body, &[point]).unwrap()[0];
    let pick = json!({"type":"edge","body":body.name,"index":index,"point":[10,0,0]});
    let values = json!({"depth":7.5,"edges":[pick],"body":[{"type":"body","name":body.name}]});
    open_form(&mut h.app, "inserts", "seats", &values).unwrap();
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    let before = h.app.session.doc.clone();
    let mut textures = std::collections::HashMap::new();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-edit-form");
    std::fs::create_dir_all(&dir).unwrap();
    for stage in ["prefilled", "missing-pick"] {
        if stage == "missing-pick" {
            let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
            let fields = dialog.fields.as_mut().unwrap();
            fields.iter_mut().find(|(f, _)| f.key == "edges").unwrap().1 =
                Input::Selection(vec![Sel::Edge { body: "Deleted plate".into(), index, point }]);
            h.app.dialog = None;
        }
        checked_prefill(&h.app);
        let mut last = None;
        for _ in 0..5 {
            let mut output = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    time: Some(h.ctx.cumulative_frame_nr() as f64 / 15.0),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                },
            );
            ui_kit::test_textures_update(&mut textures, &output.textures_delta);
            output.textures_delta.clear();
            last = Some(output);
        }
        let output = last.unwrap();
        let dialog = h.app.plugin_menu.dialog().unwrap();
        if stage == "prefilled" {
            assert_eq!(dialog.ready(&h.app).unwrap()["depth"], 7.5);
            assert_eq!(picks(&h)[0].len(), 1);
            assert!(dialog.field_errors(&h.app).is_empty());
            assert!(crate::test_support::text_shapes(&output).any(|t| t.galley.text().contains("7.5")), "prefilled depth is drawn");
            let selected = tr!("dialog.selected_count", count = "1");
            assert!(
                crate::test_support::text_shapes(&output).any(|t| t.galley.text() == selected.strip_prefix("↖ ").unwrap_or(&selected)),
                "stored picks are drawn in the shared pick control"
            );
        } else {
            assert!(dialog.ready(&h.app).is_err());
            assert!(
                crate::test_support::text_shapes(&output).any(|t| t.galley.text() == tr!(h.app, "ui.plugin_edit_missing_pick")),
                "field error is drawn"
            );
            assert!(dialog.field_errors(&h.app).contains_key("edges"));
        }
        let image = ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, h.ctx.viewport_rect(), &textures);
        assert_eq!(image.dimensions(), (1280, 720));
        image.save(dir.join(format!("{stage}.png"))).unwrap();
        assert_eq!(h.app.session.doc, before);
    }
}

#[test]
fn plugin_schema_edits_through_a_headless_host_preserve_bounds_and_choice_values() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_ui_intent::form::{Element, Field as ToolField, Numeric};

    /// Edits the fields as a headless host would; holds the design's units.
    struct GearEditor(String);
    impl ToolBody for GearEditor {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<ToolField<'_>>) {
            for field in fields {
                match (field.id, field.element) {
                    // A millimetre field is a length in the design's units, as built-in lengths are.
                    ("plugin_field_module", Element::Numeric(Numeric::BoundedLength(_, value, units, _, bounds, _))) => {
                        assert_eq!(field.help, Some("Tooth size"));
                        assert_eq!(field.target, Some("plugin_dialog:field:module"));
                        assert_eq!(bounds, 0.0..=50.0);
                        assert_eq!(units, self.0);
                        *value = 4.5;
                    }
                    ("plugin_field_pressure_angle", Element::Choice { selected, options, .. }) => {
                        assert_eq!(options, ["20", "25"]);
                        *selected = 1;
                    }
                    ("plugin_field_teeth", Element::Numeric(Numeric::Integer(..))) => {
                        assert!(!field.enabled, "the schema disables this field until Hub is enabled");
                    }
                    _ => {}
                }
            }
        }
    }

    let app = SolveApp::new(Default::default(), Default::default());
    let plugin = listed("gears", vec![entry("spur", "edit", json!([]))]);
    let mut schema = gear_schema();
    let hub_enabled = json!({"field":"hub", "eq":true});
    schema["properties"]["teeth"]["x-solidcraft-enabled-when"] = hub_enabled.clone();
    schema["properties"]["pressure_angle"] = json!({"type":"string","default":"20","oneOf":[
        {"const":"14.5","x-solidcraft-when":hub_enabled},{"const":"20"},{"const":"25"}
    ]});
    let mut fields = form(&schema).unwrap();
    let mut expected = params(&fields).unwrap();
    expected["module"] = json!(4.5);
    expected["pressure_angle"] = json!("25");
    for (field, input) in &mut fields {
        let (browse, edited, _) =
            form_fields::describe_field(&app, &mut GearEditor(app.session.doc.units.clone()), &plugin, field, input, Vec::new());
        assert!(!browse);
        assert_eq!(edited, matches!(field.key.as_str(), "module" | "pressure_angle"));
    }
    assert_eq!(params(&fields).unwrap(), expected, "the submitted index maps back to the schema value and unrelated inputs retain their defaults");
}

/// A plugin's millimetre field is a length as the built-in ones are: in an inch design it shows
/// inches and reads typed arithmetic and units, and the plugin still gets millimetres. A field
/// whose unit a sibling choice sets, or another unit, stays a plain number.
#[test]
fn a_millimetre_field_is_a_length_in_the_designs_units() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_ui_intent::form::{Element, Field as ToolField, Numeric};

    /// Records each number field's control and units, and sets each length field to `.1` mm.
    struct Lengths(Vec<(String, Option<String>)>, f64);
    impl ToolBody for Lengths {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<ToolField<'_>>) {
            for field in fields {
                match field.element {
                    Element::Numeric(Numeric::BoundedLength(_, value, units, ..)) => {
                        *value = self.1;
                        self.0.push((field.id.to_owned(), Some(units.to_owned())));
                    }
                    Element::Numeric(Numeric::Number(..)) => self.0.push((field.id.to_owned(), None)),
                    _ => {}
                }
            }
        }
    }

    let mut app = SolveApp::new(Default::default(), Default::default());
    app.session.doc_mut().units = "in".into();
    let plugin = listed("boxes", vec![entry("make", "edit", json!([]))]);
    let schema = json!({"type":"object","properties":{
        "a_units":{"type":"string","enum":["mm","in"],"default":"mm"},
        "b_length":{"type":"number","unit":"mm","default":20},
        "c_width":{"type":"number","unit":"mm","default":10,"x-solidcraft-unit-from":"a_units"},
        "d_angle":{"type":"number","unit":"deg","default":30}
    }});
    let mut fields = form(&schema).unwrap();
    let mut host = Lengths(Vec::new(), 25.4);
    for (field, input) in &mut fields {
        form_fields::describe_field(&app, &mut host, &plugin, field, input, Vec::new());
    }
    assert_eq!(
        host.0,
        [
            ("plugin_field_b_length".to_owned(), Some("in".to_owned())),
            ("plugin_field_c_width".to_owned(), None),
            ("plugin_field_d_angle".to_owned(), None)
        ]
    );
    assert_eq!(params(&fields).unwrap()["b_length"], json!(25.4), "the plugin gets millimetres");
    let (scale, _) = crate::prefs::unit_scale("in");
    assert_eq!(crate::prefs::parse_length_mm("2*3 mm", scale), Some(6.0), "typed arithmetic with a unit");
    assert!(crate::prefs::parse_length_mm("1", scale).is_some_and(|mm| (mm - 25.4).abs() < 1e-9), "a bare number is in the design's units");

    // A length with no default starts empty, and what is typed into it is read the same way.
    let schema = json!({"type":"object","properties":{
        "gap":{"type":"number","unit":"mm"},
        "count":{"type":"number"}
    }});
    let mut fields = form(&schema).unwrap();
    follow_length_units(&mut fields, "in");
    assert_eq!(params(&fields).unwrap(), json!({}), "an empty optional length sends nothing");
    for (typed, mm) in [("1", 25.4), ("2*3 mm", 6.0), ("1/4 in", 6.35)] {
        for (field, input) in &mut fields {
            *input = Input::Typed(if field.key == "gap" { typed } else { "1" }.into());
        }
        let sent = params(&fields).unwrap();
        assert!(sent["gap"].as_f64().is_some_and(|v| (v - mm).abs() < 1e-9), "{typed}: {sent}");
        assert_eq!(sent["count"], json!(1.0), "a plain number stays a number");
    }
}

#[test]
fn identically_titled_plugin_options_edit_independent_drafts() {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let mut command = entry("configure", "edit", json!([]));
    command.input_schema = json!({"type":"object","properties":{
        "outer":{"type":"boolean","title":"Enabled","default":false},
        "inner":{"type":"boolean","title":"Enabled","default":false}
    }});
    h.app.plugin_menu.listed = vec![listed("fixture", vec![command])];
    open_entry(&mut h.app, 0, 0);
    h.frames(3);
    h.step(&json!({"click":{"handle":"plugin_dialog:field:outer"}})).unwrap();
    let payload = |h: &crate::scenario::Harness| params(h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap()).unwrap();
    assert_eq!(payload(&h), json!({"inner":false,"outer":true}));
    h.step(&json!({"click":{"handle":"plugin_dialog:field:inner"}})).unwrap();
    assert_eq!(payload(&h), json!({"inner":true,"outer":true}));
}

#[test]
fn each_schema_type_becomes_its_field_with_limits_labels_and_defaults() {
    let fields = form(&gear_schema()).expect("drawn");
    let keys: Vec<&str> = fields.iter().map(|(f, _)| f.key.as_str()).collect();
    assert_eq!(keys, ["module", "teeth", "bore", "hub", "name", "pressure_angle"], "required first, in order; then by name");
    let (module, input) = &fields[0];
    assert_eq!((module.label.as_str(), module.tip.as_deref(), module.required), ("Module", Some("Tooth size"), true));
    assert_eq!(
        module.kind,
        Kind::Number { min: Some(0.0), max: Some(50.0), exclusive_min: true, exclusive_max: false, step: None, unit: Some("mm".into()) }
    );
    assert_eq!(*input, Input::Number(2.0));
    assert_eq!(fields[1].0.kind, Kind::Integer { min: Some(6), max: Some(400), unit: None });
    assert_eq!(fields[1].1, Input::Integer(20));
    assert_eq!(fields[2].1, Input::Typed(String::new()), "a number without a default starts empty");
    assert_eq!((&fields[3].0.kind, &fields[3].1), (&Kind::Boolean, &Input::Boolean(false)));
    assert_eq!(fields[4].0.label, "name", "no title: the key");
    assert_eq!(fields[4].0.kind, Kind::Text { min_length: None, max_length: Some(8), directory: false });
    let angles: Vec<String> = vec!["14.5".into(), "20".into(), "25".into()];
    assert_eq!(fields[5].0.kind, Kind::Choice { values: angles.clone(), titles: angles }, "enum: each value shown as it is");
    assert_eq!(fields[5].1, Input::Choice(Some(1)), "the default");
    let no_default = form(&json!({"type":"object","properties":{"p":{"type":"string","enum":["a","b"]}}})).unwrap();
    assert_eq!(no_default[0].1, Input::Choice(None), "no default: nothing chosen yet");
    assert_eq!(form(&json!({"type":"object"})), Some(Vec::new()), "no properties: nothing to fill");
}

#[test]
fn font_fields_send_full_names_and_keep_string_constraints() {
    let schema = json!({"type":"object","required":["font"],"properties":{
        "font":{"type":"string","title":"Font","x-solidcraft-font":true,"default":"Liberation Sans","minLength":3,"maxLength":100}
    }});
    let mut fields = form(&schema).expect("font field drawn");
    assert!(fields[0].0.font);
    assert_eq!(params(&fields), Ok(json!({"font":"Liberation Sans"})));
    fields[0].1 = Input::Text("Unknown family".into());
    assert_eq!(params(&fields), Ok(json!({"font":"Unknown family"})));
    fields[0].1 = Input::Text("a".into());
    assert!(params(&fields).is_err());
    for property in [json!({"type":"number","x-solidcraft-font":true}), json!({"type":"string","x-solidcraft-font":false})] {
        assert!(form(&json!({"properties":{"font":property}})).is_none());
    }
}

#[test]
fn highlighted_font_is_used_only_for_preview() {
    let schema = json!({"type":"object","properties":{
        "font":{"type":"string","x-solidcraft-font":true,"default":"Liberation Sans"},
        "wording":{"type":"string","default":"Welcome",
            "x-solidcraft-visible-when":{"field":"font","eq":"Arial"}}
    }});
    let fields = form(&schema).unwrap();
    let preview = fields_with_preview_font(&fields, "font", "Arial").unwrap();
    assert_eq!(params(&preview), Ok(json!({"font":"Arial","wording":"Welcome"})));
    assert_eq!(params(&fields), Ok(json!({"font":"Liberation Sans"})));
}

#[test]
fn guarded_preview_validates_the_highlight_instead_of_the_empty_font() {
    let mut h = box_and_pick_plugin();
    let mut command = entry("label", "edit", json!([]));
    command.input_schema = json!({"type":"object","required":["font"],"properties":{
        "font":{"type":"string","x-solidcraft-font":true,"minLength":1}
    }});
    h.app.plugin_menu.listed = vec![listed("labels", vec![command])];
    open_form(&mut h.app, "labels", "label", &json!({"font":""})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let highlight = ("font".to_owned(), "Arial".to_owned());
    assert!(dialog.ready(&h.app).is_err());
    let _ = dialog.ready_with_font_preview(&h.app, Some(&highlight));
    let mut validation = dialog.preview_validation.lock().unwrap();
    let running = validation.running.take().unwrap();
    let errors = running.reply.recv().unwrap();
    validation.cached = Some(CachedValidation { key: running.key.clone(), errors });
    drop(validation);
    assert_eq!(dialog.ready_with_font_preview(&h.app, Some(&highlight)), Ok(json!({"font":"Arial"})));
    assert!(dialog.ready(&h.app).is_err());
}

#[test]
fn font_fields_follow_conditions_and_keep_edited_full_names() {
    let schema = json!({"type":"object","required":["font"],"properties":{
        "show":{"type":"boolean","default":false},
        "editable":{"type":"boolean","default":true},
        "alternate":{"type":"boolean","default":false},
        "font":{"type":"string","x-solidcraft-font":true,
            "x-solidcraft-visible-when":{"field":"show","eq":true},
            "x-solidcraft-enabled-when":{"field":"editable","eq":true},
            "x-solidcraft-defaults":[
                {"when":{"field":"alternate","eq":false},"value":"Liberation Sans"},
                {"when":{"field":"alternate","eq":true},"value":"Unknown family"}]}
    }});
    let mut fields = form(&schema).expect("conditional font form");
    assert!(!params(&fields).unwrap().as_object().unwrap().contains_key("font"));
    set_input(&mut fields, "show", Input::Boolean(true));
    assert_eq!(params(&fields).unwrap()["font"], "Liberation Sans");
    set_input(&mut fields, "alternate", Input::Boolean(true));
    assert_eq!(params(&fields).unwrap()["font"], "Unknown family");
    let field = &fields.iter().find(|(f, _)| f.key == "font").unwrap().0;
    assert!(field.font && field.visible && field.enabled);
    set_input(&mut fields, "font", Input::Text("Custom full family".into()));
    set_input(&mut fields, "editable", Input::Boolean(false));
    set_input(&mut fields, "alternate", Input::Boolean(false));
    let field = &fields.iter().find(|(f, _)| f.key == "font").unwrap().0;
    assert!(field.font && field.visible && !field.enabled);
    assert_eq!(params(&fields).unwrap()["font"], "Custom full family");
    assert_eq!(craft_plugin::prepare_input(&schema, &params(&fields).unwrap()).unwrap(), params(&fields).unwrap());
    set_input(&mut fields, "show", Input::Boolean(false));
    assert!(!params(&fields).unwrap().as_object().unwrap().contains_key("font"));
}

/// Real plugin window meshes, rasterised using the same fixture as other dialog evidence.
#[test]
fn font_dialog_filters_picks_with_keyboard_and_click_and_renders() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut make = entry("make", "edit", json!([]));
    make.input_schema = json!({"type":"object","required":["font"],"properties":{
        "font":{"type":"string","title":"Font","x-solidcraft-font":true,"default":"Liberation Sans"}
    }});
    app.plugin_menu.listed = vec![listed("lettering", vec![make])];
    app.plugin_menu.loaded = true;
    open_entry(&mut app, 0, 0);
    let ctx = crate::fonts::test_context();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    let screen = std::cell::Cell::new(bounds);
    let mut textures = Default::default();
    let mut draw = |app: &mut SolveApp, events: Vec<egui::Event>, shot: Option<&str>| {
        crate::scenario::clear_handles();
        let mut output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen.get()), focused: true, events, ..Default::default() }, |ui| {
            show(app, ui.ctx());
        });
        ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if let Some(name) = shot {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-font-field");
            std::fs::create_dir_all(&dir).unwrap();
            let image = ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            assert_eq!(image.dimensions(), (1280, 720));
            image.save(dir.join(name)).unwrap();
        }
    };
    for _ in 0..16 {
        draw(&mut app, vec![], None);
    }
    assert!(app.plugin_menu.dialog().unwrap().ready(&app).is_ok());
    draw(&mut app, vec![], Some("closed.png"));
    let click = |at, pressed| {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]
    };
    let at = crate::scenario::handle_at("plugin_dialog:field:font").unwrap();
    for pressed in [true, false] {
        draw(&mut app, click(at, pressed), None);
    }
    for _ in 0..3 {
        draw(&mut app, vec![], None);
    }
    draw(&mut app, vec![egui::Event::Text("lIbErAtIoN".into())], None);
    // Capture the settled popup, after its native fade and any content sizing pass.
    for _ in 0..16 {
        draw(&mut app, vec![], None);
    }
    draw(&mut app, vec![], Some("filtered.png"));
    assert!(crate::scenario::handle_at("plugin_dialog:font:font:Liberation Sans").is_some(), "partial, case-insensitive match");
    let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];
    draw(&mut app, key(egui::Key::ArrowDown), None);
    draw(&mut app, key(egui::Key::Enter), None);
    draw(&mut app, vec![], None);
    assert_eq!(app.plugin_menu.dialog().unwrap().ready(&app), Ok(json!({"font":"Liberation Sans"})));
    assert_eq!(app.plugin_menu.dialogs.len(), 1, "Enter chooses the font without running or closing the dialog");
    assert!(app.control_held.is_empty() && app.plugin_menu.dialog().unwrap().running.is_none());
    app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap()[0].1 = Input::Text("Unknown family".into());
    for pressed in [true, false] {
        draw(&mut app, click(at, pressed), None);
    }
    for _ in 0..3 {
        draw(&mut app, vec![], None);
    }
    let choice = crate::scenario::handle_at("plugin_dialog:font:font:Liberation Sans").unwrap();
    for pressed in [true, false] {
        draw(&mut app, click(choice, pressed), None);
    }
    assert_eq!(app.plugin_menu.dialog().unwrap().ready(&app), Ok(json!({"font":"Liberation Sans"})));
    draw(&mut app, vec![], None);
    for pressed in [true, false] {
        draw(&mut app, click(at, pressed), None);
    }
    for _ in 0..3 {
        draw(&mut app, vec![], None);
    }
    draw(&mut app, key(egui::Key::Escape), None);
    draw(&mut app, vec![], None);
    assert_eq!(app.plugin_menu.dialogs.len(), 1, "Escape closes the font list only");
    draw(&mut app, key(egui::Key::Escape), None);
    assert!(app.plugin_menu.dialogs.is_empty(), "the next Escape cancels the dialog");
    let small = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    screen.set(small);
    open_entry(&mut app, 0, 0);
    for _ in 0..4 {
        draw(&mut app, vec![], None);
    }
    assert!(small.contains_rect(crate::scenario::rect_of("dialog:control:Font *").unwrap()), "the font control fits a small window");
}

#[test]
fn shared_field_definitions_are_drawn_like_inline_fields() {
    solidcraft_engine_app::install();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.1"],
        "$defs":{"angle":{"type":"string","title":"Angle","enum":["14.5","20","25"],"default":"20"}},
        "runtime":{"module":"plugin.wasm","commands":[],"entries":[{"name":"make","input_schema":{"type":"object",
            "properties":{"pressure_angle":{"$ref":"#/$defs/angle","default":"25"}}}}]}});
    let manifest = solidcraft_engine::plugin::parse_manifest(&serde_json::to_vec(&manifest).unwrap(), "sample").unwrap();
    let schema = &manifest.runtime.unwrap().entries[0].input_schema;
    let fields = form(schema).expect("a $ref field does not turn the dialog off");
    let angles: Vec<String> = vec!["14.5".into(), "20".into(), "25".into()];
    assert_eq!((fields[0].0.label.as_str(), &fields[0].0.kind), ("Angle", &Kind::Choice { values: angles.clone(), titles: angles }));
    assert_eq!(fields[0].1, Input::Choice(Some(2)), "the default beside the $ref wins");
}

#[test]
fn layout_annotations_draw_headings_fold_sections_follow_units_and_link_help() {
    // Alphabetical keys: without a recorded declaration order the dialog sorts optional fields by name.
    let schema = json!({"type":"object","x-solidcraft-sections":"collapsible","properties":{
        "a_units":{"type":"string","title":"Units","enum":["mm","in"],"default":"in","x-solidcraft-section":"Carcass"},
        "b_width":{"type":"number","title":"Width","default":20,"unit":"cm","x-solidcraft-unit-from":"a_units",
            "x-solidcraft-help":"https://example.com/width"},
        "c_drawers":{"type":"integer","title":"Drawers","default":2,"x-solidcraft-section":"Drawers"},
        "d_labels":{"type":"boolean","title":"Labels","x-solidcraft-section":""}
    }});
    let fields = form(&schema).expect("layout annotations keep the dialog drawable");
    let layouts: Vec<&Layout> = fields.iter().map(|(f, _)| &f.layout).collect();
    assert_eq!((layouts[0].section.as_deref(), layouts[0].collapsible), (Some("Carcass"), true));
    assert_eq!(layouts[1].unit_from.as_deref(), Some("a_units"));
    assert_eq!(layouts[1].help.as_deref(), Some("https://example.com/width"));
    assert_eq!((layouts[3].section.as_deref(), layouts[3].collapsible), (Some(""), false), "an empty heading is a divider");
    let plain =
        form(&json!({"type":"object","properties":{"w":{"type":"number","x-solidcraft-section":"Size","x-solidcraft-help":"http://example.com"}}}));
    let plain = plain.unwrap();
    assert!(!plain[0].0.layout.collapsible, "headings fold only when the schema asks");
    assert_eq!(plain[0].0.layout.help, None, "only https links are drawn");

    let mut h = crate::scenario::Harness::new();
    let mut command = entry("cabinet", "edit", json!([]));
    command.input_schema = schema;
    h.app.plugin_menu.listed = vec![listed("woodwork", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(4);
    let unit = |h: &crate::scenario::Harness| {
        let fields = h.app.plugin_menu.dialog().unwrap().fields.clone().unwrap();
        match &fields.iter().find(|(f, _)| f.key == "b_width").unwrap().0.kind {
            Kind::Number { unit, .. } => unit.clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(unit(&h), Some("in".into()), "the suffix follows the units choice");
    if let Some((_, input)) = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "a_units") {
        *input = Input::Choice(Some(0));
    }
    h.frames(2);
    assert_eq!(unit(&h), Some("mm".into()));
    if let Some((_, input)) = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "a_units") {
        *input = Input::Choice(None);
    }
    h.frames(2);
    assert_eq!(unit(&h), Some("cm".into()), "nothing chosen: the field's own unit again");
    assert!(crate::scenario::rect_of("dialog:section:Carcass").is_some() && crate::scenario::rect_of("dialog:section:Drawers").is_some());
    assert!(crate::scenario::rect_of("dialog:divider:plugin_dialog:d_labels").is_some());
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_drawers").is_some());

    // Folding Drawers hides its field and keeps the next heading's fields; Carcass is untouched.
    h.step(&json!({"click":{"handle":"dialog:section:Drawers"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_drawers").is_none(), "a folded section hides its fields");
    assert!(crate::scenario::handle_at("plugin_dialog:field:b_width").is_some());
    assert!(crate::scenario::handle_at("plugin_dialog:field:d_labels").is_some(), "a divider ends the folded section");
    assert_eq!(params(h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap()).unwrap()["c_drawers"], 2, "folded fields are still sent");
    let drawers = |h: &mut crate::scenario::Harness, value: Input| {
        let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
        fields.iter_mut().find(|(f, _)| f.key == "c_drawers").unwrap().1 = value;
        h.frames(2);
    };
    drawers(&mut h, Input::Typed("many".into()));
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_drawers").is_some(), "a folded field Run refuses stays drawn");
    drawers(&mut h, Input::Integer(2));
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_drawers").is_none());

    let at = crate::scenario::handle_at("plugin_dialog:help:b_width").expect("help link");
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    assert_eq!(h.call("ui.move", json!({"x":x,"y":y}))["ok"], true);
    let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x":x,"y":y}));
    assert!(matches!(crate::control::handle(&mut h.app, &h.ctx, &request), crate::control::Outcome::Done(value) if value["ok"] == true));
    let mut commands = Vec::new();
    for _ in 0..12 {
        h.frame();
        commands.extend(h.output.commands.clone());
    }
    assert!(commands.iter().any(|c| matches!(c, egui::OutputCommand::OpenUrl(open) if open.url == "https://example.com/width")));
}

#[test]
fn collapsible_section_can_start_folded_keep_values_and_show_errors() {
    let schema = json!({"type":"object","x-solidcraft-sections":"collapsible","properties":{
        "a_depth":{"type":"number","title":"Depth","default":10,"x-solidcraft-section":"Depths"},
        "b_ramp":{"type":"number","title":"Ramp angle","default":15,"x-solidcraft-section":"Ramping","x-solidcraft-section-open":false},
        "c_lead":{"type":"number","title":"Lead-in","default":3},
        "d_tabs":{"type":"array","title":"Tab edges","x-solidcraft-selection":{"version":1,"accept":["edge"]},"x-solidcraft-section":"Tabs","x-solidcraft-section-open":false},
        "e_notes":{"type":"boolean","title":"Keep notes","default":true,"x-solidcraft-section":""}
    }});
    let fields = form(&schema).expect("x-solidcraft-section-open keeps scalar and selection fields drawable");
    assert_eq!((fields[0].0.layout.collapsible, fields[0].0.layout.section_folded), (true, false), "sections default to open");
    assert_eq!((fields[1].0.layout.collapsible, fields[1].0.layout.section_folded), (true, true));
    assert_eq!((fields[3].0.layout.collapsible, fields[3].0.layout.section_folded), (true, true), "selection fields also honor section-open");

    let mut h = crate::scenario::Harness::new();
    let mut command = entry("pocket", "edit", json!([]));
    command.input_schema = schema;
    h.app.plugin_menu.listed = vec![listed("carvepath", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(4);

    // Depths starts open; Ramping and Tabs start folded; the divider ends the folded section.
    assert!(crate::scenario::handle_at("plugin_dialog:field:a_depth").is_some(), "default-open section starts expanded");
    assert!(crate::scenario::rect_of("dialog:section:Ramping").is_some(), "folded section heading is still drawn");
    assert!(crate::scenario::handle_at("plugin_dialog:field:b_ramp").is_none(), "section with section-open: false starts folded");
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_lead").is_none(), "subsequent fields in the folded section stay hidden");
    assert!(crate::scenario::rect_of("dialog:section:Tabs").is_some(), "folded selection section heading is drawn");
    assert!(crate::scenario::handle_at("plugin_dialog:field:e_notes").is_some(), "divider ends the folded section");

    // Folded fields keep their values and are still sent when Run executes.
    let sent = params(h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap()).unwrap();
    assert_eq!(sent["a_depth"], 10.0);
    assert_eq!(sent["b_ramp"], 15.0);
    assert_eq!(sent["c_lead"], 3.0);

    // A folded field with an error is still drawn so its problem is never hidden.
    let set_ramp = |h: &mut crate::scenario::Harness, value: Input| {
        let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
        fields.iter_mut().find(|(f, _)| f.key == "b_ramp").unwrap().1 = value;
        h.frames(2);
    };
    set_ramp(&mut h, Input::Typed("steep".into()));
    assert!(crate::scenario::handle_at("plugin_dialog:field:b_ramp").is_some(), "a folded field Run refuses is still drawn");
    set_ramp(&mut h, Input::Number(15.0));
    assert!(crate::scenario::handle_at("plugin_dialog:field:b_ramp").is_none(), "fixing the error hides it again while folded");

    // Clicking the folded section's heading expands it and reveals all of its fields.
    h.step(&json!({"click":{"handle":"dialog:section:Ramping"}})).unwrap();
    h.frames(3);
    assert!(crate::scenario::handle_at("plugin_dialog:field:b_ramp").is_some(), "clicking heading expands folded section");
    assert!(crate::scenario::handle_at("plugin_dialog:field:c_lead").is_some());
}

#[test]
fn described_field_labels_and_values_show_the_same_tooltip() {
    for mut property in [
        json!({"type":"number","default":2}),
        json!({"type":"number"}),
        json!({"type":"integer","default":3}),
        json!({"type":"integer"}),
        json!({"type":"boolean"}),
        json!({"type":"string","enum":["one","two"]}),
        json!({"type":"string"}),
        json!({"type":"string","format":"directory"}),
        json!({"type":"string","x-solidcraft-font":true,"default":"Liberation Sans"}),
        json!({"type":"array","x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
    ] {
        property["title"] = json!("Saw kerf");
        property["description"] = json!("Width removed by the saw blade");
        let mut h = crate::scenario::Harness::new();
        let mut command = entry("cut", "edit", json!([]));
        command.input_schema = json!({"type":"object","required":["kerf"],"properties":{"kerf":property}});
        h.app.plugin_menu.listed = vec![listed("saw", vec![command])];
        h.app.plugin_menu.loaded = true;
        h.app.home.open = false;
        open_entry(&mut h.app, 0, 0);
        h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
        h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        h.frames(4);
        // Selection fields have both an active native picker and an idle pick control.
        let selection = property["type"] == "array";
        for idle in 0..=usize::from(selection) {
            if idle == 1 {
                h.app.dialog = None;
                h.frames(3);
            }
            for label in [true, false] {
                h.frame_with(vec![egui::Event::PointerGone]);
                h.frames(3);
                let at = if label && property["type"] != "boolean" {
                    crate::scenario::rect_of("dialog:label:Saw kerf *").expect("field label").center()
                } else {
                    crate::scenario::handle_at("plugin_dialog:field:kerf").expect("field value")
                };
                h.frame_with(vec![egui::Event::PointerMoved(at)]);
                h.frames(4);
                let context = format!("{property}: label={label}, idle={idle}");
                let mut found = false;
                for shape in &h.shapes {
                    crate::test_support::each_shape(&shape.shape, &mut |shape| {
                        if let egui::Shape::Text(text) = shape {
                            found |= text.galley.text() == "Width removed by the saw blade";
                        }
                    });
                }
                assert!(found, "description is painted on hover: {context}");
            }
        }
    }
}

#[test]
fn fields_without_descriptions_keep_picking_help_and_clipped_label_tooltips() {
    let title = "A long plugin field label that must be clipped in the label column";
    let label = format!("{title} *");
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("cut", "edit", json!([]));
    command.input_schema = json!({"type":"object","required":["kerf"],"properties":{
        "kerf":{"type":"array","title":title,"x-solidcraft-selection":{"version":1,"accept":["edge"]}}
    }});
    h.app.plugin_menu.listed = vec![listed("saw", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
    h.frames(4);
    for idle in [false, true] {
        if idle {
            h.app.dialog = None;
            h.frames(3);
        }
        for hover_label in [false, true] {
            h.frame_with(vec![egui::Event::PointerGone]);
            h.frames(3);
            if hover_label {
                let mut clipped = false;
                for shape in &h.shapes {
                    crate::test_support::each_shape(&shape.shape, &mut |shape| {
                        if let egui::Shape::Text(text) = shape {
                            clipped |= text.galley.text() == label && text.galley.elided;
                        }
                    });
                }
                assert!(clipped, "the label must actually be clipped: idle={idle}");
            }
            let at = if hover_label {
                crate::scenario::rect_of(&format!("dialog:label:{label}")).expect("field label").center()
            } else {
                crate::scenario::handle_at("plugin_dialog:field:kerf").expect("selection value")
            };
            h.frame_with(vec![egui::Event::PointerMoved(at)]);
            h.frames(4);
            let expected = if hover_label { label.as_str() } else { "click edges or faces (click to pick into this input)" };
            let mut found = false;
            for shape in &h.shapes {
                crate::test_support::each_shape(&shape.shape, &mut |shape| {
                    if let egui::Shape::Text(text) = shape {
                        found |= text.galley.text() == expected && !text.galley.elided;
                    }
                });
            }
            assert!(found, "default tooltip is painted: label={hover_label}, idle={idle}, expected={expected}");
        }
    }
}

#[test]
fn choice_options_show_their_titles_and_send_their_values() {
    let schema = json!({"type":"object","properties":{"up":{"type":"string","title":"Up axis","default":"as_is","oneOf":[
        {"const":"as_is","title":"As in the file"},{"const":"stand_up","title":"Stand up (Y-up to Z-up)","description":"Turns the design"},{"const":"raw"}
    ]}}});
    let mut fields = form(&schema).expect("drawn");
    assert_eq!(
        fields[0].0.kind,
        Kind::Choice {
            values: vec!["as_is".into(), "stand_up".into(), "raw".into()],
            titles: vec!["As in the file".into(), "Stand up (Y-up to Z-up)".into(), "raw".into()]
        },
        "an option without a title shows its value"
    );
    assert_eq!(fields[0].1, Input::Choice(Some(0)), "the default, by value");
    fields[0].1 = Input::Choice(Some(1));
    assert_eq!(params(&fields), Ok(json!({"up":"stand_up"})), "the value goes to the plugin, not the title");
    for options in [
        json!([]),
        json!([{"const":1,"title":"One"}]),
        json!([{"const":"a"},{"const":"a","title":"Again"}]),
        json!([{"const":"a","pattern":"x"}]),
        json!([{"title":"No value"}]),
        json!(["a"]),
    ] {
        assert_eq!(form(&json!({"type":"object","properties":{"p":{"type":"string","oneOf":options}}})), None, "{options}");
    }
    assert_eq!(form(&json!({"type":"object","properties":{"p":{"type":"string","enum":["a"],"oneOf":[{"const":"a"}]}}})), None, "not both");
}

#[test]
fn swatch_annotations_preserve_partial_choices_and_const_values() {
    let schema = json!({"type":"object","properties":{"finish":{"type":"string","oneOf":[
        {"const":"oak","title":"Oak","x-solidcraft-swatch":"oak.png"},
        {"const":"walnut","title":"Walnut","x-solidcraft-swatch":7},
        {"const":"plain","title":"Plain"}
    ]}}});
    let mut fields = form(&schema).expect("bad artwork does not disable the dialog");
    assert_eq!(fields[0].0.swatches, [Some("oak.png".into()), None, None]);
    fields[0].1 = Input::Choice(Some(1));
    assert_eq!(params(&fields), Ok(json!({"finish":"walnut"})));
}

#[test]
fn image_annotations_load_as_option_pictures_and_keep_const_values() {
    let schema = json!({"type":"object","properties":{"part":{"type":"string","oneOf":[
        {"const":"elbow","title":"Elbow","x-solidcraft-image":"parts/elbow.png"},
        {"const":"tee","title":"Tee","x-solidcraft-image":7},
        {"const":"plain","title":"Plain"}
    ]}}});
    let mut fields = form(&schema).expect("bad artwork does not disable the dialog");
    assert_eq!(fields[0].0.pictures, [Some("parts/elbow.png".into()), None, None]);
    assert_eq!(fields[0].0.swatches, [None, None, None]);
    assert!(fields[0].0.pictured);
    fields[0].1 = Input::Choice(Some(1));
    assert_eq!(params(&fields), Ok(json!({"part":"tee"})));
}

/// Two full dialog captures, with synthetic artwork generated here, plus pointer selection.
#[test]
fn swatch_dialog_dropdown_and_filtered_grid_render_and_send_const_values() {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("swatches");
    std::fs::create_dir_all(&dir).unwrap();
    for (path, base) in [("oak.png", [137, 61, 23]), ("walnut.jpg", [81, 41, 27])] {
        let pixels = image::RgbImage::from_fn(128, 128, |x, y| {
            let stripe = ((x / 8 + y / 16) % 2) as u8 * 16;
            image::Rgb(base.map(|c| c + stripe))
        });
        pixels.save(dir.join(path)).unwrap();
    }
    let schema = |complete| {
        json!({"type":"object","required":["finish"],"properties":{
            "show_unavailable":{"type":"boolean","default":false},
            "finish":{"type":"string","title":"Finish","oneOf":[
            {"const":"unavailable","title":"Unavailable finish","x-solidcraft-swatch":"walnut.jpg",
             "x-solidcraft-when":{"field":"show_unavailable","eq":true}},
            {"const":"oak","title":"Natural oak","x-solidcraft-swatch":"oak.png"},
            {"const":"walnut","title":"Walnut","x-solidcraft-swatch":"walnut.jpg"},
            if complete { json!({"const":"white","title":"White oak","x-solidcraft-swatch":"oak.png"}) } else { json!({"const":"plain","title":"Plain"}) }
        ]}}})
    };
    let ctx = crate::fonts::test_context();
    let mut textures = std::collections::HashMap::new();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    // The harness's view is larger: the docked card sits at the view's right edge.
    h.app.viewport.rect = Some(bounds);
    let output_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-swatches");
    std::fs::create_dir_all(&output_dir).unwrap();
    let mut tick = 0;
    let mut frame = |app: &mut SolveApp, events: Vec<egui::Event>, capture: Option<&str>| {
        tick += 1;
        solidcraft_ui_registry::clear_handles();
        let mut output =
            ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(tick as f64 / 60.0), events, ..Default::default() }, |ui| {
                ui_kit::scope(ui, |_ui| show(app, &ctx));
            });
        ui_kit::test_textures_update(&mut textures, &output.textures_delta);
        output.textures_delta.clear();
        if let Some(name) = capture {
            let image = ui_kit::test_raster(&ctx, output.shapes, output.pixels_per_point, bounds, &textures);
            assert_eq!(image.dimensions(), (1280, 720));
            image.save(output_dir.join(name)).unwrap();
            if name == "grid-filtered.png"
                && let Some(path) = std::env::var_os("SOLIDCRAFT_PLUGIN_DIALOG_EVIDENCE")
            {
                image.save(path).unwrap();
            }
        }
    };
    let pointer = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]
    };
    for complete in [false, true] {
        let mut command = entry("finish", "read", json!([]));
        command.input_schema = schema(complete);
        let mut plugin = listed(if complete { "grid" } else { "dropdown" }, vec![command]);
        plugin.swatches = Arc::new(std::sync::OnceLock::from(crate::plugin_images::read_swatches(&dir, &plugin.entries)));
        h.app.plugin_menu.listed = vec![plugin];
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, 0);
        for _ in 0..6 {
            frame(&mut h.app, vec![], None);
        }
        let trigger = crate::scenario::handle_at("plugin_dialog:field:finish").unwrap();
        frame(&mut h.app, pointer(trigger, true), None);
        frame(&mut h.app, pointer(trigger, false), None);
        for _ in 0..3 {
            frame(&mut h.app, vec![], None);
        }
        if complete {
            let search = crate::scenario::handle_at("swatch:plugin_field_finish:search").unwrap();
            frame(&mut h.app, pointer(search, true), None);
            frame(&mut h.app, pointer(search, false), None);
            frame(&mut h.app, vec![egui::Event::Text("OaK".into())], None);
            frame(&mut h.app, vec![], Some("grid-filtered.png"));
            assert!(crate::scenario::handle_at("swatch:plugin_field_finish:option:1").is_none(), "Walnut is filtered out");
            assert!(crate::scenario::handle_at("swatch:plugin_field_finish:option:0").is_some());
        } else {
            frame(&mut h.app, vec![], Some("dropdown.png"));
            assert!(crate::scenario::handle_at("swatch:plugin_field_finish:search").is_none());
            assert!(crate::scenario::rect_of("swatch:plugin_field_finish:tile:0").is_some());
            assert!(crate::scenario::rect_of("swatch:plugin_field_finish:tile:1").is_some());
            assert!(crate::scenario::rect_of("swatch:plugin_field_finish:tile:2").is_none());
        }
        let select = crate::scenario::handle_at("swatch:plugin_field_finish:option:2").unwrap();
        frame(&mut h.app, pointer(select, true), None);
        frame(&mut h.app, pointer(select, false), None);
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let (finish, selected) = fields.iter().find(|(field, _)| field.key == "finish").unwrap();
        assert_eq!(finish.available, [1, 2, 3], "conditional choices retain their schema indices");
        assert_eq!(*selected, Input::Choice(Some(3)), "picker index maps back past the unavailable option");
        assert_eq!(params(fields), Ok(json!({"finish": if complete { "white" } else { "plain" }, "show_unavailable":false})));
        frame(&mut h.app, vec![], None);
        assert!(crate::scenario::handle_at("swatch:plugin_field_finish:option:0").is_none(), "selection closes the picker");

        // A stored, now unavailable schema choice must survive drawing either swatch layout.
        h.app.plugin_menu.dialogs.clear();
        open_form(&mut h.app, if complete { "grid" } else { "dropdown" }, "finish", &json!({"finish":"unavailable"})).unwrap();
        for _ in 0..6 {
            frame(&mut h.app, vec![], None);
        }
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let (finish, selected) = fields.iter().find(|(field, _)| field.key == "finish").unwrap();
        assert!(finish.prefilled);
        assert_eq!(finish.available, [1, 2, 3]);
        assert_eq!(*selected, Input::Choice(Some(0)), "drawing preserves the unavailable stored choice");
        assert_eq!(params(fields), Err(Problem::Invalid("Finish".into())), "the stored choice needs correction");

        let trigger = crate::scenario::handle_at("plugin_dialog:field:finish").unwrap();
        frame(&mut h.app, pointer(trigger, true), None);
        frame(&mut h.app, pointer(trigger, false), None);
        for _ in 0..3 {
            frame(&mut h.app, vec![], None);
        }
        let select = crate::scenario::handle_at("swatch:plugin_field_finish:option:2").unwrap();
        frame(&mut h.app, pointer(select, true), None);
        frame(&mut h.app, pointer(select, false), None);
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        assert_eq!(
            fields.iter().find(|(field, _)| field.key == "finish").unwrap().1,
            Input::Choice(Some(3)),
            "an explicit swatch selection corrects the stored choice using its schema index"
        );
        assert_eq!(params(fields), Ok(json!({"finish": if complete { "white" } else { "plain" }, "show_unavailable":false})));
    }
}

/// Synthetic artwork: a missing picture falls back to the option's valid swatch, and a file too
/// large for a swatch is not drawn as one.
#[test]
fn option_swatch_is_the_fallback_for_a_missing_picture_and_oversized_swatches_are_omitted() {
    let mut h = crate::scenario::Harness::new();
    let dir = h.dir.join("fallback");
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbImage::from_pixel(16, 16, image::Rgb([137, 61, 23])).save(dir.join("small.png")).unwrap();
    image::RgbImage::from_pixel(300, 300, image::Rgb([20, 90, 160])).save(dir.join("big.png")).unwrap();
    let mut command = entry("finish", "read", json!([]));
    command.input_schema = json!({"type":"object","properties":{"part":{"type":"string","title":"Part","oneOf":[
        {"const":"a","title":"A","x-solidcraft-image":"missing.png","x-solidcraft-swatch":"small.png"},
        {"const":"b","title":"B","x-solidcraft-swatch":"big.png"},
        {"const":"c","title":"C"}
    ]}}});
    let mut plugin = listed("fallback", vec![command]);
    let artwork = crate::plugin_images::read_swatches(&dir, &plugin.entries);
    assert_eq!(artwork.swatches.keys().collect::<Vec<_>>(), ["small.png"], "the oversized swatch is refused");
    assert!(artwork.pictures.is_empty());
    plugin.swatches = Arc::new(std::sync::OnceLock::from(artwork));
    h.app.plugin_menu.listed = vec![plugin];
    h.app.plugin_menu.loaded = true;
    h.app.plugin_menu.dialogs.clear();
    open_entry(&mut h.app, 0, 0);
    let ctx = crate::fonts::test_context();
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
    // The harness's view is larger: the docked card sits at the view's right edge.
    h.app.viewport.rect = Some(bounds);
    let mut tick = 0;
    let mut frame = |app: &mut SolveApp, events: Vec<egui::Event>| {
        tick += 1;
        solidcraft_ui_registry::clear_handles();
        ctx.run_ui(egui::RawInput { screen_rect: Some(bounds), time: Some(tick as f64 / 60.0), events, ..Default::default() }, |ui| {
            ui_kit::scope(ui, |_ui| show(app, &ctx));
        })
        .drop_without_applying_deltas();
    };
    for _ in 0..6 {
        frame(&mut h.app, vec![]);
    }
    let trigger = crate::scenario::handle_at("plugin_dialog:field:part").unwrap();
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(trigger),
            egui::Event::PointerButton { pos: trigger, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ];
        frame(&mut h.app, events);
    }
    for _ in 0..3 {
        frame(&mut h.app, vec![]);
    }
    assert!(crate::scenario::rect_of("swatch:plugin_field_part:tile:0").is_some(), "the swatch stands in for the missing picture");
    assert!(crate::scenario::rect_of("swatch:plugin_field_part:tile:1").is_none(), "an oversized swatch is not drawn");
}

#[test]
fn other_lists_and_nested_objects_are_not_guessed() {
    for property in [
        // A target list of strings: not body names (only `bodies` and `body_ids` send those).
        json!({"type":"array","items":{"type":"string"}}),
        json!({"type":"object","properties":{"x":{"type":"number"}}}),
        json!({"$ref":"#/definitions/face"}),
        json!({"oneOf":[{"type":"number"},{"type":"string"}]}),
        json!({"type":["number","null"]}),
        json!({"type":"number","enum":[1,2]}),
        json!({"description":"no type"}),
    ] {
        assert_eq!(form(&json!({"type":"object","properties":{"target":property}})), None, "{property}");
    }
    assert_eq!(form(&json!({"type":"array"})), None);
    assert_eq!(form(&json!({"type":"object","required":["missing"],"properties":{}})), None);
}

fn cabinet_schema() -> Value {
    json!({"type":"object","required":["storage","shelf_count","drawer_count"],"properties":{
        "storage":{"type":"string","title":"Inside","default":"shelves","oneOf":[{"const":"shelves","title":"Shelves"},{"const":"drawers","title":"Drawers"}]},
        "shelf_count":{"type":"integer","title":"Shelves","default":3,"minimum":1,"x-solidcraft-visible-when":{"field":"storage","eq":"shelves"}},
        "drawer_count":{"type":"integer","title":"Drawers","default":4,"minimum":1,"x-solidcraft-visible-when":{"field":"storage","eq":"drawers"}},
        "has_back":{"type":"boolean","title":"Back panel","default":true},
        "back_thickness":{"type":"number","title":"Back thickness","default":6.0,"x-solidcraft-enabled-when":{"field":"has_back","eq":true}},
        "size":{"type":"string","title":"Size","default":"small","oneOf":[
            {"const":"small","x-solidcraft-when":{"field":"storage","eq":"shelves"}},
            {"const":"medium","x-solidcraft-when":{"field":"storage","eq":"drawers"}},
            {"const":"large","x-solidcraft-when":{"field":"storage","eq":"drawers"}}],
            "x-solidcraft-defaults":[{"when":{"field":"storage","eq":"drawers"},"value":"large"}]},
        "length":{"type":"number","title":"Length","default":20.0,"x-solidcraft-defaults":[
            {"when":{"field":"storage","eq":"drawers"},"value":30.0},
            {"when":{"field":"storage","eq":"shelves"},"value":20.0}]}
    }})
}

fn set_input(fields: &mut [(Field, Input)], key: &str, input: Input) {
    let (field, value) = fields.iter_mut().find(|(f, _)| f.key == key).unwrap();
    *value = input;
    field.edited = true;
    field.folder_chosen |= field.grant_read;
    refresh_conditions(fields);
}

#[test]
fn dialog_preserves_declared_property_order_when_visibility_changes() {
    let command: solidcraft_engine::plugin::Entry = serde_json::from_str(
        r#"{"name":"make","input_schema":{
            "type":"object","x-solidcraft-field-order":"declared","required":["alpha","extra","zeta"],"properties":{
            "zeta":{"type":"number","default":1},
            "extra":{"type":"number","default":2,"x-solidcraft-visible-when":{"field":"mode","eq":true}},
            "mode":{"type":"boolean","default":false},
            "alpha":{"type":"number","default":3},
            "another_extra":{"type":"number","default":4,"x-solidcraft-visible-when":{"field":"mode","eq":true}}
        }}}"#,
    )
    .unwrap();
    let command = serde_json::from_value(serde_json::to_value(command).unwrap()).unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("ordered", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    let declared = ["zeta", "extra", "mode", "alpha", "another_extra"];
    for show in [false, true, false, true] {
        let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
        set_input(fields, "mode", Input::Boolean(show));
        let keys: Vec<&str> = fields.iter().map(|(field, _)| field.key.as_str()).collect();
        assert_eq!(keys, declared, "evaluation order never moves fields");
        let sent = params(fields).unwrap();
        for key in ["extra", "another_extra"] {
            assert_eq!(sent.get(key).is_some(), show, "hidden fields are omitted from parameters");
        }
        h.frames(4);
        let visible: &[&str] = if show { &declared } else { &["zeta", "mode", "alpha"] };
        let positions: Vec<f32> =
            visible.iter().map(|key| crate::scenario::handle_at(&format!("plugin_dialog:field:{key}")).expect("visible field").y).collect();
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "fields are drawn in declared order: {visible:?} at {positions:?}");
        for key in ["extra", "another_extra"] {
            assert_eq!(crate::scenario::handle_at(&format!("plugin_dialog:field:{key}")).is_some(), show);
        }
    }
}

#[test]
fn unrecorded_dialog_fields_keep_required_then_alphabetical_order() {
    for order in [None, Some(vec!["zeta".to_owned(), "missing".to_owned()])] {
        let mut command = entry("make", "edit", json!([]));
        command.input_schema = json!({"type":"object","x-solidcraft-field-order":"declared","required":["z_required","a_required"],"properties":{
            "zeta":{"type":"number","default":1},
            "z_required":{"type":"number","default":2},
            "alpha":{"type":"number","default":3},
            "a_required":{"type":"number","default":4}
        }});
        if let Some(order) = &order {
            command.input_property_order.insert(String::new(), order.clone());
        }
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = vec![listed("ordered", vec![command])];
        h.app.plugin_menu.loaded = true;
        open_entry(&mut h.app, 0, 0);
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let keys: Vec<&str> = fields.iter().map(|(field, _)| field.key.as_str()).collect();
        let expected = if order.is_some() { ["zeta", "z_required", "a_required", "alpha"] } else { ["z_required", "a_required", "alpha", "zeta"] };
        assert_eq!(keys, expected, "unrecorded keys retain their existing order, and stale recorded keys are ignored");
    }
}

#[test]
fn dialog_field_order_and_initial_picks_require_explicit_opt_in() {
    let command: solidcraft_engine::plugin::Entry = serde_json::from_str(
        r#"{"name":"make","input_schema":{"type":"object","required":["a_pick","z_pick","b_required"],"properties":{
            "zeta":{"type":"number","default":1},
            "z_pick":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["body"]}},
            "a_pick":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["body"]}},
            "alpha":{"type":"number","default":2},
            "b_required":{"type":"number","default":3}
        }}}"#,
    )
    .unwrap();
    for declared in [false, true] {
        let mut command = command.clone();
        assert_eq!(command.input_property_order[""], ["zeta", "z_pick", "a_pick", "alpha", "b_required"]);
        if declared {
            command.input_schema["x-solidcraft-field-order"] = json!("declared");
        }
        let mut h = crate::scenario::Harness::new();
        let picked = Sel::Body { name: "Part".into() };
        h.app.session.selection.push(picked.clone());
        h.app.plugin_menu.listed = vec![listed("ordered", vec![command])];
        h.app.plugin_menu.loaded = true;
        open_entry(&mut h.app, 0, 0);
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let keys: Vec<&str> = fields.iter().map(|(field, _)| field.key.as_str()).collect();
        let expected =
            if declared { ["zeta", "z_pick", "a_pick", "alpha", "b_required"] } else { ["a_pick", "z_pick", "b_required", "alpha", "zeta"] };
        assert_eq!(keys, expected, "recording declaration order alone does not opt in");
        let first = if declared { "z_pick" } else { "a_pick" };
        for key in ["a_pick", "z_pick"] {
            let input = &fields.iter().find(|(field, _)| field.key == key).unwrap().1;
            let picks = if key == first { vec![picked.clone()] } else { Vec::new() };
            assert_eq!(input, &Input::Selection(picks), "only the first selection field receives existing viewport picks");
        }
    }
}

#[test]
fn conditional_dialog_fields_hide_disable_reset_and_follow_defaults_until_edited() {
    let mut fields = form(&cabinet_schema()).expect("conditional form");
    assert_eq!(params(&fields).unwrap().get("drawer_count"), None);
    set_input(&mut fields, "storage", Input::Choice(Some(1)));
    let sent = params(&fields).unwrap();
    assert_eq!(sent.get("shelf_count"), None);
    assert_eq!(sent["drawer_count"], 4);
    assert_eq!(sent["size"], "large", "matching default before first valid choice");
    assert_eq!(sent["length"], 30.0);
    set_input(&mut fields, "has_back", Input::Boolean(false));
    assert!(!fields.iter().find(|(f, _)| f.key == "back_thickness").unwrap().0.enabled);
    assert_eq!(params(&fields).unwrap()["back_thickness"], 6.0, "disabled values are sent");
    set_input(&mut fields, "length", Input::Number(42.0));
    set_input(&mut fields, "storage", Input::Choice(Some(0)));
    assert_eq!(params(&fields).unwrap()["length"], 42.0, "custom value survives");
    assert_eq!(params(&fields).unwrap()["size"], "small", "an unavailable custom choice resets");
}

#[test]
fn conditional_swatches_keep_defaults_visibility_and_enabled_state() {
    let mut schema = cabinet_schema();
    let size = &mut schema["properties"]["size"];
    for (option, path) in size["oneOf"].as_array_mut().unwrap().iter_mut().zip(["small.png", "medium.jpg", "large.png"]) {
        option["x-solidcraft-swatch"] = json!(path);
    }
    size["x-solidcraft-visible-when"] = json!({"field":"has_back","eq":true});
    size["x-solidcraft-enabled-when"] = json!({"field":"storage","eq":"shelves"});
    let mut fields = form(&schema).expect("conditions and swatches are supported together");
    let size = |fields: &[(Field, Input)]| fields.iter().find(|(f, _)| f.key == "size").unwrap().clone();
    assert_eq!(size(&fields).0.swatches, [Some("small.png".into()), Some("medium.jpg".into()), Some("large.png".into())]);
    set_input(&mut fields, "storage", Input::Choice(Some(1)));
    assert_eq!(size(&fields).0.available, [1, 2]);
    assert!(!size(&fields).0.enabled);
    assert_eq!(params(&fields).unwrap()["size"], "large", "a disabled swatch field still sends its conditional default");
    set_input(&mut fields, "has_back", Input::Boolean(false));
    assert!(!size(&fields).0.visible);
    assert!(params(&fields).unwrap().get("size").is_none(), "hidden swatch fields are omitted");
    set_input(&mut fields, "has_back", Input::Boolean(true));
    set_input(&mut fields, "size", Input::Choice(Some(1)));
    set_input(&mut fields, "storage", Input::Choice(Some(0)));
    assert!(size(&fields).0.enabled);
    assert_eq!(params(&fields).unwrap()["size"], "small", "an unavailable swatch choice resets to the matching default");
}

#[test]
fn conditional_choices_reset_in_schema_order_and_recover_after_no_available_options() {
    let schema = json!({"type":"object","required":["size"],"properties":{
        "mode":{"type":"string","enum":["a","b","none"],"default":"a"},
        "size":{"type":"string","default":"one","oneOf":[
            {"const":"one","x-solidcraft-when":{"field":"mode","eq":"a"}},
            {"const":"two","x-solidcraft-when":{"field":"mode","eq":"b"}},
            {"const":"three","x-solidcraft-when":{"field":"mode","eq":"b"}}]}
    }});
    let mut fields = form(&schema).unwrap();
    set_input(&mut fields, "mode", Input::Choice(Some(1)));
    assert_eq!(params(&fields).unwrap()["size"], "two");
    set_input(&mut fields, "mode", Input::Choice(Some(2)));
    assert_eq!(params(&fields), Err(Problem::Missing("size".into())));
    set_input(&mut fields, "mode", Input::Choice(Some(1)));
    assert_eq!(params(&fields).unwrap()["size"], "two");
}

#[test]
fn conditional_defaults_cascade_and_hidden_empty_fields_do_not_gate_run() {
    let schema = json!({"type":"object","required":["empty"],"properties":{
        "z_mode":{"type":"boolean","default":false},
        "b_value":{"type":"integer","default":1,"x-solidcraft-defaults":[{"when":{"field":"z_mode","eq":true},"value":2}]},
        "a_value":{"type":"integer","default":10,"x-solidcraft-defaults":[{"when":{"field":"b_value","eq":2},"value":20}]},
        "empty":{"type":"number","x-solidcraft-visible-when":{"field":"z_mode","eq":false}}
    }});
    let mut fields = form(&schema).unwrap();
    assert_eq!(params(&fields), Err(Problem::Missing("empty".into())));
    set_input(&mut fields, "z_mode", Input::Boolean(true));
    assert_eq!(params(&fields), Ok(json!({"z_mode":true,"b_value":2,"a_value":20})));
}

#[test]
fn conditional_dialog_and_composed_input_share_hidden_controllers() {
    let controller = json!({"gate":{"type":"boolean","default":false},"mode":{"type":"boolean","default":true,"x-solidcraft-visible-when":{"field":"gate","eq":true}}});
    let dependent = json!({"mode":{"type":"boolean"},"secret":{"type":"integer","default":7,"x-solidcraft-visible-when":{"field":"mode","eq":true}}});
    let composed =
        json!({"type":"object","additionalProperties":true,"properties":controller,"oneOf":[{"required":["secret"],"properties":dependent}]});
    // Composition remains a CLI/agent form. Its equivalent dialog must send the same values.
    let mut flat = json!({"type":"object","required":["secret"],"properties":controller});
    flat["properties"]["secret"] = dependent["secret"].clone();
    let mut fields = form(&flat).unwrap();
    for gate in [false, true, false] {
        set_input(&mut fields, "gate", Input::Boolean(gate));
        let expected = if gate { json!({"gate":true,"mode":true,"secret":7}) } else { json!({"gate":false}) };
        assert_eq!(params(&fields), Ok(expected));
        let secret = if gate { json!(7) } else { json!("hidden") };
        assert_eq!(solidcraft_engine::plugin::check_input(&composed, &json!({"gate":gate,"mode":true,"secret":secret})), Ok(()));
        for key in ["mode", "secret"] {
            assert_eq!(fields.iter().find(|(f, _)| f.key == key).unwrap().0.visible, gate);
        }
    }
}

#[test]
fn invalid_conditional_dialog_schemas_leave_run_off() {
    for condition in [json!({"field":"missing","eq":true}), json!({"field":"a","eq":1})] {
        assert!(form(&json!({"type":"object","properties":{"a":{"type":"number","x-solidcraft-visible-when":condition}}})).is_none());
    }
}

fn hook_dialog_harness() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("lookup", "read", json!([]));
    command.dialog_hook = true;
    command.input_schema = json!({"type":"object","required":["width"],"properties":{
        "width":{"type":"number","title":"Width","default":1,"minimum":1},
        "size":{"type":"string","title":"Size","default":"large","oneOf":[{"const":"small"},{"const":"large"}]}
    }});
    h.app.plugin_menu.listed = vec![listed("lookup", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h
}

#[test]
fn tool_form_plugin_cancel_preserves_metadata_and_close_hides_panel() {
    use crate::{module_host::Describe, ui_intent::ModuleId};
    let mut h = hook_dialog_harness();
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook = None;
    h.frames(3);
    let key = format!("tool:plugin:{}", h.app.plugin_menu.dialog().unwrap().id);
    let describe =
        |h: &crate::scenario::Harness| h.app.describe_modules(&h.ctx, Describe { module: Some(ModuleId::new(&key).unwrap()), all: false }).unwrap();
    let instance = describe(&h)["modules"][0]["instance"].clone();
    let set = |h: &mut crate::scenario::Harness, phase| {
        let (tx, rx) = std::sync::mpsc::channel();
        let p = json!({"node":format!("{key}/plugin_field_width"),"instance":instance,"act":{"set":{"number":2.0}},"phase":phase});
        h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
        h.frames(2);
        rx.try_recv().unwrap()["result"]["results"][0]["outcome"].clone()
    };
    let width = |h: &crate::scenario::Harness| {
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let field = &fields.iter().find(|(f, _)| f.key == "width").unwrap().0;
        (params(fields).unwrap()["width"].clone(), field.edited, field.folder_chosen)
    };
    assert_eq!(set(&mut h, "live"), "handled");
    assert_eq!(width(&h).0, json!(2.0));
    assert_eq!(set(&mut h, "cancel"), "handled");
    assert_eq!(width(&h), (json!(1.0), false, false));
    assert_eq!(set(&mut h, "live"), "handled");
    assert_eq!(set(&mut h, "commit"), "handled");
    assert_eq!(width(&h), (json!(2.0), true, false));
    h.app.plugin_menu.dialogs.clear();
    assert_eq!(describe(&h)["modules"], json!([]));
    assert_eq!(set(&mut h, "commit"), "stale");
}

#[test]
fn restore_entry_defaults_clears_edits_and_refreshes_the_hook_once() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let update = computed_hook_reply(dialog);
    assert!(apply_hook_reply(dialog, 0, update));
    set_input(dialog.fields.as_mut().unwrap(), "width", Input::Number(42.0));
    set_input(dialog.fields.as_mut().unwrap(), "size", Input::Choice(Some(0)));
    restore_defaults(dialog);
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap(), json!({"width":1.0,"size":"large"}));
    assert!(dialog.fields.as_ref().unwrap().iter().all(|(field, _)| !field.edited));
    let generation = dialog.hook.as_ref().unwrap().generation;
    assert_eq!(generation, 1, "restore requests exactly one new hook generation");
    let stale = computed_hook_reply(dialog);
    assert!(!apply_hook_reply(dialog, 0, stale), "pre-reset suggestions cannot return");
    let update = computed_hook_reply(dialog);
    let (send, receive) = std::sync::mpsc::channel();
    let hook = dialog.hook.as_mut().unwrap();
    hook.pending = Some((generation, receive));
    hook.submitted = Some(generation);
    send.send(Ok(update)).unwrap();
    poll_hooks(&mut h.app, &h.ctx);
    poll_hooks(&mut h.app, &h.ctx);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap(), json!({"width":24.0,"size":"large"}));
    let hook = dialog.hook.as_ref().unwrap();
    assert_eq!(hook.generation, generation);
    assert_eq!(hook.submitted, Some(generation));
    assert!(hook.pending.is_none(), "the suggestion does not schedule another hook");
    assert!(dialog.running.is_none(), "restore never runs the entry");
}

#[test]
fn restore_entry_defaults_preserves_declared_field_order() {
    let command: solidcraft_engine::plugin::Entry = serde_json::from_str(
        r#"{"name":"make","input_schema":{
            "type":"object","x-solidcraft-field-order":"declared","properties":{
            "zeta":{"type":"number","default":1},
            "alpha":{"type":"number","default":2}
        }}}"#,
    )
    .unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("ordered", vec![command])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    set_input(dialog.fields.as_mut().unwrap(), "zeta", Input::Number(42.0));
    restore_defaults(dialog);
    let fields = dialog.fields.as_ref().unwrap();
    let keys: Vec<&str> = fields.iter().map(|(field, _)| field.key.as_str()).collect();
    assert_eq!(keys, ["zeta", "alpha"], "restoring values must not reorder the dialog");
    assert_eq!(params(fields).unwrap(), json!({"zeta":1.0,"alpha":2.0}));
    assert!(fields.iter().all(|(field, _)| !field.edited));
}

#[test]
fn restore_entry_defaults_is_available_even_without_changes() {
    let mut h = hook_dialog_harness();
    // No hook work is needed to exercise the unchanged form's button.
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook = None;
    // The floating window first measures its contents; exercise its first visible frame,
    // as the importer defaults test does, without editing any input in between.
    h.frames(2);
    assert!(crate::scenario::handle_at("plugin_dialog:defaults").is_some(), "the unchanged form exposes Restore defaults before any click");
    h.step(&json!({"click":{"handle":"plugin_dialog:defaults"}})).unwrap();
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap(), json!({"width":1.0,"size":"large"}));
    assert!(dialog.fields.as_ref().unwrap().iter().all(|(field, _)| !field.edited));
    assert!(dialog.running.is_none());
}

fn computed_hook_reply(dialog: &EntryDialog) -> solidcraft_engine::plugin::dialog::Update {
    let hook = dialog.hook.as_ref().unwrap();
    solidcraft_engine::plugin::dialog::apply(
        &hook.schema,
        &json!({"width":1,"size":"large"}),
        &Default::default(),
        Some(r#"{"width":{"default":24},"size":{"choices":["large"]}}"#),
        false,
    )
    .unwrap()
}

#[test]
fn exporter_dialog_keeps_hook_values_and_waits_for_its_session_before_showing_completion() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.writes = Some(vec!["smp".into()]);
    let update = computed_hook_reply(dialog);
    assert!(apply_hook_reply(dialog, 0, update));
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["width"], 24.0);
    deliver_form_reply(&mut h.app, json!({"ok":true,"result":{"path":"bracket.smp","warnings":["export note"]}}));
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    poll(&mut h.app);
    assert!(h.app.plugin_menu.dialog().unwrap().running.as_ref().unwrap().received.is_some());
    crate::documents::switch(&mut h.app, 0);
    poll(&mut h.app);
    assert!(h.app.plugin_menu.dialogs.is_empty());
    let (message, _, error) = h.app.status.as_ref().unwrap();
    assert!(!*error);
    assert!(message.contains("bracket.smp") && message.contains("export note"));
}

/// An exporter says where it wrote. A file named like an English engine sentence keeps its name in
/// German, and the plugin's own note after it is still translated on its own.
#[cfg(unix)]
#[test]
fn german_exporter_status_keeps_a_stitch_diagnostic_file_name() {
    crate::i18n::install();
    let mut h = hook_dialog_harness();
    h.app.preferences.language = "de".into();
    let _language = solidcraft_ui_text::scope("de");
    let sentence = "Stitch result `A` remains open (boundary edges: 2).";
    let stitch = crate::i18n::tr_diagnostic(sentence);
    assert_ne!(stitch, sentence, "the sample is a known engine sentence");
    let path = format!("/work/{sentence}smp");
    h.app.plugin_menu.dialogs.last_mut().unwrap().writes = Some(vec!["smp".into()]);
    deliver_form_reply(&mut h.app, json!({"ok":true,"result":{"path": path, "warnings":[sentence]}}));
    poll(&mut h.app);
    let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
    assert_eq!(status, format!("{} · {stitch}", tr!("plugin_export.done", path = &path)));
}

#[test]
fn export_save_callback_queues_for_the_dialogs_original_session() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let (id, session) = (dialog.id, dialog.session);
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    queue(&mut h.app, id, json!({"command":"file.export","params":{"path":"bracket.smp"}}), None);
    let request = h.app.control_held.pop_back().unwrap();
    assert_eq!(h.app.plugin_menu.pending.last(), Some(&(request.serial, session)));
    assert!(check_dispatch(&mut h.app, &request).is_err(), "a file picker cannot redirect an export to another design");
    h.app.plugin_menu.dialogs.clear();
    queue(&mut h.app, id, json!({"command":"file.export","params":{}}), None);
    assert!(h.app.control_held.is_empty(), "a dismissed dialog cannot queue an export");
}

/// Run pressed before the dialog hook has answered waits for it and sends the values it gives, not
/// those the form opened with (a plugin's 5 mm depth became 1.5 mm, with no message). A hook that
/// fails stops the run with a message, and pressed again it uses the values shown. Cancel runs nothing.
#[test]
fn run_waits_for_the_dialog_hooks_answer() {
    for (answer, width) in [(Some(true), Some(24.0)), (Some(false), Some(1.0)), (None, None)] {
        let mut h = hook_dialog_harness();
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        let update = computed_hook_reply(dialog);
        let (send, receive) = std::sync::mpsc::channel();
        let hook = dialog.hook.as_mut().unwrap();
        hook.submitted = Some(hook.generation);
        hook.pending = Some((hook.generation, receive));
        // Never "still computing": that line, due after 500 ms, moves the buttons.
        hook.changed_at = f64::INFINITY;
        h.frames(2);
        h.step(&json!({"click":{"handle":"plugin_dialog:run"}})).unwrap();
        h.frames(2);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.run_when_settled && dialog.running.is_none() && dialog.error.is_none());
        assert!(h.app.control_held.is_empty(), "nothing runs before the hook answers");
        let Some(answered) = answer else {
            h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
            assert!(h.app.plugin_menu.dialogs.is_empty() && h.app.control_held.is_empty(), "Cancel gives up the waiting run");
            continue;
        };
        send.send(if answered { Ok(update) } else { Err("the hook failed".into()) }).unwrap();
        poll_hooks(&mut h.app, &h.ctx);
        run_settled(&mut h.app);
        if !answered {
            let dialog = h.app.plugin_menu.dialog().unwrap();
            assert_eq!(dialog.error.as_deref(), Some(tr!(h.app, "ui.plugin_hook_no_answer")), "the form says why nothing ran");
            assert!(!dialog.busy() && h.app.control_held.is_empty(), "the values from before the hook are not used unseen");
            run(&mut h.app).unwrap();
        }
        let request = h.app.control_held.pop_back().expect("the run is sent once the hook has answered");
        assert_eq!(request.params["params"]["params"]["width"].as_f64(), width, "{}", request.params);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.running.is_some() && !dialog.run_when_settled);
        run_settled(&mut h.app);
        assert!(h.app.control_held.is_empty(), "it runs once");
    }
}

/// The line that says a slow hook is still computing comes in 500 ms after the last change and moves
/// the buttons down. When that is between finding Cancel and pressing it, the press is still on Cancel.
#[test]
fn cancel_is_pressed_where_the_waiting_line_moved_it() {
    let mut h = hook_dialog_harness();
    let (_send, receive) = std::sync::mpsc::channel();
    let hook = h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap();
    hook.submitted = Some(hook.generation);
    hook.pending = Some((hook.generation, receive));
    hook.changed_at = f64::INFINITY;
    h.frames(3);
    let before = crate::scenario::handle_at("plugin_dialog:cancel").unwrap();
    // Due from the next frame on.
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap().changed_at = crate::now_ms() - 500.0;
    h.step(&json!({"move":{"handle":"plugin_dialog:cancel"}})).unwrap();
    let after = crate::scenario::handle_at("plugin_dialog:cancel").unwrap();
    assert!(after.y > before.y + 10.0, "the line moves the buttons: {before:?} {after:?}");
    // The same with a click.
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap().changed_at = f64::INFINITY;
    h.frames(3);
    assert_eq!(crate::scenario::handle_at("plugin_dialog:cancel"), Some(before));
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap().changed_at = crate::now_ms() - 500.0;
    h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
    assert!(h.app.plugin_menu.dialogs.is_empty(), "Cancel closes the form");
}

/// The values the hook gives are checked in the background before they can run: a waiting Run waits
/// for that too, instead of taking "checking" for a refusal and never running.
#[test]
fn a_waiting_run_outlasts_the_check_of_the_hooks_values() {
    let mut h = hook_dialog_harness();
    let guard =
        solidcraft_engine::schema::plugin::FormGuard { document_id: h.app.session.document_id.clone(), revision: h.app.session.design_revision() };
    h.app.plugin_menu.dialogs.last_mut().unwrap().form_guard = Some(guard);
    checked_prefill(&h.app);
    let (send, receive) = std::sync::mpsc::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let update = computed_hook_reply(dialog);
    let hook = dialog.hook.as_mut().unwrap();
    hook.submitted = Some(hook.generation);
    hook.pending = Some((hook.generation, receive));
    let id = dialog.id;
    run_dialog(&mut h.app, id).unwrap();
    h.app.plugin_menu.dialogs.last_mut().unwrap().validation_gate = Some(Arc::new(std::sync::Mutex::new(wait)));
    send.send(Ok(update)).unwrap();
    poll_hooks(&mut h.app, &h.ctx);
    run_settled(&mut h.app);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    assert!(dialog.checking() && dialog.run_when_settled && dialog.error.is_none(), "still waiting: {:?}", dialog.error);
    assert!(h.app.control_held.is_empty());
    release.send(()).unwrap();
    checked_prefill(&h.app);
    run_settled(&mut h.app);
    let request = h.app.control_held.pop_back().expect("the run is sent once the values are checked");
    assert_eq!(request.params["params"]["params"]["width"].as_f64(), Some(24.0), "{}", request.params);
}

/// Run waits with the picks it was pressed with: picking in the view stops at once, so a later click
/// cannot change what runs.
#[test]
fn a_waiting_run_keeps_the_picks_it_was_pressed_with() {
    let mut h = box_and_pick_plugin();
    h.app.plugin_menu.listed[0].entries[0].dialog_hook = true;
    h.app.plugin_menu.listed[0].entries[0].input_schema["required"] = json!(["edges"]);
    open_dialog(&mut h);
    let (_send, receive) = std::sync::mpsc::channel();
    let hook = h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap();
    hook.submitted = Some(hook.generation);
    hook.pending = Some((hook.generation, receive));
    let id = h.app.plugin_menu.dialog().unwrap().id;
    assert_eq!(picking(&h.app), Some(id));
    h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
    h.frames(2);
    let picked = picks(&h);
    assert_eq!(picked[0].len(), 1, "one edge is picked: {picked:?}");
    run(&mut h.app).unwrap();
    assert_eq!(picking(&h.app), None, "picking stops when Run is pressed");
    h.step(&json!({"click":{"world":[20,10,10]}})).unwrap();
    h.frames(2);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(dialog.run_when_settled && dialog.error.is_none() && h.app.control_held.is_empty());
    assert_eq!(picks(&h), picked, "a click while it waits is not a pick");
    let hook = h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap();
    hook.pending = None;
    hook.submitted = Some(hook.generation);
    run_settled(&mut h.app);
    let request = h.app.control_held.pop_back().expect("the run is sent once the hook has answered");
    assert_eq!(request.params["params"]["params"]["edges"].as_array().map(Vec::len), Some(1), "{}", request.params);
}

/// A value typed right before Run is one the hook has not seen: Run waits for that answer too.
#[test]
fn run_waits_for_the_dialog_hook_to_see_the_last_edit() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let update = computed_hook_reply(dialog);
    assert!(apply_hook_reply(dialog, 0, update));
    assert!(!dialog.hook_unsettled());
    set_input(dialog.fields.as_mut().unwrap(), "width", Input::Number(42.0));
    run(&mut h.app).unwrap();
    assert!(h.app.plugin_menu.dialog().unwrap().run_when_settled && h.app.control_held.is_empty());
}

#[test]
fn dialog_hook_drops_stale_generations_and_never_overwrites_user_edits() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let reply = computed_hook_reply(dialog);
    dialog.hook.as_mut().unwrap().generation = 2;
    assert!(!apply_hook_reply(dialog, 1, reply.clone()));
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], 1.0);
    set_input(dialog.fields.as_mut().unwrap(), "width", Input::Number(42.0));
    assert!(apply_hook_reply(dialog, 2, reply));
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], 42.0);
}

#[test]
fn dialog_hook_prefilled_values_stay_protected_and_hidden_values_are_validated() {
    let mut h = hook_dialog_harness();
    h.app.plugin_menu.dialogs.clear();
    open_form(&mut h.app, "lookup", "lookup", &json!({"width":42,"size":"small"})).unwrap();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let fields = dialog.fields.as_ref().unwrap();
    let protected = fields.iter().filter(|(field, _)| field.edited).map(|(field, _)| field.key.clone()).collect();
    let update = solidcraft_engine::plugin::dialog::apply(
        &dialog.hook.as_ref().unwrap().schema,
        &hook_values(fields),
        &protected,
        Some(r#"{"width":{"visible":false,"default":24,"hint":"Computed width"},"size":{"enabled":false,"choices":["large"]}}"#),
        false,
    )
    .unwrap();
    assert!(apply_hook_reply(dialog, 0, update));
    let fields = dialog.fields.as_ref().unwrap();
    let (width, value) = fields.iter().find(|(field, _)| field.key == "width").unwrap();
    assert!(!width.visible && width.prefilled && width.edited);
    assert_eq!(*value, Input::Number(42.0), "a hook default must not replace a stored value");
    assert_eq!(width.hint.as_deref(), Some("Computed width"));
    let (size, value) = fields.iter().find(|(field, _)| field.key == "size").unwrap();
    assert!(!size.enabled);
    assert_eq!(size.available, [1]);
    assert_eq!(*value, Input::Choice(Some(0)), "an unavailable stored choice remains visible for correction");
    checked_prefill(&h.app);
    let errors = h.app.plugin_menu.dialog().unwrap().field_errors(&h.app);
    assert!(errors.contains_key("size"), "a narrowed stored choice is invalid");
    assert!(!errors.contains_key("width"), "a hook-hidden required value is still sent and validated");

    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    set_input(dialog.fields.as_mut().unwrap(), "size", Input::Choice(Some(1)));
    checked_prefill(&h.app);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"width":42.0,"size":"large"}));
}

/// #23623: a dialog hook's `hint` is drawn under its field while the reply stands, where the user
/// sees it, and leaves with a reply that drops it; the field's `description` stays its tooltip.
#[test]
fn dialog_hook_hints_show_under_their_field_while_the_reply_stands() {
    let mut h = hook_dialog_harness();
    let hint = "The part is d25 and the pipe d110: reducers are added";
    let reply = |dialog: &EntryDialog, patch: &str| {
        let hook = dialog.hook.as_ref().unwrap();
        solidcraft_engine::plugin::dialog::apply(&hook.schema, &json!({"width":1,"size":"large"}), &Default::default(), Some(patch), false).unwrap()
    };
    let drawn = |h: &crate::scenario::Harness, dialog: &mut EntryDialog| {
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, dialog, None, &mut None, &mut None);
        });
        crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_owned()).collect::<Vec<_>>()
    };
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    assert!(!drawn(&h, &mut dialog).iter().any(|t| t == hint));
    let update = reply(&dialog, &format!(r#"{{"width":{{"hint":"{hint}"}}}}"#));
    assert!(apply_hook_reply(&mut dialog, 0, update));
    let width = &dialog.fields.as_ref().unwrap().iter().find(|(f, _)| f.key == "width").unwrap().0;
    assert_eq!((width.hint.as_deref(), width.tip.as_deref()), (Some(hint), None), "the hint is not the tooltip");
    assert!(drawn(&h, &mut dialog).iter().any(|t| t == hint), "the hint is visible text under the field");
    // A later reply without it takes it away.
    dialog.hook.as_mut().unwrap().generation = 1;
    let update = reply(&dialog, r#"{"width":{"default":24}}"#);
    assert!(apply_hook_reply(&mut dialog, 1, update));
    assert!(!drawn(&h, &mut dialog).iter().any(|t| t == hint));
}

/// #29076: a slow plugin preview says it is being made, under the Preview box; a preview that
/// has only just started shows no line, so the rows under it do not jump.
#[test]
fn a_slow_plugin_preview_says_it_is_being_made() {
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("carve", "edit", json!([]));
    command.input_schema = json!({"type":"object","properties":{"depth":{"type":"number","title":"Depth","default":2}}});
    h.app.plugin_menu.listed = vec![listed("carve", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    let line = tr!("ui.plugin_preview_working");
    let drawn = |h: &mut crate::scenario::Harness| {
        let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
        h.app.plugin_menu.previewed = Some(dialog.id);
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, &mut dialog, None, &mut None, &mut None);
        });
        h.app.plugin_menu.dialogs.push(dialog);
        crate::test_support::text_shapes(&output).any(|t| t.galley.text() == line)
    };
    assert!(!drawn(&mut h), "nothing runs: no line");
    let _fresh = h.app.preview.plugin_run_for_tests(50.0);
    assert!(!drawn(&mut h), "a preview just started shows no line");
    let _slow = h.app.preview.plugin_run_for_tests(2_000.0);
    assert!(drawn(&mut h), "a slow preview says it is being made");
    h.app.plugin_menu.dialogs[0].preview = false;
    assert!(!drawn(&mut h), "Preview off: no line");
}

#[test]
fn dialog_hook_defaults_take_precedence_after_computed_controllers_change() {
    let schema = json!({"type":"object","properties":{
        "mode":{"type":"boolean","default":false},
        "width":{"type":"number","default":3,"x-solidcraft-defaults":[{"when":{"field":"mode","eq":true},"value":6}]}
    }});
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    let update = solidcraft_engine::plugin::dialog::apply(
        &schema,
        &json!({}),
        &Default::default(),
        Some(r#"{"mode":{"value":true},"width":{"default":24}}"#),
        false,
    )
    .unwrap();
    apply_hook_reply(dialog, 0, update);
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap(), json!({"mode":true,"width":24.0}));
    refresh_conditions(dialog.fields.as_mut().unwrap());
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], 24.0);
}

#[test]
fn dialog_hook_narrowing_preserves_an_edited_choice_until_the_user_selects_an_available_one() {
    for artwork in ["none", "partial", "complete"] {
        let mut h = hook_dialog_harness();
        let plugin = &mut h.app.plugin_menu.listed[0];
        let options = &mut plugin.entries[0].input_schema["properties"]["size"]["oneOf"];
        *options = json!([{"const":"small"},{"const":"medium"},{"const":"large"}]);
        if artwork != "none" {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([100, 150, 200, 255])).save(h.dir.join("size.png")).unwrap();
            options[2]["x-solidcraft-swatch"] = json!("size.png");
            if artwork == "complete" {
                options[1]["x-solidcraft-swatch"] = json!("size.png");
            }
            plugin.swatches = Arc::new(std::sync::OnceLock::from(crate::plugin_images::read_swatches(&h.dir, &plugin.entries)));
            assert_eq!(plugin.swatches.get().unwrap().swatches.len(), 1, "the swatch path must be exercised");
        }
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, 0);
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        set_input(dialog.fields.as_mut().unwrap(), "size", Input::Choice(Some(0)));
        let update = solidcraft_engine::plugin::dialog::apply(
            &dialog.hook.as_ref().unwrap().schema,
            &json!({"width":1,"size":"small"}),
            &std::collections::BTreeSet::from(["size".into()]),
            Some(r#"{"size":{"choices":["medium","large"]}}"#),
            false,
        )
        .unwrap();
        apply_hook_reply(dialog, 0, update);
        h.frames(3);
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        let (field, input) = fields.iter().find(|(f, _)| f.key == "size").unwrap();
        assert_eq!(field.available, [1, 2]);
        assert_eq!(scalar_value(field, input), Some(json!("small")), "painting must not replace an edited choice: {artwork}");
        assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err());
        h.step(&json!({"click":{"handle":"plugin_dialog:field:size"}})).unwrap();
        let option = if artwork == "none" { "dialog:Size:large" } else { "swatch:plugin_field_size:option:1" };
        h.step(&json!({"click":{"handle":option}})).unwrap();
        let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
        assert_eq!(fields.iter().find(|(f, _)| f.key == "size").unwrap().1, Input::Choice(Some(2)), "picker indices map to schema indices");
        assert_eq!(params(fields).unwrap()["size"], "large");
    }
}

#[test]
fn dialog_hook_lists_a_strings_choices_by_title_and_sends_the_chosen_value() {
    let mut h = hook_dialog_harness();
    let plugin = &mut h.app.plugin_menu.listed[0];
    plugin.entries[0].input_schema["properties"]["tool"] = json!({"type":"string","title":"Tool","default":"T9","x-solidcraft-choices":"hook"});
    h.app.plugin_menu.dialogs.clear();
    open_entry(&mut h.app, 0, 0);
    let drawn = |h: &crate::scenario::Harness, dialog: &mut EntryDialog| {
        let output = form_frame(&h.ctx, |ui| {
            let _ = body(&h.app, ui, dialog, None, &mut None, &mut None);
        });
        crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_owned()).collect::<Vec<_>>()
    };
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let field = &dialog.fields.as_ref().unwrap().iter().find(|(f, _)| f.key == "tool").unwrap().0;
    assert!(field.listed && matches!(field.kind, Kind::Text { .. }), "a text box until the hook lists choices");
    assert!(!drawn(&h, &mut dialog).iter().any(|t| t == "T2 1/4 in end mill"));
    let update = solidcraft_engine::plugin::dialog::apply(
        &dialog.hook.as_ref().unwrap().schema,
        &json!({"width":1,"size":"large","tool":"T9"}),
        &Default::default(),
        Some(r#"{"tool":{"choices":[{"const":"T2","title":"T2 1/4 in end mill"},{"const":"T8","title":"T8 60 deg V-bit"}]}}"#),
        false,
    )
    .unwrap();
    assert!(update.warning.is_none());
    assert!(apply_hook_reply(&mut dialog, 0, update));
    let texts = drawn(&h, &mut dialog);
    assert!(texts.iter().any(|t| t == "T9"), "a value the list doesn't offer stays shown: {texts:?}");
    h.app.plugin_menu.dialogs.push(dialog);
    h.frames(2);
    h.step(&json!({"click":{"handle":"plugin_dialog:field:tool"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Tool:T8 60 deg V-bit"}})).unwrap();
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert_eq!(params(fields).unwrap()["tool"], "T8", "the title is shown, the value sent");
    // A listed empty value is sent when chosen, as a declared `""` const is.
    let mut dialog = h.app.plugin_menu.dialogs.pop().unwrap();
    let update = solidcraft_engine::plugin::dialog::apply(
        &dialog.hook.as_ref().unwrap().schema,
        &json!({"width":1,"size":"large","tool":"T8"}),
        &Default::default(),
        Some(r#"{"tool":{"choices":[{"const":"","title":"No tool"},{"const":"T8","title":"T8 60 deg V-bit"}]}}"#),
        false,
    )
    .unwrap();
    assert!(update.warning.is_none());
    let generation = dialog.hook.as_ref().unwrap().generation;
    assert!(apply_hook_reply(&mut dialog, generation, update));
    h.app.plugin_menu.dialogs.push(dialog);
    h.frames(2);
    h.step(&json!({"click":{"handle":"plugin_dialog:field:tool"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Tool:No tool"}})).unwrap();
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert_eq!(params(fields).unwrap()["tool"], "", "the empty choice is sent, not left out");
}

#[test]
fn dialog_hook_selection_defaults_preserve_viewport_edits() {
    let schema = json!({"type":"object","properties":{"bodies":{"type":"array","items":{"type":"string"},"maxItems":1}}});
    let mut h = hook_dialog_harness();
    let doc = h.app.session.doc.clone();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    let field = &dialog.fields.as_ref().unwrap()[0].0;
    assert_eq!(default_input(field, &json!(["computed"])), Some(Input::Selection(vec![Sel::Body { name: "computed".into() }])));
    let mut picker = crate::dialogs::Dialog::new(crate::dialogs::Kind::PluginPick { dialog: dialog.id }, dialog.selection_inputs());
    picker.inputs[0].items = vec![Sel::Body { name: "chosen".into() }];
    take_picks(dialog, &picker, &doc);
    assert!(dialog.fields.as_ref().unwrap()[0].0.edited, "viewport picks are user edits");
    let update =
        solidcraft_engine::plugin::dialog::apply(&schema, &json!({}), &Default::default(), Some(r#"{"bodies":{"default":["computed"]}}"#), false)
            .unwrap();
    apply_hook_reply(dialog, 0, update);
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["bodies"], json!(["chosen"]));
}

#[test]
fn dialog_hook_discards_selection_baselines_when_the_document_changes() {
    let schema = json!({"type":"object","properties":{
        "bodies":{"type":"array","items":{"type":"string"},"maxItems":1},
        "width":{"type":"number","default":1}
    }});
    for changed_document in [false, true] {
        let mut h = hook_dialog_harness();
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        dialog.fields = form(&schema);
        dialog.hook.as_mut().unwrap().schema = schema.clone();
        let (_, input) = dialog.fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "bodies").unwrap();
        *input = Input::Selection(vec![Sel::Body { name: "prefilled-a".into() }]);
        let update = solidcraft_engine::plugin::dialog::apply(
            &schema,
            &json!({"bodies":["prefilled-a"],"width":1}),
            &Default::default(),
            Some(r#"{"bodies":{"value":["computed-b"]},"width":{"value":24}}"#),
            false,
        )
        .unwrap();
        assert!(apply_hook_reply(dialog, 0, update));
        dialog.picked_on = Some(h.app.session.doc.clone());
        let (send, receive) = std::sync::mpsc::channel();
        dialog.hook.as_mut().unwrap().pending = Some((0, receive));
        if changed_document {
            Arc::make_mut(&mut h.app.session.doc).name = "Changed design".into();
            sync_picks(&mut h.app);
        } else {
            set_input(h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap(), "width", Input::Number(12.0));
        }
        poll_hooks(&mut h.app, &h.ctx);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        let values = hook_values(dialog.fields.as_ref().unwrap());
        let expected = (!changed_document).then(|| json!(["prefilled-a"]));
        assert_eq!(values.get("bodies"), expected.as_ref(), "no old selection may be sent to the next hook");
        assert_eq!(values["width"], if changed_document { 1.0 } else { 12.0 }, "ordinary field baselines still restore");
        let baselines = dialog.fields.as_ref().unwrap().iter().filter(|(f, _)| f.key == "bodies").all(|(f, _)| f.hook_baseline.is_none());
        assert_eq!(baselines, changed_document, "only a document change drops the hook's selection");
        assert!(dialog.hook.as_ref().unwrap().generation > 0);
        drop(send);
    }
}

#[test]
fn dialog_hook_keeps_its_last_reply_on_screen_while_the_next_one_is_pending() {
    let schema = json!({"type":"object","properties":{
        "reveal":{"type":"number","default":2},
        "plinth":{"type":"boolean","default":false},
        "plinth_type":{"type":"string","default":"legs","oneOf":[{"const":"legs"},{"const":"box"}],
            "x-solidcraft-visible-when":{"field":"plinth","eq":true}}
    }});
    let reply = || {
        solidcraft_engine::plugin::dialog::apply(
            &schema,
            &json!({"reveal":2,"plinth":false,"plinth_type":"legs"}),
            &Default::default(),
            Some(r#"{"plinth":{"default":true}}"#),
            false,
        )
        .unwrap()
    };
    let shown = |dialog: &EntryDialog| {
        let fields = dialog.fields.as_ref().unwrap();
        (fields.iter().map(|(_, i)| i.clone()).collect::<Vec<_>>(), fields.iter().map(|(f, _)| f.visible).collect::<Vec<_>>())
    };
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    assert!(apply_hook_reply(dialog, 0, reply()));
    set_input(dialog.fields.as_mut().unwrap(), "reveal", Input::Number(3.0));
    let before = shown(dialog);
    poll_hooks(&mut h.app, &h.ctx);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let generation = dialog.hook.as_ref().unwrap().generation;
    assert!(generation > 0, "the change starts a new generation");
    assert_eq!(shown(dialog), before, "nothing moves while the next reply is pending");
    let fields = dialog.fields.as_ref().unwrap();
    assert_eq!(params(fields).unwrap(), json!({"reveal":3.0,"plinth":true,"plinth_type":"legs"}));
    assert_eq!(hook_values(fields)["plinth"], false, "the hook still gets the value from before its default");
    assert!(apply_hook_reply(dialog, generation, reply()));
    assert_eq!(shown(dialog), before, "an equal reply changes nothing");
}

#[test]
fn dialog_hook_request_keeps_a_selection_its_pre_hook_controller_shows() {
    let schema = json!({"type":"object","properties":{
        "plinth":{"type":"boolean","default":true},
        "bodies":{"type":"array","items":{"type":"string"},"maxItems":1,"x-solidcraft-visible-when":{"field":"plinth","eq":true}}
    }});
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    let (_, input) = dialog.fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "bodies").unwrap();
    *input = Input::Selection(vec![Sel::Body { name: "a".into() }]);
    let update = solidcraft_engine::plugin::dialog::apply(
        &schema,
        &json!({"plinth":true,"bodies":["a"]}),
        &Default::default(),
        Some(r#"{"plinth":{"value":false}}"#),
        false,
    )
    .unwrap();
    assert!(apply_hook_reply(dialog, 0, update));
    let fields = dialog.fields.as_ref().unwrap();
    assert!(!fields.iter().find(|(f, _)| f.key == "bodies").unwrap().0.visible, "the hook's value hides the selection on screen");
    let values = hook_values(fields);
    assert_eq!(values["plinth"], true);
    assert_eq!(values.get("bodies"), Some(&json!(["a"])), "the next hook still gets the selection its sent controller shows");
}

#[test]
fn dialog_hook_restored_field_takes_the_conditional_default_its_controller_now_gives() {
    let schema = json!({"type":"object","properties":{
        "mode":{"type":"boolean","default":false},
        "depth":{"type":"number","default":1,"x-solidcraft-defaults":[{"when":{"field":"mode","eq":true},"value":5}]}
    }});
    let reply =
        |values: Value, patch: &str| solidcraft_engine::plugin::dialog::apply(&schema, &values, &Default::default(), Some(patch), false).unwrap();
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    assert!(apply_hook_reply(dialog, 0, reply(json!({"mode":false,"depth":1}), r#"{"depth":{"default":24}}"#)));
    set_input(dialog.fields.as_mut().unwrap(), "mode", Input::Boolean(true));
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["depth"], 24.0, "the hook value stays while its reply is pending");
    assert!(apply_hook_reply(dialog, 0, reply(json!({"mode":true,"depth":1}), "{}")));
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["depth"], 5.0, "the reply dropped depth, so mode's default applies");
}

#[test]
fn dialog_hook_pending_rejects_invalid_current_inputs_instead_of_cached_parameters() {
    let mut h = hook_dialog_harness();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    set_input(dialog.fields.as_mut().unwrap(), "width", Input::Number(12.0));
    poll_hooks(&mut h.app, &h.ctx);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    let generation = dialog.hook.as_ref().unwrap().generation;
    dialog.hook.as_mut().unwrap().pending = Some((generation, receive));
    let id = dialog.id;
    let queued = h.app.control_held.len();
    for input in [Input::Typed(String::new()), Input::Typed("invalid".into()), Input::Number(0.0)] {
        set_input(h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap(), "width", input);
        assert!(run_dialog(&mut h.app, id).is_err(), "invalid current fields must not submit the cached width");
        assert_eq!(h.app.control_held.len(), queued);
        assert!(h.app.plugin_menu.dialog().unwrap().running.is_none());
    }
    set_input(h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap(), "width", Input::Number(18.0));
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["width"], 18.0);
    run_dialog(&mut h.app, id).unwrap();
    assert_eq!(h.app.control_held.len(), queued, "the hook has not seen width 18 yet");
    // The hook answers for the values shown, without a change of its own.
    let hook = h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap();
    hook.pending = None;
    poll_hooks(&mut h.app, &h.ctx);
    let hook = h.app.plugin_menu.dialogs.last_mut().unwrap().hook.as_mut().unwrap();
    hook.pending = None;
    hook.submitted = Some(hook.generation);
    run_settled(&mut h.app);
    assert_eq!(h.app.control_held.len(), queued + 1);
    assert_eq!(h.app.control_held.back().unwrap().params["params"]["params"]["width"], 18.0);
    assert!(h.app.plugin_menu.dialog().unwrap().running.is_some());
    drop(send);
}

#[test]
fn dialog_hook_pending_accepts_widget_edits_and_drops_the_old_worker_reply() {
    let mut h = hook_dialog_harness();
    let (send, receive) = std::sync::mpsc::channel();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let reply = computed_hook_reply(dialog);
    dialog.hook.as_mut().unwrap().pending = Some((0, receive));
    h.frames(4);
    h.step(&json!({"click":{"handle":"plugin_dialog:field:size"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Size:small"}})).unwrap();
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["size"], "small");
    assert!(dialog.ready(&h.app).is_ok());
    assert!(dialog.hook.as_ref().unwrap().generation > 0);
    send.send(Ok(reply)).unwrap();
    h.frames(1);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], 1.0, "the stale default was dropped");
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["size"], "small");
}

#[test]
fn dialog_hook_wait_keeps_fields_and_run_interactive_and_renders_computed_default() {
    let mut h = hook_dialog_harness();
    let (send, receive) = std::sync::mpsc::channel();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let generation = dialog.hook.as_ref().unwrap().generation;
    let reply = computed_hook_reply(dialog);
    dialog.hook.as_mut().unwrap().pending = Some((generation, receive));
    h.ctx = crate::fonts::test_context();
    solidcraft_theme::apply(&h.ctx);
    let mut textures = std::collections::HashMap::new();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-dialog-hook");
    std::fs::create_dir_all(&dir).unwrap();
    for stage in ["before", "after"] {
        let mut output = None;
        for _ in 0..5 {
            let mut frame = h.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    h.app.logic(ui.ctx());
                    h.app.ui(ui);
                },
            );
            ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
            frame.textures_delta.clear();
            output = Some(frame);
        }
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(dialog.running.is_none());
        assert!(dialog.ready(&h.app).is_ok(), "Run stays enabled while the hook waits");
        assert!(crate::scenario::handle_at("plugin_dialog:field:width").is_some(), "fields stay interactive");
        let expected = if stage == "before" { 1.0 } else { 24.0 };
        assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], expected);
        let output = output.unwrap();
        let image = ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, h.ctx.viewport_rect(), &textures);
        assert_eq!(image.dimensions(), (1280, 720));
        image.save(dir.join(format!("{stage}.png"))).unwrap();
        if stage == "before" {
            send.send(Ok(reply.clone())).unwrap();
        }
    }
}

#[test]
fn conditional_dialog_dropdown_renders_before_and_after_switching() {
    fn paint(
        h: &mut crate::scenario::Harness,
        textures: &mut std::collections::HashMap<egui::TextureId, egui::ColorImage>,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                time: Some(h.ctx.cumulative_frame_nr() as f64 / 15.0),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            },
        );
        ui_kit::test_textures_update(textures, &output.textures_delta);
        output.textures_delta.clear();
        output
    }
    fn click(h: &mut crate::scenario::Harness, textures: &mut std::collections::HashMap<egui::TextureId, egui::ColorImage>, key: &str) {
        let at = crate::scenario::handle_at(key).unwrap_or_else(|| panic!("missing {key}"));
        for pressed in [true, false] {
            paint(
                h,
                textures,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                ],
            );
        }
        paint(h, textures, vec![]);
    }
    let mut h = crate::scenario::Harness::new();
    let mut command = entry("cabinet", "edit", json!([{"kind":"menu","name":"Cabinet"}]));
    command.input_schema = cabinet_schema();
    h.app.plugin_menu.listed = vec![listed("cabinet", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.ctx = crate::fonts::test_context();
    solidcraft_theme::apply(&h.ctx);
    let mut textures = std::collections::HashMap::new();
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-conditional-fields");
    std::fs::create_dir_all(&dir).unwrap();
    for stage in ["before", "after"] {
        for _ in 0..4 {
            paint(&mut h, &mut textures, vec![]);
        }
        let output = paint(&mut h, &mut textures, vec![]);
        let sent = h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap();
        let expected = if stage == "before" { "shelf_count" } else { "drawer_count" };
        let hidden = if stage == "before" { "drawer_count" } else { "shelf_count" };
        assert!(sent.get(expected).is_some() && sent.get(hidden).is_none());
        assert!(crate::scenario::handle_at(&format!("plugin_dialog:field:{expected}")).is_some());
        assert!(
            crate::test_support::text_shapes(&output).any(|text| text.galley.text() == if stage == "before" { "Shelves *" } else { "Drawers *" })
        );
        let image = ui_kit::test_raster(&h.ctx, output.shapes, output.pixels_per_point, h.ctx.viewport_rect(), &textures);
        assert_eq!(image.dimensions(), (1280, 720));
        image.save(dir.join(format!("{stage}.png"))).unwrap();
        if stage == "before" {
            click(&mut h, &mut textures, "plugin_dialog:field:storage");
            click(&mut h, &mut textures, "dialog:Inside *:Drawers");
        }
    }
    click(&mut h, &mut textures, "plugin_dialog:field:has_back");
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert!(!fields.iter().find(|(f, _)| f.key == "back_thickness").unwrap().0.enabled);
    let before = fields.iter().find(|(f, _)| f.key == "back_thickness").unwrap().1.clone();
    click(&mut h, &mut textures, "plugin_dialog:field:back_thickness");
    assert_eq!(h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap().iter().find(|(f, _)| f.key == "back_thickness").unwrap().1, before);
    for _ in 0..3 {
        let mut output = h.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                focused: true,
                ..Default::default()
            },
            |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            },
        );
        output.textures_delta.clear();
    }
    for key in ["plugin_dialog:field:storage", "plugin_dialog:field:length", "plugin_dialog:run", "plugin_dialog:cancel"] {
        assert!(h.ctx.viewport_rect().contains(crate::scenario::handle_at(key).unwrap()), "{key} must fit a smaller window");
    }

    h.app.plugin_menu.dialogs.clear();
    open_form(&mut h.app, "cabinet", "cabinet", &json!({"storage":"drawers","size":"small"})).unwrap();
    for _ in 0..4 {
        paint(&mut h, &mut textures, vec![]);
    }
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert_eq!(fields.iter().find(|(field, _)| field.key == "size").unwrap().1, Input::Choice(Some(0)));
    assert_eq!(params(fields), Err(Problem::Invalid("Size".into())));
    click(&mut h, &mut textures, "plugin_dialog:field:size");
    click(&mut h, &mut textures, "dialog:Size:large");
    let fields = h.app.plugin_menu.dialog().unwrap().fields.as_ref().unwrap();
    assert_eq!(params(fields).unwrap()["size"], "large", "an explicit dropdown selection corrects the unavailable stored choice");
}

/// A schema with two selection fields: the edges to work on, and one body.
fn pick_schema() -> Value {
    json!({"type":"object","required":["edges","body"],"properties":{
        "edges":{"type":"array","title":"Edges","description":"The rims to seat","minItems":1,
            "x-solidcraft-selection":{"version":1,"accept":["edge"]}},
        "body":{"type":"array","title":"Body to modify","maxItems":1,"items":{"type":"object"},
            "x-solidcraft-selection":{"version":1,"accept":["body"]}},
        "depth":{"type":"number","default":2}
    }})
}

#[test]
fn conditional_selection_fields_stop_picking_when_hidden_or_disabled() {
    let mut schema = pick_schema();
    schema["properties"]["pick"] = json!({"type":"boolean","default":true});
    schema["properties"]["edges"]["x-solidcraft-visible-when"] = json!({"field":"pick","eq":true});
    schema["properties"]["body"]["x-solidcraft-enabled-when"] = json!({"field":"pick","eq":true});
    let mut command = entry("pick", "edit", json!([{"kind":"menu","name":"Picks"}]));
    command.input_schema = schema;
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("picks", vec![command])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.preview = false;
    let id = dialog.id;
    assert_eq!(picking(&h.app), Some(id));
    set_input(h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap(), "pick", Input::Boolean(false));
    h.frames(2);
    assert_eq!(picking(&h.app), None);
    assert!(!start_picking(&mut h.app, id, 0), "hidden field cannot pick");
    assert!(!start_picking(&mut h.app, id, 1), "disabled field cannot pick");
}

#[test]
fn annotated_and_reserved_lists_become_selection_fields() {
    use crate::selection::{BODIES, EDGES, EXTERNAL_POINTS, FACES, PROFILES, SKETCH_LINES, SNAP_POINTS, VERTICES};
    let fields = form(&pick_schema()).expect("drawn");
    let kinds: Vec<(&str, &Kind)> = fields.iter().map(|(f, _)| (f.key.as_str(), &f.kind)).collect();
    assert_eq!(kinds[0], ("edges", &Kind::Selection { accept: EDGES, min: 1, max: None, names: false }));
    assert_eq!(kinds[1], ("body", &Kind::Selection { accept: BODIES, min: 0, max: Some(1), names: false }));
    assert_eq!((fields[0].0.label.as_str(), fields[0].0.tip.as_deref()), ("Edges", Some("The rims to seat")));
    assert_eq!(fields[0].1, Input::Selection(Vec::new()), "nothing picked yet");
    let every = json!({"type":"object","properties":{"p":{"type":"array",
        "x-solidcraft-selection":{"version":1,"accept":["profile","edge","face","body","sketch_point","sketch_curve"]}}}});
    assert!(
        matches!(form(&every).unwrap()[0].0.kind, Kind::Selection { accept, .. } if accept == PROFILES | EDGES | FACES | BODIES | EXTERNAL_POINTS | SKETCH_LINES),
        "each category is its pick kind"
    );
    let points = json!({"type":"object","properties":{"corners":{"type":"array","minItems":2,
        "x-solidcraft-selection":{"version":1,"accept":["vertex"]}}}});
    assert_eq!(
        form(&points).unwrap()[0].0.kind,
        Kind::Selection { accept: VERTICES | SNAP_POINTS, min: 2, max: None, names: false },
        "a vertex field takes vertices and the snap points hovering wakes (a hole's centre)"
    );
    // What the field's own picker takes is what the engine's check accepts: a point on no body
    // (the origin, a sketch line's middle) as a vertex with an empty body, never a component's
    // origin as a construction point.
    let field = &form(&points).unwrap()[0].0;
    let input = selection_input(field, &[]);
    let loose = crate::viewport::Hit::Vertex { body: String::new(), point: cad_values::Vec3::new(5.0, 0.0, 0.0) };
    assert_eq!(
        input.accepts(&loose, None, |_, _| false),
        Some(Sel::Vertex { body: String::new(), point: cad_values::Vec3::new(5.0, 0.0, 0.0) }),
        "a point on no body is taken as a vertex"
    );
    let origin = crate::viewport::Hit::ConstructionPoint { name: solidcraft_engine::origins::key(&[1], "O"), feature: None };
    assert_eq!(input.accepts(&origin, None, |_, _| false), None, "a component's origin is no vertex");
    // The lists the manifest reserves are selection fields without the annotation.
    let reserved = |key: &str, items: Value| {
        let mut property = json!({"type":"array"});
        if !items.is_null() {
            property["items"] = items;
        }
        form(&json!({"type":"object","properties":{key:property}})).map(|f| f[0].0.kind.clone())
    };
    for key in ["bodies", "body_ids"] {
        assert_eq!(reserved(key, Value::Null), Some(Kind::Selection { accept: BODIES, min: 0, max: None, names: true }), "{key}");
        assert!(reserved(key, json!({"type":"string"})).is_some(), "{key}: names are strings");
        assert_eq!(reserved(key, json!({"type":"object"})), None, "{key}: not references");
    }
    for key in ["selection", "target", "targets"] {
        assert_eq!(reserved(key, Value::Null), Some(Kind::Selection { accept: EDGES | FACES | BODIES, min: 0, max: None, names: false }), "{key}");
    }
    assert_eq!(reserved("points", Value::Null), None, "any other list is not guessed");
}

#[test]
fn a_selection_annotation_this_host_cannot_honour_is_not_guessed() {
    let one = |property: Value| form(&json!({"type":"object","properties":{"p":property}}));
    let annotated = |annotation: Value| json!({"type":"array","x-solidcraft-selection":annotation});
    for property in [
        annotated(json!({"version":2,"accept":["edge"]})),
        annotated(json!({"accept":["edge"]})),
        annotated(json!({"version":1,"accept":["edge","hole"]})),
        annotated(json!({"version":1,"accept":[]})),
        annotated(json!({"version":1,"accept":"edge"})),
        annotated(json!({"version":1,"accept":["edge"],"tangent_chain":true})),
        json!({"type":"array","minItems":2,"maxItems":1,"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
        json!({"type":"array","maxItems":0,"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
        json!({"type":"array","uniqueItems":true,"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
        json!({"type":"array","items":{"type":"string"},"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
        json!({"type":"array","items":{"type":"object","required":["body"]},"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
        json!({"type":"array","title":3,"x-solidcraft-selection":{"version":1,"accept":["edge"]}}),
    ] {
        assert_eq!(one(property.clone()), None, "{property}");
    }
}

#[test]
fn picks_are_sent_as_explicit_references_and_counted() {
    use cad_values::Vec3;
    let mut fields = form(&pick_schema()).unwrap();
    assert_eq!(params(&fields), Err(Problem::Missing("Edges".into())), "minItems 1: a pick is needed");
    let edge = Sel::Edge { body: "Body1".into(), index: 3, point: Vec3::new(1.0, 2.0, 3.0) };
    fields[0].1 = Input::Selection(vec![edge.clone()]);
    let sent = params(&fields).unwrap();
    assert_eq!(sent["edges"], json!([serde_json::to_value(&edge).unwrap()]), "the engine's own selection reference");
    assert_eq!(sent["edges"][0]["type"], "edge");
    assert_eq!(sent["body"], json!([]), "required with no minimum: sent, empty");
    fields[1].1 = Input::Selection(vec![Sel::Body { name: "A".into() }, Sel::Body { name: "B".into() }]);
    assert_eq!(params(&fields), Err(Problem::Invalid("Body to modify".into())), "more than maxItems");
    fields[1].1 = Input::Selection(vec![Sel::Body { name: "A".into() }]);
    assert_eq!(params(&fields).unwrap()["body"], json!([{"type":"body","name":"A"}]));
    // An optional field with nothing picked is left out; `bodies` sends names.
    let mut bodies = form(&json!({"type":"object","properties":{"bodies":{"type":"array"}}})).unwrap();
    assert_eq!(params(&bodies), Ok(json!({})));
    bodies[0].1 = Input::Selection(vec![Sel::Body { name: "Body1".into() }]);
    assert_eq!(params(&bodies), Ok(json!({"bodies":["Body1"]})));
}

#[test]
fn constraints_the_dialog_cannot_check_are_not_guessed() {
    let one = |property: Value| form(&json!({"type":"object","properties":{"p":property}}));
    for property in [
        json!({"type":"string","pattern":"^[A-Z]+$"}),
        json!({"type":"string","contentEncoding":"base64"}),
        json!({"type":"number","minimum":"5"}),
        json!({"type":"number","multipleOf":0}),
        json!({"type":"number","minimum":5,"maximum":1}),
        json!({"type":"integer","multipleOf":2}),
        json!({"type":"string","maxLength":-1}),
        json!({"type":"boolean","readOnly":true}),
    ] {
        assert_eq!(one(property.clone()), None, "{property}");
    }
    assert!(one(json!({"type":"string","format":"email","examples":["a@b.c"]})).is_some(), "annotations are fine");
    assert_eq!(form(&json!({"type":"object","required":["key"]})), None, "a required key with no field to fill it");
    assert_eq!(form(&json!({"type":"object","required":[]})), Some(Vec::new()));
}

#[test]
fn integer_bounds_apply_every_form_and_refuse_what_does_not_fit_i64() {
    let bounds = |property: Value| {
        form(&json!({"type":"object","properties":{"n":property}})).map(|f| match &f[0].0.kind {
            Kind::Integer { min, max, .. } => (*min, *max),
            other => panic!("{other:?}"),
        })
    };
    assert_eq!(bounds(json!({"type":"integer","minimum":0,"exclusiveMinimum":true})), Some((Some(1), None)), "draft-4 boolean");
    assert_eq!(bounds(json!({"type":"integer","maximum":10,"exclusiveMaximum":true})), Some((None, Some(9))));
    assert_eq!(bounds(json!({"type":"integer","minimum":3,"exclusiveMinimum":5})), Some((Some(6), None)), "both apply");
    assert_eq!(bounds(json!({"type":"integer","minimum":2.2,"exclusiveMaximum":5.5})), Some((Some(3), Some(5))));
    assert_eq!(bounds(json!({"type":"integer","exclusiveMinimum":1e30})), None, "outside i64");
    assert_eq!(bounds(json!({"type":"integer","maximum":-1e30})), None);
    assert_eq!(bounds(json!({"type":"integer","exclusiveMaximum":-9223372036854775808.0_f64})), None, "no i64 below the lowest");
    assert_eq!(bounds(json!({"type":"integer","minimum":9223372036854775807_i64})), None, "rounds to 2^63, past i64");
    assert_eq!(bounds(json!({"type":"integer","minimum":5,"maximum":4})), None, "no value fits");
}

#[test]
fn run_waits_for_required_fields_and_valid_values() {
    let schema = json!({"type":"object","required":["teeth","profile","label","bore"],"properties":{
        "teeth":{"type":"integer","minimum":6},
        "profile":{"type":"string","enum":["spur","helical"]},
        "label":{"type":"string"},
        "bore":{"type":"number","exclusiveMinimum":0},
        "note":{"type":"string"}}});
    let mut fields = form(&schema).unwrap();
    let set = |fields: &mut Vec<(Field, Input)>, key: &str, input: Input| {
        fields.iter_mut().find(|(f, _)| f.key == key).unwrap().1 = input;
    };
    assert_eq!(params(&fields), Err(Problem::Missing("teeth".into())));
    set(&mut fields, "teeth", Input::Typed("five".into()));
    assert_eq!(params(&fields), Err(Problem::Invalid("teeth".into())));
    set(&mut fields, "teeth", Input::Typed("5".into()));
    assert_eq!(params(&fields), Err(Problem::Invalid("teeth".into())), "below its minimum");
    set(&mut fields, "teeth", Input::Typed("12".into()));
    assert_eq!(params(&fields), Err(Problem::Missing("profile".into())), "Choose… is not a choice");
    set(&mut fields, "profile", Input::Choice(Some(1)));
    assert_eq!(params(&fields), Err(Problem::Missing("label".into())));
    set(&mut fields, "label", Input::Text("G1".into()));
    set(&mut fields, "bore", Input::Typed("0".into()));
    assert_eq!(params(&fields), Err(Problem::Invalid("bore".into())), "exclusive minimum");
    set(&mut fields, "bore", Input::Typed("5".into()));
    assert_eq!(
        params(&fields),
        Ok(json!({"teeth":12,"profile":"helical","label":"G1","bore":5.0})),
        "an empty optional field is left to the plugin's default"
    );
}

pub(crate) fn entry(name: &str, effect: &str, slots: Value) -> solidcraft_engine::plugin::Entry {
    serde_json::from_value(json!({"name":name,"effect":effect,"input_schema":{"type":"object"},"slots":slots})).unwrap()
}

pub(crate) fn listed(id: &str, entries: Vec<solidcraft_engine::plugin::Entry>) -> Listed {
    Listed {
        id: id.into(),
        name: format!("{id} plugin"),
        version: "0.1.0".into(),
        description: String::new(),
        path: String::new(),
        disabled: false,
        approval: String::new(),
        groups: BTreeSet::new(),
        entries,
        ribbon_groups: Vec::new(),
        panel_entries: Default::default(),
        images: Default::default(),
        declarations: Default::default(),
        swatches: Default::default(),
        shaders: Vec::new(),
        tints: Vec::new(),
        panels: Vec::new(),
        shader_settings: Default::default(),
        pictures: Vec::new(),
        updates: None,
        themes: Vec::new(),
        screen: None,
        screen_shader: None,
        screen_frames: false,
    }
}

fn grouped_gears() -> Listed {
    let mut plugin = listed(
        "gears",
        vec![
            entry("spur", "read", json!([{"kind":"menu","name":"Spur Gear"}])),
            entry("bevel", "read", json!([{"kind":"menu","name":"Bevel Gear"}])),
            entry("inspect", "read", json!([])),
        ],
    );
    plugin.ribbon_groups = serde_json::from_value(json!([{"label":"Gears","entries":["bevel","spur"]}])).unwrap();
    plugin
}

#[test]
fn schema_titles_and_descriptions_reach_grouped_menus_and_dialogs() {
    let mut plugin = grouped_gears();
    plugin.description = "Package description".into();
    plugin.entries[0].input_schema = json!({"type":"object","title":"  Engrenage droit  ","description":"  Entry-specific help  "});
    plugin.entries[1].slots = entry("bevel", "read", json!([{"kind":"ribbon","name":"Bevel Tool"}])).slots;
    assert_eq!(command_title(&plugin, &plugin.entries[0]), "Engrenage droit");
    assert_eq!(command_title(&plugin, &plugin.entries[1]), "Bevel Tool");
    assert_eq!(command_title(&plugin, &plugin.entries[2]), "inspect");
    assert_eq!(command_description(&plugin, "spur"), Some("Entry-specific help"));
    assert_eq!(command_description(&plugin, "bevel"), None, "the package description stays in Preferences › Plugins");
    // A standalone button without a ribbon slot keeps its menu label and hover name.
    plugin.entries[2].slots = entry("inspect", "read", json!([{"kind":"menu","name":"Inspect Tool"}])).slots;
    plugin.entries[2].input_schema = json!({"type":"object","title":"Inspection"});
    assert_eq!(command_title(&plugin, &plugin.entries[2]), "Inspection");
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![plugin];
    let buttons = ribbon_buttons(&app);
    let standalone = buttons.iter().find(|b| b.id == "plugin_entry:gears:inspect").unwrap();
    assert_eq!(standalone.label, "Inspect Tool");
    assert_eq!(standalone.name, format!("{}: Inspect Tool", app.plugin_menu.listed[0].name));
    let menu = ribbon_group_rows(&app, "plugin_group:gears:0");
    let items: Vec<_> = menu.iter().filter(|i| !i.is_sep() && i.children.is_empty()).map(|i| (i.id.as_str(), i.label.as_str())).collect();
    assert_eq!(items, [("entry:0:1", "Bevel Tool"), ("entry:0:0", "Engrenage droit")]);
    // the command's description is its row's tooltip, as on its ribbon button
    let tip = |id: &str| menu.iter().find(|i| i.id == id).and_then(|i| i.tip.clone());
    assert_eq!((tip("entry:0:0").as_deref(), tip("entry:0:1")), (Some("Entry-specific help"), None));
    assert_eq!(standalone.description, None);
    open_entry(&mut app, 0, 0);
    assert_eq!(app.plugin_menu.dialog().unwrap().label, "Engrenage droit");
    assert_eq!(app.plugin_menu.dialog().unwrap().entry, "spur");
}

/// A declared group's button can be taken off the Model tab and put back from the Plugins menu, as
/// a command's can (#44261): the group and its commands stay in the menu, the choice is saved, and it
/// stays with the group when the plugin lists another one before it.
#[test]
fn a_declared_ribbon_group_can_be_unpinned_and_keeps_its_menu() {
    fn pin(app: &SolveApp) -> crate::ui_kit::Item {
        let menu = ribbon_pin_rows(app);
        let group = menu.iter().flat_map(|row| &row.children).find(|row| row.label == "Gears").expect("the group stays in the menu");
        assert_eq!(group.children.len(), 2, "with its commands");
        assert!(group.children.iter().all(|row| row.secondary.is_none()), "a command in a group has no button to pin");
        (**group.secondary.as_ref().expect("the group's row has a pin")).clone()
    }
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![grouped_gears()];
    let gears = "plugin_group:gears:Gears";
    let first = pin(&app);
    assert_eq!((first.id.as_str(), first.checked, first.keep_open), ("plugin_pin:plugin_group:gears:Gears", Some(true), true));
    assert!(choose_pin(&mut app, &first.id));
    assert!(!app.toolbar_custom.plugin_pinned(gears));
    assert!(app.toolbar_custom.plugin_pinned("plugin_entry:gears:inspect"), "the other button stays");
    assert_eq!(pin(&app).checked, Some(false));

    // Saved with the toolbar, and still this group's after an update puts another before it.
    let mut restored = crate::toolbar_custom::ToolbarCustom::default();
    restored.load(&app.toolbar_custom.prefs());
    app.toolbar_custom = restored;
    app.plugin_menu.listed[0].ribbon_groups =
        serde_json::from_value(json!([{"label":"Checks","entries":["inspect"]},{"label":"Gears","entries":["bevel","spur"]}])).unwrap();
    let shown = |app: &SolveApp| -> Vec<String> {
        let shown = |b: &RibbonButton| b.pin.as_deref().is_none_or(|pin| app.toolbar_custom.plugin_pinned(pin));
        ribbon_buttons(app).into_iter().filter(shown).map(|b| b.label).collect()
    };
    assert_eq!(shown(&app), ["Checks"]);
    let again = pin(&app);
    assert!(choose_pin(&mut app, &again.id));
    assert_eq!(shown(&app), ["Checks", "Gears"]);
    assert!(app.toolbar_custom.prefs().get("plugin_unpinned").is_none(), "nothing is left in the settings");

    // The longest label a plugin may give, in a script of four bytes a character.
    app.plugin_menu.listed[0].ribbon_groups[1].label = "𝔤".repeat(80);
    let long = ribbon_buttons(&app)[1].pin.clone().unwrap();
    assert!(choose_pin(&mut app, &format!("plugin_pin:{long}")) && !app.toolbar_custom.plugin_pinned(&long));
    assert!(choose_pin(&mut app, "plugin_pin:plugin_group:gears:Gone") && app.toolbar_custom.plugin_pinned("plugin_group:gears:Gone"));
}

#[test]
fn declared_ribbon_group_replaces_only_its_entries_and_lists_them_in_order() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![grouped_gears()];
    let buttons = ribbon_buttons(&app);
    assert_eq!(buttons.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["plugin_group:gears:0", "plugin_entry:gears:inspect"]);
    assert_eq!((buttons[0].label.as_str(), buttons[0].icon.as_str()), ("Gears", "prefs_plugins"));
    let menu = ribbon_group_rows(&app, &buttons[0].id);
    let items: Vec<_> = menu.iter().filter(|i| !i.is_sep() && i.children.is_empty()).map(|i| (i.id.as_str(), i.label.as_str())).collect();
    assert_eq!(items, [("entry:0:1", "Bevel Gear"), ("entry:0:0", "Spur Gear")]);
    assert_eq!(rows(&app).len(), 4, "the full Plugins menu still contains the plugin submenu");
    assert!(app.plugin_menu.dialogs.is_empty(), "listing a group runs and opens nothing");
    app.preferences.disabled_plugins.insert("gears".into());
    assert!(ribbon_buttons(&app).is_empty());
    assert!(ribbon_group_rows(&app, &buttons[0].id).is_empty());
    choose_ribbon(&mut app, "plugin_entry:gears:spur");
    assert!(app.plugin_menu.dialogs.is_empty(), "disabling applies to grouped entries too");
}

#[test]
fn plugins_menu_nests_each_ribbon_group_in_the_plugins_submenu_and_keeps_ungrouped_entries_flat() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![grouped_gears()];
    let menu = rows(&app);
    assert_eq!(menu.len(), 4);
    let plugin_rows = &menu[3].children;
    assert_eq!(menu[3].label, "gears plugin");
    assert_eq!(menu[3].id, "plugin:0");
    assert_eq!(plugin_rows.len(), 2, "one nested group, one flat entry");
    let group_rows = &plugin_rows[0].children;
    assert_eq!(plugin_rows[0].label, "Gears");
    assert_eq!(plugin_rows[0].id, "plugin:0:group:0");
    let items: Vec<_> = group_rows.iter().map(|i| (i.id.as_str(), i.label.as_str())).collect();
    assert_eq!(items, [("entry:0:1", "Bevel Gear…"), ("entry:0:0", "Spur Gear…")], "the group's own order");
    assert_eq!(plugin_rows[1].id, "entry:0:2");
    assert_eq!(plugin_rows[1].label, "inspect…");
    assert!(plugin_rows[1].children.is_empty(), "ungrouped entry stays flat");
    assert!(app.plugin_menu.dialogs.is_empty(), "listing the menu runs and opens nothing");
}

/// #29501: a `-` among a group's entries is a line between their rows, in the ribbon button's
/// menu and in the Plugins menu's nested group.
#[test]
fn ribbon_group_separator_draws_a_line_between_its_neighbours_in_both_menus() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut plugin = grouped_gears();
    plugin.ribbon_groups = serde_json::from_value(json!([{"label":"Gears","entries":["bevel","-","spur","-","inspect"]}])).unwrap();
    app.plugin_menu.listed = vec![plugin];
    let ids = |items: &[crate::ui_kit::Item]| items.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&ribbon_group_rows(&app, "plugin_group:gears:0")), ["entry:0:1", "-", "entry:0:0", "-", "entry:0:2"]);
    let menu = rows(&app);
    // every entry is in the group, so the plugin's submenu holds the one nested group
    assert_eq!(ids(&menu[3].children[0].children), ["entry:0:1", "-", "entry:0:0", "-", "entry:0:2"]);
    assert_eq!(ribbon_buttons(&app).iter().map(|b| b.id.as_str()).collect::<Vec<_>>(), ["plugin_group:gears:0"], "a separator is not a button");
}

/// A separator whose neighbour is left out of the menu does not end up first, last or doubled.
#[test]
fn ribbon_group_separators_collapse_around_entries_left_out() {
    let group: solidcraft_engine::plugin::RibbonGroup =
        serde_json::from_value(json!({"label":"Gears","entries":["a","-","b","-","c","-","d"]})).unwrap();
    let shown = |keep: &[&str]| {
        let rows = group_rows(&group, |name| keep.contains(&name.as_str()).then(|| crate::ui_kit::Item::action(name, name, "")));
        rows.iter().map(|i| i.id.clone()).collect::<Vec<_>>().join(" ")
    };
    assert_eq!(shown(&["a", "b", "c", "d"]), "a - b - c - d");
    assert_eq!(shown(&["b", "c", "d"]), "b - c - d", "none first");
    assert_eq!(shown(&["a", "b", "c"]), "a - b - c", "none last");
    assert_eq!(shown(&["a", "d"]), "a - d", "one line, not three");
    assert_eq!(shown(&["c"]), "c");
    assert_eq!(shown(&[]), "");
}

#[test]
fn plugins_menu_without_ribbon_groups_is_unchanged() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut plugin = grouped_gears();
    plugin.ribbon_groups.clear();
    app.plugin_menu.listed = vec![plugin];
    let menu = rows(&app);
    let plugin_rows = &menu[3].children;
    let labels: Vec<_> = plugin_rows.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["Spur Gear…", "Bevel Gear…", "inspect…"]);
}

#[test]
fn grouped_entries_with_saved_individual_ribbon_pins_keep_their_own_button() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![grouped_gears()];
    for pin in ["gears.spur", "plugin_entry:gears:spur"] {
        app.toolbar_custom.load(&json!({"version":4,"panels":{"DESIGN/MODEL/CREATE":[pin]}}));
        let buttons = ribbon_buttons(&app);
        assert_eq!(
            buttons.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            ["plugin_group:gears:0", "plugin_entry:gears:spur", "plugin_entry:gears:inspect"],
            "saved pin {pin} keeps its own button"
        );
        assert!(choose_ribbon(&mut app, &buttons[1].id));
        assert_eq!(app.plugin_menu.dialogs.pop().unwrap().entry, "spur");
    }
    app.toolbar_custom.panels.clear();
    assert_eq!(ribbon_buttons(&app).len(), 2, "removing the pin leaves the group and the ungrouped command");
}

#[test]
fn multiple_entries_without_ribbon_groups_keep_the_original_buttons() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut plugin = grouped_gears();
    plugin.ribbon_groups.clear();
    app.plugin_menu.listed = vec![plugin];
    let buttons = ribbon_buttons(&app);
    assert_eq!(
        buttons.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        ["plugin_entry:gears:spur", "plugin_entry:gears:bevel", "plugin_entry:gears:inspect"]
    );
    assert_eq!(buttons.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["Spur Gear", "Bevel Gear", "inspect"]);
    assert!(buttons.iter().all(|b| b.icon == "prefs_plugins"));
    choose_ribbon(&mut app, &buttons[1].id);
    assert_eq!(app.plugin_menu.dialog().unwrap().entry, "bevel", "the original button still opens its entry directly");
}

/// A panel plugin with a docked panel whose buttons, form, list and table run helper entries.
fn panel_bins() -> Listed {
    let mut plugin = listed(
        "bins",
        vec![
            entry("bin", "read", json!([{"kind":"menu","name":"Bin"}])),
            entry("panel", "read", json!([{"kind":"ribbon","name":"Model"}])),
            entry("refresh", "read", json!([])),
            entry("quick", "read", json!([])),
            entry("settings-change", "read", json!([])),
            entry("pick", "read", json!([])),
            entry("row-edit", "read", json!([])),
            entry("inspect", "read", json!([])),
        ],
    );
    let ui: solidcraft_engine::plugin::ui::Declarations = serde_json::from_value(json!({
        "ui_version": 1,
        "panels": [{
            "id": "bins", "title": "Bins", "zones": ["right"],
            "layout": {"root": 0, "nodes": [
                {"widget": {"group": [1, 2, 3, 4, 5]}},
                {"widget": {"button": {"label": "Refresh", "icon": null, "entry": "refresh"}}},
                {"widget": {"toolbar": [
                    {"label": "Quick", "icon": null, "entry": "quick"},
                    {"label": "Bin", "icon": null, "entry": "bin"},
                    {"label": "Panel", "icon": null, "entry": "panel"}
                ]}},
                {"widget": {"form": {"bind": "/settings", "fields": [
                    {"key": "size", "label": "Size", "kind": "number", "choices": [], "on_change": "settings-change"}
                ]}}},
                {"widget": {"item-list": {"bind": "/bins", "on_select": "pick"}}},
                {"widget": {"table": {"bind": "/rows", "row_id": "id", "columns": [], "select": "none", "on_select": null, "on_edit": "row-edit"}}}
            ]}
        }],
        "workspaces": []
    }))
    .unwrap();
    plugin.panel_entries = crate::plugins::panel_entries(&ui);
    plugin
}

#[test]
fn entries_only_a_docked_panel_runs_stay_out_of_the_plugins_group_and_menu() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![panel_bins()];
    assert_eq!(
        app.plugin_menu.listed[0].panel_entries.iter().map(String::as_str).collect::<Vec<_>>(),
        ["bin", "panel", "pick", "quick", "refresh", "row-edit", "settings-change"],
        "buttons, toolbar items, form changes, list picks and table edits name panel entries"
    );
    let buttons = ribbon_buttons(&app);
    assert_eq!(
        buttons.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        ["plugin_entry:bins:bin", "plugin_entry:bins:panel", "plugin_entry:bins:inspect"],
        "panel helpers leave the Plugins group; entries with a slot or no panel use stay"
    );
    let Some(menu) = rows(&app).pop().map(|row| row.children).filter(|children| !children.is_empty()) else { panic!("the plugin keeps its submenu") };
    let labels: Vec<_> = menu.iter().map(|i| (i.id.as_str(), i.label.as_str())).collect();
    assert_eq!(labels, [("entry:0:0", "Bin…"), ("entry:0:1", "panel…"), ("entry:0:7", "inspect…")], "the menu keeps each entry's index");
    app.toolbar_custom.load(&json!({"version":4,"panels":{"DESIGN/MODEL/CREATE":["bins.refresh"]}}));
    assert!(ribbon_buttons(&app).iter().any(|b| b.id == "plugin_entry:bins:refresh"), "a saved individual pin keeps its button");
    app.toolbar_custom.panels.clear();
    let helpers = ["refresh", "quick", "settings-change", "pick", "row-edit"];
    app.plugin_menu.listed[0].entries.retain(|e| helpers.contains(&e.name.as_str()));
    assert!(ribbon_buttons(&app).is_empty());
    assert_eq!(rows(&app).len(), 3, "a plugin with only panel helpers adds no empty submenu");
}

#[test]
fn an_entry_with_host_ui_false_stays_out_of_the_plugins_group_and_menu() {
    let declared = |name: &str, extra: Value| -> solidcraft_engine::plugin::Entry {
        let mut value = json!({"name":name,"effect":"edit","input_schema":{"type":"object"}});
        value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    };
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut plugin =
        listed("agent", vec![declared("design", json!({"host_ui": false})), declared("form", json!({})), declared("run", json!({"host_ui": false}))]);
    plugin.panel_entries = ["design".to_owned()].into();
    app.plugin_menu.listed = vec![plugin];
    assert_eq!(
        ribbon_buttons(&app).iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
        ["plugin_entry:agent:form"],
        "entries that opt out of the host UI have no Plugins group button"
    );
    assert_eq!(rows(&app).last().map(|row| row.id.as_str()), Some("entry:0:1"), "no Plugins menu row either; the other entry keeps its index");
    assert_eq!(app.plugin_menu.listed[0].entries.len(), 3, "the entries stay in the plugin's command list");
    app.toolbar_custom.load(&json!({"version":4,"panels":{"DESIGN/MODEL/CREATE":["agent.run"]}}));
    assert!(!ribbon_buttons(&app).iter().any(|b| b.id == "plugin_entry:agent:run"), "even a saved pin brings no button for an entry with no host UI");
}

#[test]
fn ribbon_group_button_and_arrow_open_the_dropdown_and_selection_opens_the_entry_dialog() {
    let mut h = crate::scenario::Harness::new();
    h.call("ui.resize", json!({"width":2400.0,"height":900.0}));
    h.app.home.open = false;
    h.app.preferences.ribbon_tabs_only = false;
    h.app.ui.tab = "MODEL".into();
    h.app.plugin_menu.listed = vec![grouped_gears()];
    h.app.plugin_menu.loaded = true;
    h.frames(3);
    assert!(crate::scenario::handle_at("button:plugin_entry:gears:spur").is_none());
    assert!(crate::scenario::handle_at("button:plugin_entry:gears:bevel").is_none());
    for handle in ["button:plugin_group:gears:0", "family:plugin_group:gears:0"] {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.frames(3);
        assert!(h.app.plugin_menu.open);
        assert!(h.app.plugin_menu.dialogs.is_empty(), "opening the group opens no command dialog");
        assert!(h.app.control_held.is_empty(), "opening the group queues no plugin execution");
        assert!(crate::scenario::handle_at("menu:Bevel Gear").is_some());
        assert!(crate::scenario::handle_at("menu:Spur Gear").is_some());
        assert!(crate::scenario::handle_at("menu:inspect").is_none(), "only grouped entries appear");
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.frames(2);
        assert!(!h.app.plugin_menu.open, "clicking the same button or arrow closes its menu");
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert!(!h.app.plugin_menu.open, "Escape dismisses the shared menu");
    }
    h.step(&json!({"click":{"handle":"button:plugin_group:gears:0"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"menu:Spur Gear"}})).unwrap();
    assert!(!h.app.plugin_menu.open);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().entry, "spur");
    assert_eq!(h.app.plugin_menu.dialog().unwrap().label, "Spur Gear");
    h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
    h.step(&json!({"click":{"handle":"button:plugin_group:gears:0"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":[100.0,600.0]})).unwrap();
    assert!(!h.app.plugin_menu.open, "an outside click dismisses the shared menu");
    h.step(&json!({"click":{"handle":"button:plugin_group:gears:0"}})).unwrap();
    h.frames(2);
    h.app.preferences.disabled_plugins.insert("gears".into());
    h.frames(2);
    assert!(!h.app.plugin_menu.open, "disabling closes the group's menu");
    assert!(crate::scenario::handle_at("button:plugin_group:gears:0").is_none());
}

#[test]
fn a_numeric_plugin_editor_interrupts_external_joint_drive() {
    use crate::control::tests::{assert_local_editor_interrupts_joint_drive, joint_drive_design};

    let (mut h, arm, _) = joint_drive_design();
    let mut make = entry("make", "edit", json!([]));
    make.input_schema = json!({"type":"object","properties":{"length":{"type":"number","default":20}}});
    h.app.plugin_menu.listed = vec![listed("boxes", vec![make])];
    h.app.plugin_menu.loaded = true;
    assert_local_editor_interrupts_joint_drive(&mut h, arm, |app| {
        open_entry(app, 0, 0);
        assert!(app.dialog.is_none(), "the editor has no viewport pick field");
        assert_eq!(app.plugin_menu.dialog().unwrap().ready(app), Ok(json!({"length":20.0})));
        assert!(preview_commands(app).is_some());
    });
}

#[test]
fn the_menu_lists_install_then_entries_with_a_submenu_for_several() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let empty = rows(&app);
    assert!({
        let i = &empty[0];
        i.id == INSTALL
    });
    assert!(
        {
            let i = &empty[1];
            i.id == LAST_REPORT && !i.enabled
        },
        "no import yet: nothing to show again"
    );
    assert!(&empty[2].is_sep());
    assert!({
        let i = &empty[3];
        i.label == tr!(app, "ui.plugin_menu_empty") && !i.enabled
    });
    app.plugin_menu.listed = vec![
        listed("gears", vec![entry("spur", "edit", json!([{"kind":"menu","name":"Spur Gear"}]))]),
        listed("tools", vec![entry("measure", "read", json!([])), entry("tidy", "edit", json!([{"kind":"ribbon","name":"x"}]))]),
    ];
    let listed_rows = rows(&app);
    assert_eq!(listed_rows.len(), 5);
    assert!(
        {
            let i = &listed_rows[3];
            i.id == "entry:0:0" && i.label == "Spur Gear…"
        },
        "menu slot names the row"
    );
    let menu_node = &listed_rows[4];
    assert!(!menu_node.children.is_empty(), "several entries: a submenu");
    let label = &menu_node.label;
    let sub = &menu_node.children;
    assert_eq!(label, "tools plugin");
    let labels: Vec<&str> = sub.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(labels, ["measure…", "x…"], "a ribbon slot name titles its menu row too");
}

#[test]
fn importer_menu_rows_use_the_same_entry_icon_for_single_entries_and_submenus() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let importer = |name: &str| {
        serde_json::from_value(json!({"name":name,"kind":"importer","extensions":["sample"],
            "input_schema":{"type":"object","x-solidcraft-icon":"format.svg"}}))
        .unwrap()
    };
    let mut plugin = listed("imports", vec![importer("convert")]);
    plugin.images.insert("format.svg".into(), "checked-format-icon".into());
    app.plugin_menu.listed = vec![plugin];
    assert!({
        let item = &rows(&app)[3];
        item.icon == "checked-format-icon"
    });
    app.plugin_menu.listed[0].entries.push(importer("other"));
    let menu = rows(&app);
    let menu_node = &menu[3];
    assert!(!menu_node.children.is_empty(), "several importers have a submenu");
    let rows = &menu_node.children;
    assert!(rows.iter().all(|row| {
        let item = row;
        item.icon == "checked-format-icon"
    }));
    app.plugin_menu.listed[0].images.clear();
    let menu = super::rows(&app);
    let menu_node = &menu[3];
    assert!(!menu_node.children.is_empty(), "several importers have a submenu");
    let rows = &menu_node.children;
    assert!(rows.iter().all(|row| {
        let item = row;
        item.icon == crate::plugin_images::GENERIC
    }));
    app.plugin_menu.listed[0].entries.truncate(1);
    app.plugin_menu.listed[0].entries[0].input_schema = json!({"type":"object"});
    assert!(
        {
            let item = &super::rows(&app)[3];
            item.icon.is_empty()
        },
        "no annotation keeps the old menu row"
    );
    assert_eq!(ribbon_buttons(&app)[0].icon, crate::plugin_images::GENERIC);
}

/// Each plugin is its own thing: every command gets its own menu row (several under the plugin's
/// name) and its own ribbon button, and a plugin turned off in Preferences shows in neither.
#[test]
fn each_plugin_command_has_its_own_menu_row_and_ribbon_button_and_a_disabled_plugin_is_hidden() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![
        listed("gears", vec![entry("spur", "edit", json!([]))]),
        listed("tools", vec![entry("measure", "read", json!([])), entry("tidy", "edit", json!([{"kind":"ribbon","name":"Tidy up"}]))]),
    ];
    let buttons = ribbon_buttons(&app);
    let ids: Vec<&str> = buttons.iter().map(|b| b.id.as_str()).collect();
    assert_eq!(ids, ["plugin_entry:gears:spur", "plugin_entry:tools:measure", "plugin_entry:tools:tidy"]);
    let labels: Vec<&str> = buttons.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(labels, ["gears plugin", "measure", "Tidy up"], "one command: the plugin's name; a ribbon slot names its button");
    assert!(buttons.iter().all(|b| b.icon == "prefs_plugins"), "no manifest icon yet: the generic plugin icon");
    assert!(app.plugin_menu.dialogs.is_empty(), "listing opens nothing");

    let menu = rows(&app);
    assert!({
        let i = &menu[3];
        i.id == "entry:0:0" && i.label == "gears plugin…"
    });
    assert!({
        let menu_node = &menu[4];
        let label = &menu_node.label;
        let rows = &menu_node.children;
        !menu_node.children.is_empty() && (label == "tools plugin" && rows.len() == 2)
    });

    // The ribbon button opens that one command's dialog, titled by it alone.
    assert!(choose_ribbon(&mut app, "plugin_entry:tools:tidy"));
    let dialog = app.plugin_menu.dialogs.pop().expect("its dialog");
    assert_eq!((dialog.plugin.id.as_str(), dialog.entry.as_str(), dialog.label.as_str()), ("tools", "tidy", "Tidy up"));
    assert!(!choose_ribbon(&mut app, "sketch.line"), "a command's id is not a plugin's");

    // The ribbon group's label opens the same menu below it (a narrow ribbon trims buttons).
    let label = egui::Rect::from_min_size(egui::pos2(900.0, 140.0), egui::vec2(60.0, 16.0));
    let listed = app.plugin_menu.listed.clone();
    toggle_below(&mut app, &egui::Context::default(), label);
    assert!(app.plugin_menu.open && app.plugin_menu.y == Some(156.0) && app.plugin_menu.x == 900.0);
    app.plugin_menu.open = false;
    // Opening reads the plugins folder again; this test's plugins are not on disk.
    app.plugin_menu.listed = listed;

    app.preferences.disabled_plugins.insert("gears".into());
    let ids: Vec<String> = ribbon_buttons(&app).into_iter().map(|b| b.id).collect();
    assert_eq!(ids, ["plugin_entry:tools:measure", "plugin_entry:tools:tidy"], "off: no ribbon button");
    let menu = rows(&app);
    assert_eq!(menu.len(), 4, "off: no menu row");
    assert!({
        let menu_node = &menu[3];
        let label = &menu_node.label;
        !menu_node.children.is_empty() && (label == "tools plugin")
    });
    choose_ribbon(&mut app, "plugin_entry:gears:spur");
    choose(&mut app, "entry:0:0");
    assert!(app.plugin_menu.dialogs.is_empty(), "a plugin turned off opens nothing");

    app.preferences.disabled_plugins.insert("tools".into());
    assert!(ribbon_buttons(&app).is_empty());
    assert!({
        let i = &rows(&app)[3];
        i.label == tr!(app, "ui.plugin_menu_all_off") && !i.enabled
    });
}

#[test]
fn plugin_ribbon_slot_labels_and_model_tab_opt_out() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mold = listed(
        "mold",
        vec![
            entry("feature", "edit", json!([{"kind":"ribbon","name":"Inspect","label":"형상인식","model_group":false}])),
            entry("height", "edit", json!([{"kind":"ribbon","name":"Inspect","label":"높이측정","model_group":false}])),
            entry("overview", "read", json!([{"kind":"ribbon","name":"Inspect","label":"개요"}])),
        ],
    );
    app.plugin_menu.listed = vec![mold];
    let model_buttons = ribbon_buttons(&app);
    assert_eq!(model_buttons.len(), 1);
    assert_eq!(model_buttons[0].id, "plugin_entry:mold:overview");
    assert_eq!(model_buttons[0].label, "개요");
}

/// #29501: a standalone ribbon button with no label of its own shows its entry's schema title,
/// not its raw id; an entry with no title still shows its id, and a label still wins. (A slot
/// name other than a tab name or "Model" is still read as the label, as before.)
#[test]
fn a_ribbon_button_shows_its_entrys_title_before_its_id() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut gear = entry("make_gear", "edit", json!([{"kind":"ribbon","name":"Model"}]));
    gear.input_schema = json!({"type":"object","title":"Spur Gear"});
    let plain = entry("make_rack", "edit", json!([{"kind":"ribbon","name":"Model"}]));
    let mut labelled = entry("make_worm", "edit", json!([{"kind":"ribbon","name":"Model","label":"Worm"}]));
    labelled.input_schema = json!({"type":"object","title":"Worm Gear"});
    app.plugin_menu.listed = vec![listed("gears", vec![gear, plain, labelled])];
    let buttons = ribbon_buttons(&app);
    let label = |id: &str| buttons.iter().find(|b| b.id == format!("plugin_entry:gears:{id}")).map(|b| (b.label.clone(), b.name.clone()));
    assert_eq!(label("make_gear"), Some(("Spur Gear".to_owned(), "gears plugin: Spur Gear".to_owned())), "{buttons:?}");
    assert_eq!(label("make_rack").map(|l| l.0), Some("make_rack".to_owned()), "no title: the id, as before");
    assert_eq!(label("make_worm").map(|l| l.0), Some("Worm".to_owned()), "a label still wins");
}

#[test]
fn plugin_slots_display_custom_label_on_ribbon_tab() {
    let mut h = crate::scenario::Harness::new();
    let root = h.dir.join("plugins-slots-custom");
    let package = root.join("mold-helper");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("entry.wasm"), []).unwrap();
    std::fs::write(
        package.join("plugin.json"),
        json!({
            "id": "mold-helper", "name": "Mold helper", "version": "1.0", "capabilities": ["commands@0.1"],
            "runtime": {
                "module": "entry.wasm",
                "commands": [],
                "entries": [
                    {"name": "feature", "effect": "edit", "slots": [{"kind": "ribbon", "name": "Inspect", "label": "형상인식", "model_group": false}]},
                    {"name": "height", "effect": "edit", "slots": [{"kind": "ribbon", "name": "Inspect", "label": "높이측정", "model_group": false}]}
                ]
            }
        })
        .to_string(),
    )
    .unwrap();
    h.app.session.plugin_state.plugins_dir = Some(root);
    crate::plugin_slots::invalidate(&mut h.app);
    crate::plugin_slots::refresh(&mut h.app);
    crate::plugin_slots::wait_for_discovery(&mut h.app);
    crate::test_support::frame(&h.ctx, egui::RawInput::default(), |ui| {
        let groups = crate::plugin_slots::ribbon_groups(&h.app, ui, "INSPECT");
        assert_eq!(groups.len(), 1);
        let group = groups[0].group(ui);
        assert_eq!(group.label, "Mold helper");
        assert_eq!(group.buttons.len(), 2);
        assert_eq!(group.buttons[0].label, "형상인식");
        assert_eq!(group.buttons[1].label, "높이측정");
    });
    crate::plugin_menu::ensure_listed(&mut h.app);
    assert!(crate::plugin_menu::ribbon_buttons(&h.app).is_empty());
}

#[test]
fn plugin_dialog_titles_are_the_command_alone_and_plugin_text_has_no_long_dashes() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut gears = listed("gears", vec![entry("spur", "edit", json!([]))]);
    gears.name = "Gears".into();
    app.plugin_menu.listed = vec![gears];
    open_entry(&mut app, 0, 0);
    assert_eq!(app.plugin_menu.dialog().map(|d| d.label.as_str()), Some("Gears"), "no \"- Plugins\" after it");
    // Every plugin string the user can see, in English and in the sources that draw them.
    let en: serde_json::Map<String, Value> = serde_json::from_str(include_str!("../../../assets/locales/en.json")).expect("en.json");
    for (key, text) in en.iter().filter(|(k, _)| k.contains("plugin")) {
        let text = text.as_str().unwrap_or_default();
        assert!(!text.contains(['\u{2014}', '\u{2013}']), "{key}: {text}");
    }
    for (file, source) in [
        ("plugin_menu.rs", include_str!("plugin_menu.rs")),
        ("plugins.rs", include_str!("plugins.rs")),
        ("plugin_install.rs", include_str!("plugin_install.rs")),
    ] {
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            assert!(!line.contains(['\u{2014}', '\u{2013}']), "{file}: {line}");
        }
    }
}

/// File › Plugins… is one row that opens Preferences on the Plugins page, at any window width.
#[test]
fn file_plugins_row_opens_preferences_on_the_plugins_page() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let rows = crate::toolbar::file_rows(&app);
    let settings = rows
        .iter()
        .find_map(|row| match row {
            node if node.label == "Settings" => Some(&node.children),
            _ => None,
        })
        .expect("File has Settings");
    let item = settings
        .iter()
        .find_map(|r| match r {
            i if i.id == "plugins.preferences" => Some(i),
            _ => None,
        })
        .expect("File has a Plugins… row");
    assert_eq!(item.label, format!("{}…", tr!(app, "ui.plugins")));
    assert!(
        !rows.iter().any(|r| {
            let menu_node = r;
            let label = &menu_node.label;
            !menu_node.children.is_empty() && (label == tr!(app, "ui.plugins"))
        }),
        "no Plugins submenu"
    );
    crate::toolbar::run_file_row(&mut app, "plugins.preferences");
    assert!(app.prefs_window.shell.open);
}

/// Each plugin entry has its own dialog: opening a second one leaves the first open with its values.
#[test]
fn each_plugin_entry_has_its_own_dialog_with_its_own_values() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let with_size = |name: &str| {
        let mut e = entry(name, "edit", json!([]));
        e.input_schema = json!({"type":"object","properties":{"size":{"type":"number","default":1.0}}});
        e
    };
    app.plugin_menu.listed = vec![listed("gears", vec![with_size("spur")]), listed("bolts", vec![with_size("hex")])];
    open_entry(&mut app, 0, 0);
    app.plugin_menu.dialogs[0].fields.as_mut().unwrap()[0].1 = Input::Number(42.0);
    open_entry(&mut app, 1, 0);
    assert_eq!(app.plugin_menu.dialogs.iter().map(|d| d.entry.as_str()).collect::<Vec<_>>(), ["spur", "hex"], "both stay open");
    assert_ne!(app.plugin_menu.dialogs[0].id, app.plugin_menu.dialogs[1].id, "a window each");
    let size = |d: &EntryDialog| d.fields.as_ref().unwrap()[0].1.clone();
    assert!(matches!(size(&app.plugin_menu.dialogs[0]), Input::Number(v) if v == 42.0));
    assert!(matches!(size(&app.plugin_menu.dialogs[1]), Input::Number(v) if v != 42.0), "no value leaks to the other plugin");
    // Choosing an entry that is already open keeps its dialog as it is.
    open_entry(&mut app, 0, 0);
    assert_eq!(app.plugin_menu.dialogs.len(), 2);
    assert!(matches!(size(&app.plugin_menu.dialogs[0]), Input::Number(v) if v == 42.0));
    // Both draw, and closing one leaves the other.
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = app.plugin_menu.listed.clone();
    open_entry(&mut h.app, 0, 0);
    open_entry(&mut h.app, 1, 0);
    h.frames(3);
    assert_eq!(h.app.plugin_menu.dialogs.len(), 2, "both are drawn and stay open");
    h.app.plugin_menu.dialogs.remove(0);
    h.frames(2);
    assert_eq!(h.app.plugin_menu.dialogs.iter().map(|d| d.entry.as_str()).collect::<Vec<_>>(), ["hex"]);
}

/// A plugin command's dialog opens in the docked feature card at the view's right edge, where
/// built-in tools open theirs. A second dialog open at the same time floats.
#[test]
fn plugin_dialog_opens_docked_like_a_built_in_tool() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("gears", vec![entry("spur", "edit", json!([])), entry("hex", "edit", json!([]))])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    h.frames(4);
    let first = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
    let card = h.ctx.memory(|m| m.area_rect(first)).expect("the dialog is drawn");
    let (_, docked) = crate::shell::floating_editor_anchor(&h.app, &h.ctx);
    // The card's frame margin lies between its drawn edge and the anchor.
    assert!((docked.x - card.right()).abs() <= 12.0 && (card.top() - docked.y).abs() <= 2.0, "docked at {docked:?}: {card:?}");

    open_entry(&mut h.app, 0, 1);
    h.frames(4);
    assert_eq!(h.app.plugin_menu.dialogs.len(), 2);
    let second = dialog_window_id(&h.app.plugin_menu.dialogs[1], false);
    let floating = h.ctx.memory(|m| m.area_rect(second)).expect("the second dialog is drawn");
    assert!((floating.right() - docked.x).abs() > 12.0, "the second dialog floats: {floating:?}");
    assert_eq!(h.ctx.memory(|m| m.area_rect(first)).map(|r| r.min), Some(card.min), "the first one stays docked");
}

/// #30979: a docked plugin dialog's card widens so a dropdown shows its longest choice in full,
/// and a dialog with short choices keeps a card's width.
#[test]
fn a_docked_plugin_dialog_widens_for_its_longest_choice() {
    let long = "Carve into the face of the body";
    let schema =
        |choices: [&str; 2]| json!({"type":"object","properties":{"mode":{"type":"string","title":"Mode","enum":choices,"default":choices[0]}}});
    let with = |name: &str, choices: [&str; 2]| -> solidcraft_engine::plugin::Entry {
        serde_json::from_value(json!({"name":name,"effect":"edit","input_schema":schema(choices),"slots":[]})).unwrap()
    };
    let card = solidcraft_theme::Tokens::get().form_card_width;
    for (index, choices, wide) in [(0, ["In", "Out"], false), (1, [long, "Raise"], true)] {
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = vec![listed("curves", vec![with("short", ["In", "Out"]), with("long", [long, "Raise"])])];
        h.app.plugin_menu.loaded = true;
        open_entry(&mut h.app, 0, index);
        h.frames(6);
        let window = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
        let drawn = h.ctx.memory(|m| m.area_rect(window)).expect("the dialog is drawn");
        let field = crate::scenario::rect_of("plugin_dialog:field:mode").expect("the dropdown is drawn");
        let needed = h.ctx.fonts_mut(|f| {
            f.layout_no_wrap(choices[0].to_owned(), egui::FontId::proportional(solidcraft_theme::Tokens::get().font_label), egui::Color32::WHITE)
                .size()
                .x
        });
        if wide {
            assert!(
                drawn.width() > card + 20.0 && drawn.width() <= card * 2.0 + 40.0,
                "the card widened within its limit: {drawn:?}, a card is {card}"
            );
            assert!(field.width() > needed, "the dropdown ({}) has room for its longest choice ({needed})", field.width());
        } else {
            assert!(drawn.width() <= card + 40.0, "short choices keep a card's width: {drawn:?}, a card is {card}");
        }
    }
}

/// #32575: the card widens for its longest choice also when a long field label widens the label
/// column. The width settles, stays within its limit and the window, and needs no more frames at
/// rest than a form without the label; a form with a short label keeps the width it has without it.
#[test]
fn a_docked_plugin_dialog_widens_for_its_longest_choice_beside_a_long_label() {
    let place = ["centred on the drawing", "corner at the sketch origin"];
    let long = ["Carve into the face of the body, all the way to the far side of it", "Raise"];
    let t = solidcraft_theme::Tokens::get();
    // The settled card, its dropdown's width and the frames drawn in a second at rest.
    let drawn = |size: [f32; 2], label: Option<&str>, choices: [&str; 2]| {
        let mut properties = json!({"place":{"type":"string","title":"Stock position","enum":choices,"default":choices[0]}});
        if let Some(label) = label {
            properties["safe_z"] = json!({"type":"number","title":label,"default":10,"unit":"mm"});
        }
        let mut form = entry("pocket", "edit", json!([]));
        form.input_schema = json!({"type":"object","properties":properties});
        let mut h = harness_after_plugin_scan();
        h.call("ui.resize", json!({"width":size[0],"height":size[1]}));
        h.app.plugin_menu.listed = vec![listed("cam", vec![form])];
        h.app.plugin_menu.loaded = true;
        open_entry(&mut h.app, 0, 0);
        // The live preview asks for frames until its worker answers, in real time: how many are
        // drawn at rest would depend on how fast the machine is.
        h.app.plugin_menu.dialogs[0].preview = false;
        h.frames(6);
        let window = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
        let card = |h: &crate::scenario::Harness| h.ctx.memory(|m| m.area_rect(window)).expect("the dialog is drawn");
        let field = || crate::scenario::rect_of("plugin_dialog:field:place").expect("the dropdown is drawn").width();
        let settled = (card(&h), field());
        for _ in 0..8 {
            h.frame();
            let now = (card(&h), field());
            assert!(
                (now.0.width() - settled.0.width()).abs() < 0.5 && (now.1 - settled.1).abs() < 0.5,
                "{size:?} {label:?}: the width settles: {settled:?}, then {now:?}"
            );
        }
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]));
        assert!(settled.0.left() >= window.left() && settled.0.right() <= window.right(), "{size:?} {label:?}: within the window: {settled:?}");
        (settled.0.width(), settled.1, frames_at_rest_after_plugin_events(&mut h))
    };
    for size in [[1600.0, 1000.0], [1280.0, 720.0], [640.0, 480.0], [420.0, 700.0]] {
        let (card, full, rest) = drawn(size, None, place);
        assert!(rest <= 2, "{size:?}: no endless redraw without a label either: {rest} frames at rest");
        let (short_card, short_field, _) = drawn(size, Some("Safe height"), place);
        assert!((short_card - card).abs() < 0.5 && (short_field - full).abs() < 0.5, "{size:?}: a short label changes nothing: {short_card}, {card}");
        for label in ["Safe height above stock", "Safe height above the raw stock"] {
            let (wide, field, frames) = drawn(size, Some(label), place);
            // In the narrowest window the card already fills the window beside its margins.
            let fills = wide > size[0] - t.space_24 - 4.0;
            assert!(field > full - 0.5 || fills, "{size:?} {label}: the dropdown ({field}) has the room it has without the label ({full}): {wide}");
            assert!(wide > card, "{size:?} {label}: the card also has room for the label: {wide}, {card} without it");
            assert!(frames <= rest + 2, "{size:?} {label}: no endless redraw: {frames} frames at rest, {rest} without the label");
            let (widest, cut, _) = drawn(size, Some(label), long);
            assert!(widest <= t.form_card_width * 2.0 + t.form_label_width, "{size:?} {label}: within the limit: {widest}");
            assert!(cut > field - 0.5, "{size:?} {label}: a longer choice gets at least as much room: {cut}, {field}");
        }
        // A long label and a short choice: the label's growth alone, and no endless redraw.
        for label in ["Safe height above stock", "Safe height above the top of the raw"] {
            let (_, _, frames) = drawn(size, Some(label), ["In", "Out"]);
            assert!(frames <= rest + 2, "{size:?} {label}: {frames} frames at rest, {rest} without the label");
        }
    }
}

/// Long field labels that cross the wide-card label threshold and dropdowns at fractional display
/// scales must settle at one stable position and width without oscillating sideways.
#[test]
fn a_docked_plugin_dialog_stays_still_with_long_labels_and_at_fractional_scales() {
    let long_label = "Radial support spacing along outer rim";
    let very_long_label = "Radial support spacing measured along the outer rim perimeter";
    for &scale in &[1.0_f32, 1.25, 1.5] {
        for &(name, label, choices) in &[
            ("long_label_short_choice", long_label, Some(["In", "Out"])),
            ("long_label_no_choice", long_label, None),
            ("short_label_medium_choice", "Radial supports", Some(["Concentric Circles", "Hexagonal"])),
            ("very_long_label_medium_choice", very_long_label, Some(["Concentric Circles", "Hexagonal"])),
        ] {
            let mut properties = json!({
                "spacing": {"type": "number", "title": label, "default": 6.0, "unit": "mm"},
            });
            if let Some(choices) = choices {
                properties["shape"] = json!({"type": "string", "title": "Cell shape", "enum": choices, "default": choices[0]});
            }
            let mut form = entry("pattern_grid", "edit", json!([]));
            form.input_schema = json!({"type": "object", "properties": properties});
            let mut h = harness_after_plugin_scan();
            h.screen_scale = Some(scale);
            h.ctx.options_mut(|o| o.max_passes = 2.try_into().unwrap());
            h.app.plugin_menu.listed = vec![listed("grid", vec![form])];
            h.app.plugin_menu.loaded = true;
            open_entry(&mut h.app, 0, 0);
            h.app.plugin_menu.dialogs[0].preview = false;
            h.frames(4);
            let window = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
            let settled = h.ctx.memory(|m| m.area_rect(window)).expect("the dialog is drawn");
            for step in 0..12 {
                h.frame();
                let now = h.ctx.memory(|m| m.area_rect(window)).expect("the dialog is drawn");
                assert!(
                    (now.left() - settled.left()).abs() < 0.01 && (now.width() - settled.width()).abs() < 0.01,
                    "{name} at scale {scale} frame {step}: shifted sideways from {settled:?} to {now:?}"
                );
            }
            let rest = frames_at_rest_after_plugin_events(&mut h);
            assert!(rest <= 2, "{name} at scale {scale}: kept redrawing at rest ({rest} frames)");
        }
    }
    // When a conditional dropdown with long options hides, the card narrows back and settles.
    let mut form = entry("conditional_width", "edit", json!([]));
    form.input_schema = json!({
        "type": "object",
        "properties": {
            "show": {"type": "boolean", "title": "Advanced", "default": true},
            "shape": {
                "type": "string",
                "title": "Cell shape",
                "enum": ["Concentric Circles With Radial Ribs", "Hex"],
                "default": "Concentric Circles With Radial Ribs",
                "x-solidcraft-visible-when": {"field": "show", "eq": true}
            }
        }
    });
    let mut h = harness_after_plugin_scan();
    h.screen_scale = Some(1.25);
    h.app.plugin_menu.listed = vec![listed("grid", vec![form])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    h.app.plugin_menu.dialogs[0].preview = false;
    h.frames(4);
    let window = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
    let wide = h.ctx.memory(|m| m.area_rect(window)).unwrap();
    if let Some(fields) = &mut h.app.plugin_menu.dialogs[0].fields {
        for (field, input) in fields {
            if field.key == "show" {
                *input = Input::Boolean(false);
            }
        }
    }
    h.frames(4);
    let narrow = h.ctx.memory(|m| m.area_rect(window)).unwrap();
    assert!(narrow.width() < wide.width() - 20.0, "hiding long dropdown narrows card: {wide:?} -> {narrow:?}");
    let rest = frames_at_rest_after_plugin_events(&mut h);
    assert!(rest <= 2, "narrowed card settles at rest ({rest} frames, asked by {:?})", h.ctx.repaint_causes());
    let after = h.ctx.memory(|m| m.area_rect(window)).unwrap();
    assert!(
        (after.left() - narrow.left()).abs() < 0.01 && (after.width() - narrow.width()).abs() < 0.01,
        "narrowed card stays where it is: {narrow:?} -> {after:?}"
    );
}

/// While Redefine Sketch Plane's card holds the docked place, a plugin dialog floats beside it
/// rather than over it.
#[test]
fn plugin_dialog_floats_while_redefine_sketch_plane_is_docked() {
    let mut h = crate::scenario::Harness::new();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let sketch = h.app.session.doc.features.last().unwrap().id;
    h.app.tree.redefine = Some(sketch);
    h.app.plugin_menu.listed = vec![listed("gears", vec![entry("spur", "edit", json!([]))])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    h.frames(4);
    assert_eq!(h.app.tree.redefine, Some(sketch), "Redefine Sketch Plane is still open");
    let window = dialog_window_id(&h.app.plugin_menu.dialogs[0], false);
    let card = h.ctx.memory(|m| m.area_rect(window)).expect("the dialog is drawn");
    let (_, docked) = crate::shell::floating_editor_anchor(&h.app, &h.ctx);
    assert!((card.right() - docked.x).abs() > 12.0 || (card.top() - docked.y).abs() > 2.0, "the dialog floats: {card:?}, dock at {docked:?}");
}

/// A reopened plugin command keeps its window position within the design. Another entry gets
/// a separate window, while the serial id of each new run still changes (#18684).
#[test]
fn plugin_dialog_reopen_remembers_dragged_window_position() {
    let mut h = crate::scenario::Harness::new();
    assert!(!h.app.preferences.plugin_remember_dialog_position);
    h.app.preferences.plugin_remember_dialog_position = true;
    h.app.plugin_menu.listed = vec![listed("gears", vec![entry("spur", "edit", json!([])), entry("hex", "edit", json!([]))])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    // No preview: its answer (a refusal, the test's package has no folder) puts a status row over
    // the fields on whichever frame it lands, on a loaded machine under the click on Cancel.
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(4);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let (first_serial, first_id) = (dialog.id, dialog_window_id(dialog, true));
    assert_ne!(dialog_window_id(dialog, false), first_id, "opt-out uses the old serial-based identity");
    let first = h.ctx.memory(|m| m.area_rect(first_id)).expect("window is placed");
    let header = crate::scenario::rect_of("dialog:header").unwrap();
    let from = egui::pos2(header.left() + 48.0, header.center().y);
    h.call("ui.drag", json!({"x0":from.x,"y0":from.y,"x1":from.x-105.0,"y1":from.y+55.0,"steps":8}));
    h.frames(5);
    let dragged = h.ctx.memory(|m| m.area_rect(first_id)).unwrap();
    assert!((dragged.min - first.min).length() > 30.0, "drag moved the window: {first:?} -> {dragged:?}");

    h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
    h.frames(2);
    assert!(h.app.plugin_menu.dialogs.is_empty(), "Cancel closes the old instance");
    open_entry(&mut h.app, 0, 0);
    h.frames(4);
    let reopened = h.app.plugin_menu.dialog().unwrap();
    assert_ne!(reopened.id, first_serial, "a new run gets a new serial");
    assert_eq!(dialog_window_id(reopened, true), first_id, "the command's window keeps its egui identity");
    let again = h.ctx.memory(|m| m.area_rect(first_id)).unwrap();
    assert!((again.min - dragged.min).length() <= 2.0, "reopening keeps the moved position: {dragged:?} -> {again:?}");

    open_entry(&mut h.app, 0, 1);
    let other = h.app.plugin_menu.dialog().unwrap();
    assert_ne!(dialog_window_id(other, true), first_id, "a different entry has its own position");
}

/// A 20 x 20 x 10 box in the home view, with a plugin whose one command has [`pick_schema`].
fn box_and_pick_plugin() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    box_in_home_view(&mut h);
    let mut seats = entry("seats", "edit", json!([]));
    seats.input_schema = pick_schema();
    h.app.plugin_menu.listed = vec![listed("inserts", vec![seats])];
    // The test's own list: the installed plugins are not read over it.
    h.app.plugin_menu.loaded = true;
    h
}

fn box_in_home_view(h: &mut Harness) {
    h.app.run("solid.box", json!({"length":20,"width":20,"height":10,"corner":[0,0,0]})).unwrap();
    h.app.run("select.clear", json!({})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"home"}})).unwrap();
    h.step(&json!({"call":"ui.view","params":{"view":"fit"}})).unwrap();
    h.settle();
}

/// Open the plugin's dialog. Its window is in the middle of the view: the picks below are made
/// on the box's bottom front edge and its right face, beside it.
fn open_dialog(h: &mut crate::scenario::Harness) {
    open_entry(&mut h.app, 0, 0);
    // No preview: its answer (here a refusal, the test's package has no folder) puts a status row
    // over the fields on whichever frame it lands, on a loaded machine under a click on a field.
    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
    h.frames(2);
}

fn picks(h: &crate::scenario::Harness) -> Vec<Vec<Sel>> {
    let dialog = h.app.plugin_menu.dialog().unwrap();
    dialog.fields.iter().flatten().filter_map(|(_, input)| if let Input::Selection(p) = input { Some(p.clone()) } else { None }).collect()
}

fn conditional_pick_plugin(condition: &str) -> crate::scenario::Harness {
    let mut h = box_and_pick_plugin();
    let schema = &mut h.app.plugin_menu.listed[0].entries[0].input_schema;
    schema["properties"]["pick"] = json!({"type":"boolean","default":false});
    for field in ["edges", "body"] {
        schema["properties"][field][condition] = json!({"field":"pick","eq":true});
    }
    h
}

#[test]
fn conditional_selection_fields_take_unclaimed_picks_when_they_become_available() {
    for condition in ["x-solidcraft-visible-when", "x-solidcraft-enabled-when"] {
        for state in ["empty", "existing", "scalar_hook", "reveal_before_first_frame"] {
            let mut h = conditional_pick_plugin(condition);
            let early_reveal = state == "reveal_before_first_frame";
            h.app.plugin_menu.listed[0].entries[0].dialog_hook = state == "scalar_hook" || early_reveal;
            h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
            h.frames(2);
            let Some(edge @ Sel::Edge { body, .. }) = h.app.session.selection.first() else { panic!("an edge is selected") };
            let edge = edge.clone();
            h.app.session.selection.push(Sel::Body { name: body.clone() });
            open_entry(&mut h.app, 0, 0);
            let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
            dialog.preview = false;
            let id = dialog.id;
            if state == "scalar_hook" || early_reveal {
                let reply = if early_reveal { r#"{"pick":{"value":true}}"# } else { r#"{"depth":{"hint":"Computed depth"}}"# };
                let update = solidcraft_engine::plugin::dialog::apply(
                    &dialog.hook.as_ref().unwrap().schema,
                    &hook_values(dialog.fields.as_ref().unwrap()),
                    &Default::default(),
                    Some(reply),
                    false,
                )
                .unwrap();
                let (send, receive) = std::sync::mpsc::channel();
                send.send(Ok(update)).unwrap();
                let hook = dialog.hook.as_mut().unwrap();
                hook.submitted = Some(0);
                hook.pending = Some((0, receive));
                poll_hooks(&mut h.app, &h.ctx);
                let dialog = h.app.plugin_menu.dialogs.last().unwrap();
                assert!(dialog.picked_on.is_some(), "a scalar hook records document provenance");
                if early_reveal {
                    let fields = dialog.fields.as_ref().unwrap();
                    let (_, input) = fields.iter().find(|(field, _)| field.key == "pick").unwrap();
                    assert!(matches!(input, Input::Boolean(true)), "the hook updates the displayed controller before drawing");
                    let (edges, _) = fields.iter().find(|(field, _)| field.key == "edges").unwrap();
                    assert!(edges.visible && edges.enabled, "the hook reveals the field before drawing");
                }
            }
            if !early_reveal {
                h.frames(2);
                assert_eq!(picking(&h.app), None, "{condition}: unavailable fields do not pick");
                let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
                set_input(fields, "pick", Input::Boolean(true));
                if state == "existing" {
                    set_input(fields, "edges", Input::Selection(vec![edge.clone()]));
                }
            }
            h.frames(2);
            assert_eq!(picking(&h.app), Some(id), "{condition}/{state}: the newly usable field starts picking");
            assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
            let [edges, bodies] = &picks(&h)[..] else { panic!() };
            assert_eq!(edges, std::slice::from_ref(&edge), "current selection is accepted once, and existing picks are preserved");
            assert!(bodies.is_empty(), "one viewport selection never fills two fields");
            h.frames(2);
            assert_eq!(picks(&h)[0], vec![edge], "drawing again does not repeat the prefill");
            let picker = h.app.dialog.take().unwrap();
            stop_picking(&mut h.app, picker);
            h.frames(2);
            assert_eq!(picking(&h.app), None, "an unchanged available field does not restart a stopped picker");
        }
    }
}

#[test]
fn conditional_selection_fields_leave_active_pickers_in_charge() {
    for condition in ["x-solidcraft-visible-when", "x-solidcraft-enabled-when"] {
        for owner in ["native", "another_plugin", "this_dialog"] {
            let mut h = conditional_pick_plugin(condition);
            if owner == "this_dialog" {
                let schema = &mut h.app.plugin_menu.listed[0].entries[0].input_schema;
                schema["properties"]["extra"] = schema["properties"]["edges"].clone();
                schema["properties"]["extra"]["title"] = json!("Other edges");
                for key in ["edges", "body"] {
                    schema["properties"][key].as_object_mut().unwrap().remove(condition);
                }
            }
            h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
            h.frames(2);
            open_entry(&mut h.app, 0, 0);
            h.app.plugin_menu.dialogs[0].preview = false;
            h.frames(2);
            match owner {
                "native" => {
                    h.step(&json!({"start":"solid.fillet"})).unwrap();
                }
                "another_plugin" => {
                    let mut other = entry("other", "edit", json!([]));
                    other.input_schema = pick_schema();
                    h.app.plugin_menu.listed[0].entries.push(other);
                    open_entry(&mut h.app, 0, 1);
                    h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
                }
                _ => {
                    h.step(&json!({"click":{"handle":"plugin_dialog:field:body"}})).unwrap();
                }
            }
            h.frames(2);
            let before_owner = picking(&h.app);
            let before_active = h.app.dialog.as_ref().map(|dialog| dialog.active);
            if owner == "this_dialog" {
                let dialog = &h.app.plugin_menu.dialogs[0];
                assert_eq!(before_active, dialog.selection_keys().iter().position(|key| key == "body"));
            }
            let picks_of = |dialog: &EntryDialog| {
                dialog
                    .fields
                    .iter()
                    .flatten()
                    .filter_map(|(_, input)| if let Input::Selection(picks) = input { Some(picks.clone()) } else { None })
                    .collect::<Vec<_>>()
            };
            let before_picks = picks_of(&h.app.plugin_menu.dialogs[0]);
            set_input(h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap(), "pick", Input::Boolean(true));
            h.frames(2);
            if owner == "native" {
                assert!(
                    matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Fillet { .. })),
                    "the native picker stays active"
                );
            } else {
                assert_eq!(picking(&h.app), before_owner, "{condition}/{owner}: the active field keeps priority");
                assert_eq!(h.app.dialog.as_ref().map(|dialog| dialog.active), before_active, "the chosen slot keeps priority");
            }
            assert_eq!(picks_of(&h.app.plugin_menu.dialogs[0]), before_picks, "a busy viewport does not prefill another field");
            if owner != "this_dialog" {
                if let Some(picker) = h.app.dialog.take() {
                    stop_picking(&mut h.app, picker);
                }
                h.frames(2);
                assert_eq!(picking(&h.app), None, "releasing another picker alone does not claim the viewport");
            }
        }
    }
}

#[test]
fn newly_available_selection_field_does_not_take_over_a_paused_plugin_picker() {
    let mut h = conditional_pick_plugin("x-solidcraft-visible-when");
    h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.session.selection.first(), Some(Sel::Edge { .. })));
    open_dialog(&mut h);
    assert!(h.app.dialog.is_none() && h.app.tool.is_none());
    assert!(picks(&h).iter().all(Vec::is_empty));

    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.sketch_faces = Some(SketchFaces::new());
    set_input(dialog.fields.as_mut().unwrap(), "pick", Input::Boolean(true));
    start_newly_available_picking(&mut h.app);

    assert_eq!(picking(&h.app), None);
    assert!(picks(&h).iter().all(Vec::is_empty));
    assert!(!h.app.plugin_menu.dialogs.last().unwrap().selection_used);
}

#[test]
fn conditional_selection_fields_do_not_reuse_selection_after_another_field_was_cleared() {
    for condition in ["x-solidcraft-visible-when", "x-solidcraft-enabled-when"] {
        let mut h = conditional_pick_plugin(condition);
        h.app.plugin_menu.listed[0].entries[0].input_schema["properties"]["edges"].as_object_mut().unwrap().remove(condition);
        h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
        h.frames(2);
        let Some(Sel::Edge { body, .. }) = h.app.session.selection.first().cloned() else { panic!("an edge is selected") };
        h.app.session.selection.push(Sel::Body { name: body });
        open_entry(&mut h.app, 0, 0);
        h.app.plugin_menu.dialogs[0].preview = false;
        h.frames(2);
        assert_eq!(picks(&h)[0].len(), 1, "the opening field took the edge");
        h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
        h.frames(2);
        let picker = h.app.dialog.take().unwrap();
        stop_picking(&mut h.app, picker);
        h.frames(2);
        assert!(picks(&h).iter().all(Vec::is_empty));
        assert!(h.app.session.selection.iter().any(|pick| matches!(pick, Sel::Body { .. })), "the viewport still offers a body");
        set_input(h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap(), "pick", Input::Boolean(true));
        h.frames(2);
        let dialog = &h.app.plugin_menu.dialogs[0];
        assert_eq!(picking(&h.app), Some(dialog.id));
        assert_eq!(h.app.dialog.as_ref().map(|p| p.active), dialog.selection_keys().iter().position(|key| key == "body"));
        assert!(picks(&h).iter().all(Vec::is_empty), "the same viewport selection must not fill Body after Edges was cleared");
    }
}

#[test]
fn selection_fields_pick_in_the_viewport_each_into_its_own_field() {
    let mut h = box_and_pick_plugin();
    open_dialog(&mut h);
    let id = h.app.plugin_menu.dialog().unwrap().id;
    assert_eq!(picking(&h.app), Some(id), "the first selection field takes the viewport's picks");
    assert_eq!(h.app.dialog.as_ref().unwrap().active, 0);
    // An edge clicked in the view goes into Edges, and nowhere else.
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.frames(2);
    let [edges, body] = &picks(&h)[..] else { panic!() };
    assert!(matches!(edges[..], [Sel::Edge { .. }]), "{edges:?}");
    assert!(body.is_empty(), "the other field keeps its own picks");
    // Body to modify, clicked: the next click picks the body there.
    h.step(&json!({"click":{"handle":"plugin_dialog:field:body"}})).unwrap();
    h.frames(2);
    assert_eq!(h.app.dialog.as_ref().map(|d| d.active), Some(1), "the clicked field is the active one");
    h.step(&json!({"click":{"world":[20,10,5]}})).unwrap();
    h.frames(2);
    let [edges, body] = &picks(&h)[..] else { panic!() };
    assert_eq!(edges.len(), 1, "picking the body leaves Edges alone");
    let Sel::Edge { body: name, .. } = &edges[0] else { panic!() };
    assert_eq!(body, &[Sel::Body { name: name.clone() }]);
    let sent = h.app.plugin_menu.dialog().unwrap().ready(&h.app).expect("both filled");
    assert_eq!(sent["edges"][0]["type"], "edge");
    assert_eq!(sent["body"][0]["type"], "body");
    // Cancel: the picking stops with the window, and the design is as it was.
    let doc = h.app.session.doc.clone();
    h.app.plugin_menu.dialogs.clear();
    h.frames(2);
    assert!(h.app.dialog.is_none(), "no picks are taken for a closed dialog");
    assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
}

#[test]
fn the_selection_fills_only_the_first_field_and_a_design_change_clears_the_picks() {
    let mut h = box_and_pick_plugin();
    // An edge and the body selected: Edges takes the edge, Body to modify stays empty.
    h.step(&json!({"click":{"world":[10,0,10]}})).unwrap();
    h.frames(2);
    let Some(Sel::Edge { body, .. }) = h.app.session.selection.first().cloned() else { panic!("{:?}", h.app.session.selection) };
    h.app.session.selection.push(Sel::Body { name: body.clone() });
    open_dialog(&mut h);
    let [edges, picked_body] = &picks(&h)[..] else { panic!() };
    assert!(matches!(edges[..], [Sel::Edge { .. }]), "{edges:?}");
    assert!(picked_body.is_empty(), "one selection never fills two fields");
    // The design changes under the open dialog: the picks are cleared, and it says so.
    h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"corner":[40,0,0]})).unwrap();
    h.frames(2);
    assert!(picks(&h).iter().all(Vec::is_empty), "references into the old model are dropped");
    assert!(h.app.plugin_menu.dialog().unwrap().picks_cleared);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app), Err(tr!("ui.plugin_dialog_missing", field = "Edges")));
    // Turning the view changes nothing.
    h.step(&json!({"click":{"world":[10,0,0]}})).unwrap();
    h.frames(2);
    h.step(&json!({"call":"ui.view","params":{"view":"top"}})).unwrap();
    h.settle();
    assert_eq!(picks(&h)[0].len(), 1, "the camera is not the design");
    assert!(!h.app.plugin_menu.dialog().unwrap().picks_cleared);
}

fn sketch_with_plugin_face(h: &mut Harness) -> Vec<Vec<Sel>> {
    h.app.plugin_menu.listed[0].entries[0].input_schema = json!({
        "type":"object","required":["face"],"properties":{
            "face":{"type":"array","title":"Face","minItems":1,"maxItems":1,
                "x-solidcraft-selection":{"version":1,"accept":["face"]}}
        }
    });
    open_dialog(h);
    h.step(&json!({"click":{"world":[20,10,5]}})).unwrap();
    h.frames(2);
    let before = picks(h);
    assert!(matches!(&before[0][..], [Sel::Face { .. }]), "{before:?}");
    h.app.run("sketch.create", json!({"plane":{"face":[20,10,5]},"project_edges":false})).unwrap();
    h.frames(2);
    assert!(picking(&h.app).is_none());
    assert!(crate::scenario::handle_at("plugin_dialog:field:face").is_none());
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err());
    before
}

#[test]
fn plugin_face_pick_checks_pending_position_after_sketch_cancel() {
    let mut h = box_and_pick_plugin();
    h.app.run("component.from_bodies", json!({"bodies":["Body1"]})).unwrap();
    let occurrence = h.app.session.doc.occurrences[0].id;
    h.app.run("select.clear", json!({})).unwrap();
    h.settle();
    sketch_with_plugin_face(&mut h);
    h.app.run("occurrence.move", json!({"occurrence":occurrence,"translate":[10,0,0],"move_grounded":true,"capture":false})).unwrap();
    h.app.run("sketch.cancel", json!({})).unwrap();
    h.settle();
    assert!(h.app.session.pending_moves.contains_key(&occurrence));
    assert!(picks(&h)[0].is_empty());
    assert!(h.app.plugin_menu.dialog().unwrap().picks_cleared);
}

#[test]
fn closing_a_design_drops_its_paused_plugin_dialog_but_switching_keeps_it() {
    let mut h = box_and_pick_plugin();
    sketch_with_plugin_face(&mut h);
    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    h.frames(2);
    assert!(h.app.plugin_menu.dialog().unwrap().sketch_faces.is_some());
    box_in_home_view(&mut h);
    sketch_with_plugin_face(&mut h);
    assert_eq!(h.app.plugin_menu.dialogs.len(), 2);
    crate::documents::close(&mut h.app, 0, true);
    assert_eq!(h.app.plugin_menu.dialogs.len(), 1);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().session, h.app.session.uid);
    crate::documents::close(&mut h.app, 0, true);
    assert!(h.app.plugin_menu.dialogs.is_empty());
}

#[test]
fn closing_a_design_leaves_a_running_plugin_dialog_to_finish() {
    let mut h = box_and_pick_plugin();
    h.app.plugin_menu.listed[0].entries[0].input_schema = json!({"type":"object","properties":{}});
    open_entry(&mut h.app, 0, 0);
    run(&mut h.app).unwrap();
    let request = h.app.control_held.pop_front().unwrap();
    check_dispatch(&mut h.app, &request).unwrap();
    request.ticket.computing(false);

    crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
    let other = h.app.session.doc.clone();
    crate::documents::close(&mut h.app, 0, true);
    assert!(request.ticket.back(), "closing the original tab must not stop the worker");
    request.reply.send(json!({"ok":true,"result":{}})).unwrap();
    poll(&mut h.app);
    assert_eq!(h.app.session.doc, other, "the reply must not change the other design");
}

/// #29075: drawing a sketch on the selected face should not cost the plugin
/// its selection. A different body under the same name must still lose it.
#[test]
fn plugin_face_pick_waits_for_a_sketch_and_checks_the_body_before_returning() {
    for move_body in [false, true] {
        let mut h = box_and_pick_plugin();
        let before = sketch_with_plugin_face(&mut h);
        let [Sel::Face { body, .. }] = &before[0][..] else { panic!("{before:?}") };
        h.app.run("sketch.circle.center", json!({"center":[3,3],"radius":1})).unwrap();
        h.frames(2);
        h.app.run("sketch.finish", json!({})).unwrap();
        if move_body {
            h.app.run("solid.move", json!({"bodies":[body],"axis":[0,1,0],"angle":"30 deg"})).unwrap();
        }
        h.settle();
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert!(crate::scenario::handle_at("plugin_dialog:field:face").is_some());
        assert_eq!(dialog.picks_cleared, move_body);
        if move_body {
            assert!(picks(&h)[0].is_empty());
            assert!(dialog.ready(&h.app).is_err());
        } else {
            assert_eq!(picks(&h), before);
            assert_eq!(dialog.ready(&h.app).unwrap()["face"][0]["type"], "face");
        }
    }
}

#[test]
fn a_profile_field_keeps_profiles_from_several_sketches() {
    let mut h = crate::scenario::Harness::new();
    for x in [0, 40] {
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[x,0],"p1":[x + 20,20]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
    }
    h.app.run("select.clear", json!({})).unwrap();
    let mut make = entry("make", "edit", json!([]));
    make.input_schema =
        json!({"type":"object","properties":{"profiles":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["profile"]}}}});
    h.app.plugin_menu.listed = vec![listed("shapes", vec![make])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    let sketches: Vec<u64> =
        h.app.session.doc.features.iter().filter(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. })).map(|f| f.id).collect();
    assert_eq!(sketches.len(), 2);
    for sketch in &sketches {
        let session = h.app.session.scratch();
        h.app.dialog.as_mut().unwrap().pick(&session, Sel::Profile { sketch: *sketch, index: 0 });
    }
    h.frames(2);
    assert_eq!(picks(&h)[0].len(), 2, "a plugin's profile field is not limited to one sketch: {:?}", picks(&h));
}

#[test]
fn an_open_tool_keeps_the_viewport_until_it_is_done() {
    let mut h = box_and_pick_plugin();
    h.step(&json!({"start":"solid.fillet"})).unwrap();
    h.frames(2);
    open_dialog(&mut h);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Fillet { .. })), "Fillet keeps picking");
    h.step(&json!({"click":{"handle":"plugin_dialog:field:edges"}})).unwrap();
    h.frames(2);
    assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Fillet { .. })), "the click asks; it does not cancel Fillet");
    assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((h.app.tr_by_id("ui.plugin_dialog_finish_tool"), true)));
    // Fillet is done: the field picks once clicked.
    h.app.dialog = None;
    h.frames(2);
    assert_eq!(picking(&h.app), None, "nothing takes the viewport by itself");
    h.step(&json!({"click":{"handle":"plugin_dialog:field:edges"}})).unwrap();
    h.frames(2);
    assert_eq!(picking(&h.app), Some(h.app.plugin_menu.dialog().unwrap().id), "with Fillet closed the field picks");
    // Escape cancels the plugin's dialog as it does a native tool's, and the picking stops with it.
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_none());
    assert!(h.app.plugin_menu.dialogs.is_empty());
}

#[test]
fn a_files_export_dialog_offers_folder_and_zip_pickers_and_queues_file_export() {
    use std::cell::RefCell;
    use std::rc::Rc;
    for zip_target in [false, true] {
        let mut h = crate::scenario::Harness::new();
        let entry = serde_json::from_value(json!({"name":"sheets","kind":"exporter","extensions":["dxf"],"output":"files"})).unwrap();
        h.app.plugin_menu.listed = vec![listed("cabinet", vec![entry])];
        let picked = Rc::new(RefCell::new(Vec::new()));
        let folder_picked = picked.clone();
        h.app.services.pick_folder = Some(Box::new(move |_| {
            folder_picked.borrow_mut().push("folder".to_string());
            Box::pin(std::future::ready(Some("/tmp/sheets".to_string())))
        }));
        let zip_picked = picked.clone();
        h.app.services.pick_save = Some(Box::new(move |name, extensions| {
            assert!(name.ends_with(".zip"));
            assert_eq!(extensions, ["zip"]);
            zip_picked.borrow_mut().push("zip".to_string());
            Box::pin(std::future::ready(Some("/tmp/sheets.zip".to_string())))
        }));
        open_entry(&mut h.app, 0, 0);
        h.app.home.open = false;
        h.ctx = egui::Context::default();
        crate::fonts::setup_bundled_fonts(&h.ctx);
        solidcraft_theme::apply(&h.ctx);
        let mut textures = std::collections::HashMap::new();
        for _ in 0..8 {
            raster::paint(&mut h, &mut textures, vec![]);
        }
        let out = raster::paint(&mut h, &mut textures, vec![]);
        let image = raster::raster(&mut h, &textures, out);
        let card = crate::scenario::rect_of("dialog:outer").unwrap();
        let ppp = h.ctx.pixels_per_point();
        let image = image::imageops::crop_imm(
            &image,
            (card.left() * ppp).max(0.0) as u32,
            (card.top() * ppp).max(0.0) as u32,
            (card.width() * ppp) as u32,
            (card.height() * ppp) as u32,
        )
        .to_image();
        let review = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/plugin-export-files");
        std::fs::create_dir_all(&review).unwrap();
        image.save(review.join("dialog.png")).unwrap();
        assert!(crate::scenario::handle_at("dialog:ok").is_some());
        assert!(crate::scenario::handle_at("dialog:apply").is_some());
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        dialog.zip_target = zip_target;
        dialog.replace_existing = !zip_target;
        let id = dialog.id;
        run_dialog(&mut h.app, id).unwrap();
        crate::file_picker::tick(&mut h.app, &h.ctx);
        assert_eq!(*picked.borrow(), [if zip_target { "zip" } else { "folder" }]);
        let request = h.app.control_held.front().unwrap();
        assert_eq!(request.params["command"], "file.export");
        assert_eq!(request.params["params"]["format"], "cabinet.sheets");
        assert_eq!(request.params["params"]["path"], if zip_target { "/tmp/sheets.zip" } else { "/tmp/sheets" });
        // Only a folder export the user chose to replace into carries the consent.
        if zip_target {
            assert!(request.params["params"].get("overwrite").is_none());
        } else {
            assert_eq!(request.params["params"]["overwrite"], true);
        }
    }
}

#[test]
fn ungranted_command_groups_keep_run_off_and_are_named() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    let mut plugin = listed("files", vec![entry("export", "edit", json!([]))]);
    plugin.groups = ["file".to_string()].into();
    app.plugin_menu.listed = vec![plugin];
    open_entry(&mut app, 0, 0);
    let dialog = app.plugin_menu.dialog().unwrap();
    let why = dialog.ready(&app).unwrap_err();
    assert!(why.contains("file"), "{why}");
    assert!(run(&mut app).is_err() && app.control_held.is_empty(), "nothing is queued");
    app.session.plugin_state.command_groups.insert("file".into());
    assert!(app.plugin_menu.dialog().unwrap().ready(&app).is_err(), "legacy global grants do not approve this plugin");
    app.session.plugin_state.grants.entry("other".into()).or_default().command_groups.insert("file".into());
    assert!(app.plugin_menu.dialog().unwrap().ready(&app).is_err(), "another plugin's grants do not approve this plugin");
    app.session.plugin_state.grants.entry("files".into()).or_default().command_groups.insert("file".into());
    assert!(app.plugin_menu.dialog().unwrap().ready(&app).is_ok());
}

/// #43673: the floating form was only as wide as its labels need, which left a folder field's box
/// about four letters of the path.
#[test]
fn a_folder_field_keeps_room_to_read_its_path() {
    let schema = json!({"type":"object","properties":{
        "folder":{"type":"string","title":"Folder (over 1 MB)","format":"directory"}
    }});
    let mut h = crate::scenario::Harness::new();
    h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::ready(None))));
    let mut command = entry("export", "edit", json!([]));
    command.input_schema = schema;
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    open_entry(&mut h.app, 0, 0);
    h.frames(3);
    let browse = tr!(h.app, "ui.plugin_dialog_browse").to_owned();
    let button = h.widgets(&browse)[0];
    // The row's label and its box answer to the same name, on one line: Browse comes under them.
    let row = h.widgets("Folder (over 1 MB)")[0];
    assert!(button[1] > row[1] + 10.0, "Browse takes room from the box: {row:?} {button:?}");
}

/// A directory field gets Browse when the host has a folder picker, and no button otherwise.
/// The picked folder is the value sent to the plugin. A plain string field stays a text box.
/// Run refuses a folder outside the install grant, and the grant is unchanged. Paste still
/// fills either field. A font picker in the same dialog sends its full family name.
#[test]
fn a_directory_field_browses_a_folder_and_an_outside_folder_stays_ungranted() {
    let schema = json!({"type":"object","properties":{
        "folder":{"type":"string","title":"Folder","format":"directory"},
        "note":{"type":"string","title":"Note"},
        "typeface":{"type":"string","title":"Font","x-solidcraft-font":true,"default":"Liberation Sans"}
    }});
    let parsed = form(&schema).expect("drawn");
    assert!(matches!(parsed[0].0.kind, Kind::Text { directory: true, .. }), "format directory is remembered");
    assert!(matches!(parsed[1].0.kind, Kind::Text { directory: false, .. }));
    assert!(parsed[2].0.font, "the font picker is drawn alongside the folder field");

    let mut h = crate::scenario::Harness::new();
    let granted = h.dir.join("granted");
    let outside = h.dir.join("outside");
    std::fs::create_dir_all(&granted).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let mut command = entry("export", "edit", json!([]));
    command.input_schema = schema;
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    let grants = solidcraft_engine::plugin::Grants {
        folders: vec![solidcraft_engine::plugin::FileGrant { name: "work".into(), folder: granted.clone(), read: true, write: true }],
        ..Default::default()
    };
    h.app.session.plugin_state.grants.insert("files".into(), grants.clone());
    h.app.preferences.plugin_grants.insert("files".into(), grants);
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    let browse = tr!(h.app, "ui.plugin_dialog_browse").to_owned();
    assert!(h.widgets(&browse).is_empty(), "without a folder picker, Browse is not shown");
    assert!(!h.widgets("Folder").is_empty(), "the folder field stays a text box");
    let folder_text = |h: &crate::scenario::Harness| match &h
        .app
        .plugin_menu
        .dialog()
        .unwrap()
        .fields
        .as_ref()
        .unwrap()
        .iter()
        .find(|(f, _)| f.key == "folder")
        .unwrap()
        .1
    {
        Input::Text(text) => text.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(folder_text(&h), "", "the text box starts empty");

    let picked = outside.to_string_lossy().into_owned();
    let answer = picked.clone();
    h.app.services.pick_folder = Some(Box::new(move |_: &str| Box::pin(std::future::ready(Some(answer.clone())))));
    h.frames(2);
    assert_eq!(h.widgets(&browse).len(), 1, "only the directory field has Browse");
    let y = |label: &str| h.widgets(label)[0][1];
    assert!(y("Folder") < y(&browse) && y(&browse) < y("Note"), "Browse sits under the folder box, before the plain string");
    let grants = h.app.session.plugin_state.grants["files"].folders.clone();
    h.step(&json!({"widget": browse})).unwrap();
    h.frames(2);
    assert_eq!(folder_text(&h), picked, "the picked folder is the field value");
    assert!(!h.widgets(&picked).is_empty(), "the text box shows the picked folder, so paste can replace it");
    let fields = h.app.plugin_menu.dialog().unwrap().fields.clone().unwrap();
    assert_eq!(params(&fields), Ok(json!({"folder": picked, "typeface": "Liberation Sans"})), "the folder path and full family name are sent");
    let err = run(&mut h.app).unwrap_err();
    assert!(err.contains("file path has no applicable folder grant"), "{err}");
    assert!(h.app.control_held.is_empty(), "Run does not go ahead with a folder outside the grant");
    assert_eq!(h.app.session.plugin_state.grants["files"].folders, grants, "picking a folder does not widen the install grant");

    let allowed = granted.to_string_lossy().into_owned();
    {
        let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
        fields.iter_mut().find(|(field, _)| field.key == "folder").unwrap().1 = Input::Text(allowed.clone());
        fields.iter_mut().find(|(field, _)| field.key == "note").unwrap().1 = Input::Text("pasted".into());
    }
    let sent = json!({"folder": allowed, "note": "pasted", "typeface": "Liberation Sans"});
    assert_eq!(
        h.app.plugin_menu.dialog().unwrap().ready(&h.app).as_ref().unwrap(),
        &sent,
        "a pasted path inside the grant, and a pasted string, are sent"
    );
    run(&mut h.app).unwrap();
    let request = h.app.control_held.back().expect("the allowed folder is sent to the plugin");
    assert_eq!(request.params["params"]["params"], sent);
}

/// A folder a plugin may read for one run is one the person picked: with Browse, or by typing it
/// in the window. Any other path needs a folder granted before.
#[test]
fn a_plugin_reads_only_the_folder_the_person_picked() {
    let mut h = crate::scenario::Harness::new();
    let picked = h.dir.join("picked");
    let other = h.dir.join("picked2");
    std::fs::create_dir_all(&picked).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let text = picked.to_string_lossy().into_owned();
    let mut command = entry("make", "edit", json!([]));
    command.input_schema = json!({"type":"object","properties":{
        "library":{"type":"string","title":"Library","format":"directory","x-solidcraft-grant":"read"}
    }});
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.home.open = false;
    let answer = text.clone();
    h.app.services.pick_folder = Some(Box::new(move |_: &str| Box::pin(std::future::ready(Some(answer.clone())))));
    let open = |h: &mut crate::scenario::Harness| {
        h.app.plugin_menu.dialogs.clear();
        open_entry(&mut h.app, 0, 0);
        h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
        h.frames(4);
        crate::scenario::rect_of("plugin_dialog:field:library").expect("the folder field").center()
    };
    // The field's text, and the folders its run would be given.
    let folders = |h: &crate::scenario::Harness| {
        let dialog = h.app.plugin_menu.dialog().unwrap();
        let shown = dialog.fields.iter().flatten().find_map(|(_, input)| if let Input::Text(text) = input { Some(text.clone()) } else { None });
        (shown.unwrap(), dialog.folder_consent().unwrap().folders.into_iter().map(|grant| grant.folder).collect::<Vec<_>>())
    };

    let at = open(&mut h);
    h.call("ui.click", json!({"x": at.x, "y": at.y}));
    h.call("ui.text", json!({"text": text}));
    h.frames(6);
    assert_eq!(folders(&h), (text.clone(), Vec::new()), "a script typed it");
    assert!(run(&mut h.app).unwrap_err().contains("no applicable folder grant"));
    assert!(h.app.control_held.is_empty(), "nothing runs");

    let at = open(&mut h);
    for pressed in [true, false] {
        h.frame_with(crate::test_support::pointer(at, pressed));
    }
    h.frame_with(vec![egui::Event::Text(text.clone())]);
    h.frames(2);
    let (shown, given) = folders(&h);
    assert_eq!((shown, given.len()), (text.clone(), 1), "the person typed it");
    h.call("ui.text", json!({"text": "2"}));
    h.frames(4);
    assert_eq!(folders(&h), (other.to_string_lossy().into_owned(), Vec::new()), "a script made it another folder");
    assert!(run(&mut h.app).is_err());

    open(&mut h);
    let browse = tr!(h.app, "ui.plugin_dialog_browse").to_owned();
    h.step(&json!({"widget": browse})).unwrap();
    h.frames(2);
    assert_eq!(folders(&h).1.len(), 1, "the person picked it in the folder window");
}

/// Typing that a frame holds back is still scripted in the frame that gets it.
#[test]
fn input_held_for_the_next_frame_keeps_where_it_came_from() {
    let mut h = crate::scenario::Harness::new();
    h.frames(2);
    assert!(!h.app.scripted_input);
    // A click after typing waits a frame.
    h.app.synthetic.push(egui::Event::Text("a".into()));
    h.app
        .synthetic
        .extend(crate::test_support::pointer(egui::pos2(5.0, 5.0), true).into_iter().filter(|e| matches!(e, egui::Event::PointerButton { .. })));
    h.frame();
    assert!(h.app.synthetic.is_empty() && !h.app.held_click.is_empty(), "the click is held");
    assert!(h.app.scripted_input);
    h.frame();
    assert!(h.app.held_click.is_empty() && h.app.scripted_input, "the frame that gets it");
    h.frame();
    assert!(!h.app.scripted_input, "and only that long");
    h.frame_with(vec![egui::Event::Text("b".into())]);
    assert!(!h.app.scripted_input, "what the person types is theirs");
}

#[test]
fn prefilled_directory_values_keep_extras_and_require_the_install_grant() {
    let mut h = crate::scenario::Harness::new();
    let granted = h.dir.join("granted");
    let outside = h.dir.join("outside");
    std::fs::create_dir_all(&granted).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let mut command = entry("export", "edit", json!([]));
    command.input_schema = json!({"type":"object","additionalProperties":true,"properties":{
        "folder":{"type":"string","format":"directory"}
    }});
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    // Keep the injected registry when open_form ensures installed entries are listed.
    h.app.plugin_menu.loaded = true;
    let grants = h.app.session.plugin_state.grants.entry("files".into()).or_default();
    grants.folders.push(solidcraft_engine::plugin::FileGrant { name: "work".into(), folder: granted.clone(), read: true, write: true });
    open_form(&mut h.app, "files", "export", &json!({"folder":outside.to_string_lossy(),"operation_id":"saved"})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(!dialog.preview && !dialog.preview_drawn, "a stored form starts without a drawn preview");
    assert!(dialog.ready(&h.app).unwrap_err().contains("file path has no applicable folder grant"));
    let fields = h.app.plugin_menu.dialogs.last_mut().unwrap().fields.as_mut().unwrap();
    set_input(fields, "folder", Input::Text(granted.to_string_lossy().into_owned()));
    checked_prefill(&h.app);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app), Ok(json!({"folder":granted.to_string_lossy(),"operation_id":"saved"})));
    assert_eq!(h.app.session.plugin_state.grants["files"].folders.len(), 1, "opening a stored folder adds no grant");
}

#[test]
fn a_previewed_run_has_none_of_the_plugins_grants() {
    let mut session = solidcraft_engine_app::session();
    let grants = session.plugin_state.grants.entry("inserts".into()).or_default();
    grants.package_hash = Some("hash".into());
    grants.command_groups.insert("file".into());
    grants.folders.push(serde_json::from_value(json!({"name":"out","folder":"/tmp/out","read":true,"write":true})).unwrap());
    grants.input_folder = true;
    session.plugin_state.grants.entry("other".into()).or_default().command_groups.insert("doc".into());
    dry_run(&mut session, "inserts");
    let grants = &session.plugin_state.grants["inserts"];
    assert!(grants.folders.is_empty() && grants.command_groups.is_empty() && !grants.input_folder, "no files, no groups");
    assert_eq!(grants.package_hash.as_deref(), Some("hash"), "still the approved package");
    assert!(session.plugin_state.file_grants.is_empty());
    assert!(session.plugin_state.grants["other"].command_groups.contains("doc"), "other plugins keep theirs");
}

fn importer_entry(name: &str) -> solidcraft_engine::plugin::Entry {
    serde_json::from_value(json!({"name":name,"kind":"importer","extensions":["sample"],"input_schema":gear_schema()})).unwrap()
}

#[test]
fn importer_options_are_remembered_per_entry_on_run_and_survive_preferences_reload() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed =
        vec![listed("gears", vec![importer_entry("open"), importer_entry("other")]), listed("other", vec![importer_entry("open")])];
    h.app.plugin_menu.loaded = true;
    let before = h.app.session.doc.to_json();
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    assert!(!h.app.plugin_menu.dialogs[0].remember, "Remember these options starts off");
    set_input(h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap(), "teeth", Input::Integer(42));
    h.step(&json!({"click":{"handle":"plugin_dialog:remember"}})).unwrap();
    assert!(h.app.plugin_menu.dialogs[0].remember, "the checkbox has its own scenario handle");
    // Cancel and a cancelled file picker both leave memory alone.
    h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
    assert!(h.app.preferences.plugin_importer_options.is_empty());
    open_entry(&mut h.app, 0, 0);
    set_input(h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap(), "teeth", Input::Integer(42));
    h.app.plugin_menu.dialogs[0].remember = true;
    h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::ready(None))));
    run(&mut h.app).unwrap();
    h.frames(2);
    assert!(h.app.preferences.plugin_importer_options.is_empty());

    // A chosen file starts the import with the exact options on the form.
    open_entry(&mut h.app, 0, 0);
    set_input(h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap(), "teeth", Input::Integer(42));
    h.app.plugin_menu.dialogs[0].remember = true;
    let path = h.dir.join("gear.sample").to_string_lossy().into_owned();
    h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(path.clone())))));
    run(&mut h.app).unwrap();
    h.frames(2);
    assert_eq!(h.app.preferences.plugin_importer_options["gears"]["open"].values["teeth"], 42);
    assert!(h.app.preferences.plugin_importer_options["gears"]["open"].remember);
    assert_eq!(h.app.session.doc.to_json(), before, "options are user bookkeeping, outside the design");

    let mut restored = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    restored.load_prefs(&h.app.prefs());
    restored.plugin_menu.listed = h.app.plugin_menu.listed.clone();
    open_entry(&mut restored, 0, 0);
    assert!(restored.plugin_menu.dialog().unwrap().remember);
    assert_eq!(restored.plugin_menu.dialog().unwrap().ready(&restored).unwrap()["teeth"], 42);
    open_entry(&mut restored, 0, 1);
    assert!(!restored.plugin_menu.dialog().unwrap().remember, "each entry has its own checkbox");
    assert_eq!(restored.plugin_menu.dialog().unwrap().ready(&restored).unwrap()["teeth"], 20);
    open_entry(&mut restored, 1, 0);
    assert_eq!(restored.plugin_menu.dialog().unwrap().ready(&restored).unwrap()["teeth"], 20);
}

#[test]
fn running_with_the_checkbox_off_forgets_the_entry_and_leaves_the_others() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.loaded = true;
    h.app.plugin_menu.listed = vec![listed("gears", vec![importer_entry("open"), importer_entry("other")])];
    remember_options(&mut h.app, "gears", "open", &json!({"teeth":42}), true);
    remember_options(&mut h.app, "gears", "other", &json!({"teeth":30}), true);
    open_entry(&mut h.app, 0, 0);
    assert!(h.app.plugin_menu.dialog().unwrap().remember);
    h.app.plugin_menu.dialogs[0].remember = false;
    let path = h.dir.join("gear.sample").to_string_lossy().into_owned();
    h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(path.clone())))));
    run(&mut h.app).unwrap();
    h.frames(2);
    let saved = &h.app.preferences.plugin_importer_options["gears"];
    assert!(!saved.contains_key("open"), "unticked: the entry keeps nothing");
    assert_eq!(saved["other"].values["teeth"], 30);
    remember_options(&mut h.app, "gears", "other", &json!({"teeth":30}), false);
    assert!(h.app.preferences.plugin_importer_options.is_empty());
}

#[test]
fn stale_importer_values_fall_back_individually_to_the_current_schema_defaults() {
    let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
    app.plugin_menu.listed = vec![listed("gears", vec![importer_entry("open")])];
    remember_options(
        &mut app,
        "gears",
        "open",
        &json!({"module":0,"teeth":42,"pressure_angle":"removed","hub":null,"name":"too long a name","gone":true}),
        true,
    );
    app.load_prefs(&app.prefs());
    open_entry(&mut app, 0, 0);
    assert_eq!(app.plugin_menu.dialog().unwrap().ready(&app).unwrap(), json!({"module":2.0,"teeth":42,"pressure_angle":"20","hub":false}));
    app.plugin_menu.dialogs.clear();
    app.plugin_menu.listed[0].entries[0].input_schema["properties"]["teeth"]["maximum"] = json!(30);
    open_entry(&mut app, 0, 0);
    assert_eq!(app.plugin_menu.dialog().unwrap().ready(&app).unwrap()["teeth"], 20, "a tightened range invalidates old values");
}

#[test]
fn remembered_importer_choices_validate_against_the_remembered_controller() {
    let schema = json!({"type":"object","properties":{
        "mode":{"type":"boolean","default":false},
        "size":{"type":"string","default":"small","oneOf":[
            {"const":"small"},{"const":"large","x-solidcraft-when":{"field":"mode","eq":true}}]}
    }});
    let mut fields = form(&schema).unwrap();
    assert!(refresh_with_memory(&mut fields, Some(&json!({"mode":true,"size":"large"}))));
    assert_eq!(params(&fields).unwrap(), json!({"mode":true,"size":"large"}));
    let mut fields = form(&schema).unwrap();
    assert!(refresh_with_memory(&mut fields, Some(&json!({"mode":false,"size":"large"}))));
    assert_eq!(params(&fields).unwrap(), json!({"mode":false,"size":"small"}));
}

#[test]
fn restore_importer_defaults_changes_the_form_keeps_the_checkbox_and_only_a_run_changes_memory() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.loaded = true;
    h.app.plugin_menu.listed = vec![listed("gears", vec![importer_entry("open")])];
    remember_options(&mut h.app, "gears", "open", &json!({"teeth":42,"module":3,"hub":true,"pressure_angle":"25","name":"Gear","bore":4}), true);
    let memory = h.app.preferences.plugin_importer_options.clone();
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    h.step(&json!({"click":{"handle":"plugin_dialog:defaults"}})).unwrap();
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"module":2.0,"teeth":20,"pressure_angle":"20","hub":false}));
    assert!(h.app.plugin_menu.dialog().unwrap().remember, "Restore defaults keeps the checkbox as it is");
    assert_eq!(h.app.preferences.plugin_importer_options, memory);
    h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
    open_entry(&mut h.app, 0, 0);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["teeth"], 42);
    restore_defaults(&mut h.app.plugin_menu.dialogs[0]);
    let path = h.dir.join("gear.sample").to_string_lossy().into_owned();
    h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(path.clone())))));
    run(&mut h.app).unwrap();
    h.frames(2);
    assert_eq!(h.app.preferences.plugin_importer_options["gears"]["open"].values["teeth"], 20);
    assert!(h.app.preferences.plugin_importer_options["gears"]["open"].remember);
}

#[test]
fn remembering_importer_options_is_a_per_entry_checkbox_off_by_default_not_a_preferences_row() {
    let mut h = crate::scenario::Harness::new();
    let defaults = serde_json::to_value(crate::prefs::Prefs::default()).unwrap();
    assert!(defaults.get("plugin_remember_importer_options").is_none(), "the Preferences row is gone");
    assert!(crate::prefs::lenient(&json!({"plugin_remember_importer_options":true})).plugin_importer_options.is_empty());
    assert!(h.app.preferences.plugin_importer_options.is_empty(), "nothing is remembered by default");
    h.app.plugin_menu.listed = vec![listed("gears", vec![importer_entry("open")])];

    // The old stored shape, a plain option map, loads with remembering off: the dialog shows defaults.
    let old = json!({"preferences":{"plugin_importer_options":{"gears":{"open":{"teeth":42}}}}});
    let loaded = crate::prefs::lenient(&old["preferences"]);
    let memory = &loaded.plugin_importer_options["gears"]["open"];
    assert_eq!((memory.remember, &memory.values), (false, &json!({"teeth":42})));
    h.app.load_prefs(&old.to_string());
    open_entry(&mut h.app, 0, 0);
    assert!(!h.app.plugin_menu.dialog().unwrap().remember);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["teeth"], 20, "checkbox off: the entry's defaults");
    h.app.plugin_menu.dialogs.clear();
    assert!(!offer_import(&mut h.app, "gear.sample"), "checkbox off: File > Open imports directly");

    // The new shape round-trips, and it is what gets saved.
    h.app.preferences.plugin_importer_options.get_mut("gears").unwrap().get_mut("open").unwrap().remember = true;
    let saved: serde_json::Value = serde_json::from_str(&h.app.prefs()).unwrap();
    assert_eq!(saved["preferences"]["plugin_importer_options"]["gears"]["open"], json!({"remember":true,"values":{"teeth":42}}));
    let again = crate::prefs::lenient(&saved["preferences"]);
    assert_eq!(again.plugin_importer_options, h.app.preferences.plugin_importer_options);
    open_entry(&mut h.app, 0, 0);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap()["teeth"], 42);

    // A page reset keeps last-run bookkeeping.
    crate::prefs::control(&mut h.app, &json!({"open":"Plugins","button":"defaults"})).unwrap();
    assert_eq!(h.app.preferences.plugin_importer_options["gears"]["open"].values["teeth"], 42);
}

#[cfg(all(not(target_arch = "wasm32"), any(target_arch = "x86_64", target_arch = "aarch64")))]
mod native {
    use super::*;

    /// A package whose entry `make` passes its parameters to `solid.box`.
    fn package(tag: &str) -> std::path::PathBuf {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-plugin-menu-{}-{tag}", std::process::id()));
        let dir = root.join("boxes");
        std::fs::create_dir_all(&dir).unwrap();
        let (name, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let wat = include_str!("plugin_menu_fixture.wat").replace("PLUGIN_PACKAGE", name).replace("PLUGIN_VERSION", version);
        std::fs::write(dir.join("plugin.wasm"), wat::parse_str(&wat).unwrap()).unwrap();
        let schema = json!({"type":"object","required":["length","width","height"],"properties":{
            "length":{"type":"number","title":"Length","unit":"mm","exclusiveMinimum":0,"default":20},
            "width":{"type":"number","title":"Width","unit":"mm","exclusiveMinimum":0,"default":10},
            "height":{"type":"number","title":"Height","unit":"mm","exclusiveMinimum":0,"default":3}}});
        let manifest = json!({"id":"boxes","name":"Boxes","version":"0.1.0","capabilities":["commands@0.1"],"runtime":{
            "module":"plugin.wasm","entries":[{"name":"make","effect":"edit","input_schema":schema,"slots":[{"kind":"menu","name":"Box"}]}],
            "commands":["solid.box"]}});
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        root
    }

    /// Write the "sample" plugin, whose panel "jobs" lists rows that run its `make` entry, to `folder`.
    fn write_panel_plugin(folder: &std::path::Path) {
        write_panel_plugin_running(folder, "inspect.measure", json!(["commands@0.2", "ui@0.1"]), json!([]));
    }

    /// As [`write_panel_plugin`], with an entry `make` that runs `command` and answers what it replied,
    /// and with these `capabilities` and `listeners`.
    fn write_panel_plugin_running(folder: &std::path::Path, command: &str, capabilities: Value, listeners: Value) {
        std::fs::create_dir_all(folder).unwrap();
        let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":capabilities,"runtime":{
            "module":"plugin.wasm","commands":[command],"listeners":listeners,"entries":[{"name":"make","effect":"read","input_schema":{
                "type":"object","properties":{"panel":{"type":"string"},"event":{"type":"string"},"path":{"type":"string"},"row":{"type":["string","null"]},"value":{"type":["object","string","null"]}}
            }}],"limits":{"fuel":1000000,"memory_mib":2,"deadline_ms":5000},
            "ui":{"ui_version":1,"panels":[{"id":"jobs","title":"Jobs","zones":["bottom"],"layout":{"root":0,"nodes":[{"widget":{"table":{
                "bind":"/jobs","row_id":"id","columns":[{"key":"state","label":"state","unit":null}],"select":"single","on_select":"make","on_edit":"make"
            }}}]}}],"workspaces":[]}
        }});
        let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
        let source = include_str!("../../craft-plugin-wasm/src/ui_fixture.wat")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", command)
            .replace("__COMMAND_LEN__", &command.len().to_string())
            .replace("__ARGS__", "{}")
            .replace("__ARGS_LEN__", "2");
        std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(folder.join("plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
    }

    /// The plugin of [`write_panel_plugin`], whose row click also asks `craft:plugin/timer` to call
    /// `make` again in 30 s. That call is no click, so it writes "ready" where the click wrote "posted".
    fn write_timer_plugin(folder: &std::path::Path) {
        write_panel_plugin(folder);
        let mut manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(folder.join("plugin.json")).unwrap()).unwrap();
        manifest["capabilities"].as_array_mut().unwrap().push(json!("timer@0.1"));
        std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
        let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
        let mut source = include_str!("../../craft-plugin-wasm/src/ui_fixture.wat")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", "inspect.measure")
            .replace("__COMMAND_LEN__", "15")
            .replace("__ARGS__", "{}")
            .replace("__ARGS_LEN__", "2");
        let mut edit = |old: &str, new: &str, times: usize| {
            assert_eq!(source.matches(old).count(), times, "{old}");
            source = source.replace(old, new);
        };
        edit(
            "  (core module $main (;0;)\n",
            r#"  (type $timer-import (instance
    (alias outer 1 $plugin-error (type $error))
    (export "plugin-error" (type $export-error (eq $error)))
    (type $done (result (error $export-error)))
    (type $after (func (param "ms" u64) (param "entry" string) (result $done)))
    (export "after" (func (type $after)))))
  (import "craft:plugin/timer@0.2.0" (instance $timer (type $timer-import)))
  (alias export $timer "after" (func $after))
  (core module $main (;0;)
"#,
            1,
        );
        edit(
            "    (import \"ui\" \"set-data\" (func $set-data (type 0)))\n",
            "    (import \"ui\" \"set-data\" (func $set-data (type 0)))\n    (import \"timer\" \"after\" (func $after (param i64 i32 i32 i32)))\n",
            1,
        );
        edit(
            "(result i32)\n      call $box\n",
            "(result i32)\n      call $box\n      global.get $selected\n      if\n        i64.const 30000 i32.const 4040 i32.const 4 i32.const 5120 call $after\n      end\n",
            1,
        );
        // The shim and its fix-up carry one more function, with the timer's own signature.
        edit("(table (;0;) 2 2 funcref)", "(table (;0;) 3 3 funcref)", 2);
        edit(
            "    (func $shim-set-data (type 0)",
            r#"    (type $after (func (param i64 i32 i32 i32)))
    (export "2" (func $shim-after))
    (func $shim-after (type $after) (param i64 i32 i32 i32)
      local.get 0 local.get 1 local.get 2 local.get 3 i32.const 2 call_indirect (type $after))
    (func $shim-set-data (type 0)"#,
            1,
        );
        edit(
            "    (import \"\" \"$imports\" (table",
            "    (import \"\" \"2\" (func (;2;) (param i64 i32 i32 i32)))\n    (import \"\" \"$imports\" (table",
            1,
        );
        edit("(i32.const 0) func 0 1)", "(i32.const 0) func 0 1 2)", 1);
        edit(
            "  (core instance $main (;2;)",
            r#"  (alias core export $wit-component-shim-instance "2" (core func $indirect-after))
  (core instance $timer-shim (export "after" (func $indirect-after)))
  (core instance $main (;2;)"#,
            1,
        );
        edit(
            "      (with \"ui\" (instance $ui-shim))\n",
            "      (with \"ui\" (instance $ui-shim))\n      (with \"timer\" (instance $timer-shim))\n",
            1,
        );
        edit(
            "  (core instance $fixup-args (;3;)\n",
            r#"  (core func $lower-after (canon lower (func $after) (memory $memory) (realloc $realloc)))
  (core instance $fixup-args (;3;)
    (export "2" (func $lower-after))
"#,
            1,
        );
        std::fs::write(folder.join("plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
    }

    /// A real plugin sets a timer from a click in its panel, and its callback fills the panel, also
    /// when the design changes while the callback runs.
    #[test]
    fn a_plugin_timer_set_by_a_click_fills_the_panel_later() {
        use solidcraft_engine::plugin::ui::UiValue;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let folder = h.dir.join("sample");
        write_timer_plugin(&folder);
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        let inspected = h.app.run("plugin.inspect", json!({"path":folder.to_string_lossy()})).unwrap();
        h.app.preferences.plugin_grants.insert(
            "sample".into(),
            solidcraft_engine::plugin::Grants { package_hash: Some(inspected["approval"].as_str().unwrap().into()), ..Default::default() },
        );
        h.frames(1);
        let (initial, _) = h.call_queued("engine.execute", json!({"command":"sample.make","params":{"approval":inspected["approval"],"params":{}}}));
        assert_eq!(initial["ok"], true, "{initial}");
        h.frames(3);
        assert!(h.app.session.plugin_state.timers.is_empty(), "only the click sets the timer");
        let at = crate::scenario::rect_of("plugin-panel:sample:jobs:row:op1").expect("a real shared-host table row").center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(at, pressed));
        }
        settle(&mut h);
        h.frames(2);
        let state = |h: &crate::scenario::Harness| {
            let mut data = h.app.session.plugin_panels()[0].data.clone();
            // The window shows what a run wrote from its next frame on; no frame is drawn here.
            data.merge_frame();
            data.get("/jobs/0/state").cloned()
        };
        assert_eq!(state(&h), Some(UiValue::Text("posted".into())));
        let timers = &h.app.session.plugin_state.timers;
        assert_eq!(timers.len(), 1, "{timers:?}");
        assert_eq!((timers[0].entry.as_str(), timers[0].interval_ms), ("make", None));
        // Nothing else may wait for its turn when the timer comes due.
        crate::plugin_events::drain(&mut h.app).unwrap();

        // The design changes while the callback runs, so what it read is out of date.
        h.app.now += 60.0;
        crate::plugin_events::tick(&mut h.app, &h.ctx);
        assert!(h.app.session.plugin_state.timers[0].running);
        h.app.session.execute("document.metadata.set", &json!({"key":"description","value":"Edited meanwhile"})).unwrap();
        crate::plugin_events::drain(&mut h.app).unwrap();
        assert_eq!(state(&h), Some(UiValue::Text("posted".into())), "an outdated answer isn't shown");

        h.app.now += 1.0;
        crate::plugin_events::tick(&mut h.app, &h.ctx);
        crate::plugin_events::drain(&mut h.app).unwrap();
        assert!(h.app.session.plugin_state.listener_failures.is_empty(), "{:?}", h.app.session.plugin_state.listener_failures);
        assert_eq!(state(&h), Some(UiValue::Text("ready".into())), "the callback ran again and filled the panel");
        assert!(h.app.session.plugin_state.timers.is_empty(), "a one-time timer ends with its answer");
    }

    /// Another design comes to the front: it gets the installed plugins' panels at once. The Model
    /// tab no longer reads the plugins, and so no longer syncs the panels, on every frame (#21594).
    #[test]
    fn a_design_that_comes_to_the_front_gets_the_plugin_panels() {
        let mut h = crate::scenario::Harness::new();
        write_panel_plugin(&h.dir.join("sample"));
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        let mut other = solidcraft_engine_app::session();
        other.plugin_state.plugins_dir = Some(h.dir.clone());
        assert!(other.plugin_panels().is_empty());
        crate::documents::open_tab(&mut h.app, other).unwrap();
        let panels: Vec<String> = h.app.session.plugin_panels().iter().map(|p| p.plugin.clone()).collect();
        assert_eq!(panels, ["sample"]);
    }

    #[test]
    fn panel_row_click_runs_on_the_command_worker_and_refreshes_its_data() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let folder = h.dir.join("sample");
        write_panel_plugin(&folder);
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        let inspected = h.app.run("plugin.inspect", json!({"path":folder.to_string_lossy()})).unwrap();
        let (initial, _) = h.call_queued("engine.execute", json!({"command":"sample.make","params":{"approval":inspected["approval"],"params":{}}}));
        assert_eq!(initial["ok"], true, "{initial}");
        h.frames(3);
        assert_eq!(h.app.session.plugin_panels()[0].data.get("/jobs/0/state"), Some(&solidcraft_engine::plugin::ui::UiValue::Text("ready".into())));
        let at = crate::scenario::rect_of("plugin-panel:sample:jobs:row:op1").expect("a real shared-host table row").center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(at, pressed));
        }
        settle(&mut h);
        h.frames(2);
        assert_eq!(
            h.app.session.plugin_panels()[0].data.get("/jobs/0/state"),
            Some(&solidcraft_engine::plugin::ui::UiValue::Text("posted".into())),
            "clicks must reach the worker and adopt a later set-data"
        );
        assert!(h.app.session.doc.features.is_empty(), "read actions never edit the design");
        // Keep the synthetic replacement below until the queued action has been inspected.
        h.app.plugin_menu.loaded = true;
        let pinned = h.app.session.plugin_panels()[0].clone();
        crate::panel_runtime::queue_selection(
            &h.app,
            "sample".into(),
            pinned.approval.clone(),
            "make".into(),
            solidcraft_engine::plugin::ui::UiEvent {
                panel: "jobs".into(),
                event: solidcraft_engine::plugin::ui::EventKind::Select,
                path: "/jobs".into(),
                row: Some("op1".into()),
                value: None,
            },
        );
        h.app.session.plugin_state.panels.get_mut("sample").unwrap().approval = "0".repeat(64);
        h.frames(1);
        assert!(h.app.plugin_menu.panel_runs.is_empty(), "a stale click never starts a worker under a replacement package's hash");
        assert_eq!(h.app.session.plugin_panels()[0].data, pinned.data, "a discarded action leaves panel data alone");
        h.app.session.plugin_state.panels.get_mut("sample").unwrap().approval = pinned.approval;

        let id = h
            .app
            .universal_panel_frame()
            .unwrap()
            .layout
            .sections
            .iter()
            .find(|section| section.instance.0.starts_with("plugin."))
            .unwrap()
            .instance
            .clone();
        h.app
            .dispatch_panel_layout(solidcraft_engine::panels::LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![solidcraft_engine::panels::Mutation::Close { instance: id.clone() }],
            })
            .unwrap();
        h.frames(1);
        assert!(h.app.session.plugin_panels()[0].visible, "a manual close is workspace placement, not guest state");
        h.app.session.plugin_state.panels.get_mut("sample").unwrap().visibility_revision.insert("jobs".into(), 1);
        h.frames(2);
        assert!(
            h.app.universal_panel_frame().unwrap().layout.sections.iter().any(|section| section.instance == id),
            "a later show-panel(true) reopens the panel"
        );
        use solidcraft_engine::panels::{Destination, LayoutAction, Mutation, Point, SectionId, SectionLocation, Size};
        let location = SectionLocation::Floating { origin: Point { x: 420.0, y: 180.0 } };
        h.app
            .dispatch_panel_layout(LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![Mutation::Move {
                    instance: id.clone(),
                    destination: Destination::NewSection {
                        section: SectionId::new("plugin-floating").unwrap(),
                        index: 0,
                        location: location.clone(),
                        size: Size { width: 400.0, height: 240.0 },
                    },
                }],
            })
            .unwrap();
        h.frames(2);
        h.app.run_panel_command("layout.workspace.select", &json!({"workspace":"solidcraft.review"})).unwrap();
        h.frames(2);
        h.app.run_panel_command("layout.workspace.select", &json!({"workspace":"solidcraft.classic"})).unwrap();
        h.frames(2);
        assert_eq!(
            h.app.panel_runtime().unwrap().layout().layout().containing(&id).unwrap().location,
            location,
            "placement is remembered per workspace"
        );
        {
            let package = h.app.session.plugin_state.panels.get_mut("sample").unwrap();
            package.visible.insert("jobs".into(), false);
            package.visibility_revision.insert("jobs".into(), 2);
        }
        h.frames(2);
        assert!(!h.app.universal_panel_frame().unwrap().layout.sections.iter().any(|section| section.instance == id));
        h.app.run_panel_command("layout.workspace.select", &json!({"workspace":"solidcraft.review"})).unwrap();
        h.frames(2);
        assert!(
            h.app.universal_panel_frame().unwrap().layout.sections.iter().any(|section| section.instance == id),
            "a consumed hide request does not replay in another workspace"
        );
        h.app.run_panel_command("layout.workspace.select", &json!({"workspace":"solidcraft.classic"})).unwrap();
        h.frames(2);
        let saved = crate::panel_runtime::preferences_value(&h.app).unwrap();
        let mut restarted = crate::scenario::Harness::new();
        restarted.app.home.open = false;
        restarted.app.disable_panel_runtime().unwrap();
        restarted.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        crate::panel_runtime::load_preferences(&mut restarted.app, &json!({"panel_layout":saved}));
        restarted.frames(3);
        let restored = restarted.app.panel_runtime().unwrap().layout().layout().instance(&id).unwrap();
        assert!(!restored.requested_open, "an inert default declaration honours a restored closed instance");
        assert_eq!(restored.memory.location, location, "inert plugin registration precedes saved layout restoration");
        restarted.app.session.plugin_state.panels.get_mut("sample").unwrap().visibility_revision.insert("jobs".into(), 1);
        restarted.frames(2);
        assert_eq!(
            restarted.app.panel_runtime().unwrap().layout().layout().containing(&id).unwrap().location,
            location,
            "a new explicit show request reopens a restored closed instance"
        );
    }

    /// Draws `frames` frames, waiting after each for the listeners it called, and takes each answer of
    /// the "sample" plugin's `make` as it comes in: one for each time it was called.
    fn listener_answers(h: &mut crate::scenario::Harness, frames: usize) -> Vec<Value> {
        let mut answers = Vec::new();
        for _ in 0..frames {
            h.frame();
            crate::plugin_events::drain(&mut h.app).unwrap();
            answers.extend(Arc::make_mut(&mut h.app.session.plugin_state.listener_data).remove("sample.make"));
        }
        answers
    }

    /// A plugin panel that is open hears that the view was turned: once, when the view has come to
    /// rest, and what the plugin then reads is the camera as it was left. With the panel closed,
    /// turning the view starts no work and the plugin hears nothing.
    #[test]
    fn turning_the_view_reaches_an_open_plugin_panel_once_and_a_closed_one_never() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let folder = h.dir.join("sample");
        let listeners = json!([{"entry":"make","on":["view.changed"]}]);
        write_panel_plugin_running(&folder, "view.camera", json!(["commands@0.2", "ui@0.1", "view@0.1"]), listeners);
        h.use_plugins_dir(h.dir.clone());
        let inspected = h.app.run("plugin.inspect", json!({"path":folder.to_string_lossy()})).unwrap();
        // A listener runs by itself, so the user must have approved this exact package.
        h.app.preferences.plugin_grants.insert(
            "sample".into(),
            solidcraft_engine::plugin::Grants { package_hash: Some(inspected["approval"].as_str().unwrap().into()), ..Default::default() },
        );
        // The folder is read beside the window, in its own time: the frame starts that, and the panel
        // is there once it has ended.
        h.frame();
        crate::plugin_slots::wait_for_discovery(&mut h.app);
        // Frames are 1/60 s apart, so 90 are 1.5 s: longer than the first fit of the view and the
        // 0.1 s a listener waits for the view to rest.
        listener_answers(&mut h, 90);
        let panel = h.app.session.plugin_panels()[0].clone();
        let id = crate::panel_runtime::plugin_instance(&panel.plugin, &panel.panel).unwrap();
        let open = |h: &crate::scenario::Harness| {
            h.app.panel_runtime().unwrap().layout().layout().instance(&id).is_ok_and(|instance| instance.requested_open)
        };
        assert!(open(&h), "the panel opens by itself");
        assert!(h.app.cam_anim.is_none() && crate::plugin_events::idle(&h.app), "the view and the listeners are at rest");
        assert!(listener_answers(&mut h, 30).is_empty(), "a view at rest calls nobody");

        // Three turns of 0.1 rad, a frame apart: 1/60 s is less than the 0.1 s wait, so the view
        // counts as moving until after the last one.
        let mut turned = h.app.cam;
        for _ in 0..3 {
            h.app.cam.yaw += 0.1;
            turned.yaw += 0.1;
            assert!(listener_answers(&mut h, 1).is_empty(), "not while the view still turns");
        }
        // The camera a plugin reads carries the field of view the window draws with.
        turned.fov = h.app.view_fov();
        // 30 frames are 0.5 s: time for the call, and for a second one if there were any.
        let answers = listener_answers(&mut h, 30);
        assert!(h.app.session.plugin_state.listener_failures.is_empty(), "{:?}", h.app.session.plugin_state.listener_failures);
        assert_eq!(answers.len(), 1, "one call for the whole turn: {answers:?}");
        let read: solidcraft_viewport::Camera = serde_json::from_value(answers[0]["camera"].clone()).unwrap();
        assert_eq!(read, turned, "the plugin reads the camera as the turn left it");

        h.app
            .dispatch_panel_layout(solidcraft_engine::panels::LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![solidcraft_engine::panels::Mutation::Close { instance: id.clone() }],
            })
            .unwrap();
        listener_answers(&mut h, 30);
        assert!(!open(&h), "the panel is closed");
        assert!(crate::plugin_events::idle(&h.app), "nothing is left to tell from before");
        // The first look sees the turn, the second comes after the 0.1 s wait and lets it go.
        let mut started = 0;
        h.app.cam.yaw += 0.1;
        for wait in [0.0, 0.11] {
            assert_eq!(crate::plugin_events::idle(&h.app), wait == 0.0, "the turn is noticed, and waits");
            h.app.now += wait;
            crate::plugin_events::tick_with_spawner_for_test(&mut h.app, &h.ctx, |_, _| {
                started += 1;
                None
            });
        }
        assert_eq!(started, 0, "no worker for a closed panel");
        assert!(crate::plugin_events::idle(&h.app), "and the turn is not kept for later");
        // The same over the window's own frames.
        h.app.cam.yaw += 0.1;
        assert!(listener_answers(&mut h, 30).is_empty(), "a closed panel hears nothing");
    }

    fn settle(h: &mut crate::scenario::Harness) {
        for _ in 0..500 {
            h.frames(1);
            if h.app.plugin_menu.dialog().is_none_or(|d| d.running.is_none()) && h.app.plugin_menu.panel_runs.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the run did not finish");
    }

    /// #22032: a form a docked panel's action asks for with `forms.open` opens once the run has
    /// succeeded, as a Plugins-menu entry's does, against the design the action ran on. A reply
    /// that comes while another design is in front waits for its own design.
    /// A quick run of a panel shows no row and no chip, waiting or running (#33497); one under way
    /// for half a second does, and so does another client's command from the start.
    #[test]
    fn a_panel_run_shows_as_an_operation_after_half_a_second() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let folder = h.dir.join("sample");
        write_panel_plugin(&folder);
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        let inspected = h.app.run("plugin.inspect", json!({"path":folder.to_string_lossy()})).unwrap();
        h.frames(3);
        let keys = |h: &crate::scenario::Harness| crate::operations::current(&h.app).into_iter().map(|r| r.key).collect::<Vec<_>>();
        // The runs' times are set, not waited for: a slow machine changes nothing.
        let asked = |h: &mut crate::scenario::Harness, at: web_time::Instant| {
            for run in &mut h.app.plugin_menu.panel_runs {
                run.asked = at;
            }
        };
        let recent = |h: &mut crate::scenario::Harness| asked(h, web_time::Instant::now() + std::time::Duration::from_secs(600));
        let age = |h: &mut crate::scenario::Harness| asked(h, web_time::Instant::now().checked_sub(PANEL_RUN_SHOWN_AFTER).unwrap());
        run_panel(&mut h.app, "sample.make".into(), json!({"approval":inspected["approval"],"params":{}})).unwrap();
        recent(&mut h);
        let (other, _reply) = solidcraft_control::ControlRequest::new("engine.execute", json!({"command":"solid.box","params":{}}));
        let others = format!("agent:held:{}", other.serial);
        let panels = format!("agent:held:{}", h.app.plugin_menu.panel_runs[0].serial);
        h.app.control_held.push_back(other);
        assert_eq!(keys(&h), std::slice::from_ref(&others), "only the other client's command shows while both wait");
        age(&mut h);
        assert_eq!(keys(&h), [panels, others], "a panel's run that waited long shows");
        h.app.control_held.pop_back();

        recent(&mut h);
        h.frames(1);
        assert!(h.app.agent_computing().is_some(), "the run is on its worker");
        assert!(keys(&h).is_empty(), "a quick run shows no row");
        assert!(crate::scenario::rect_of("agent:chip").is_none(), "nor the chip that stands in for one");
        age(&mut h);
        assert_eq!(keys(&h), ["agent"], "a long one does");
        settle(&mut h);
        assert!(h.app.plugin_menu.panel_runs.is_empty() && keys(&h).is_empty());
    }

    #[test]
    fn a_form_a_panel_action_asks_for_opens_after_the_run() {
        let root = package("panel-form");
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let asks = json!({"ok":true,"result":{"forms":[{"plugin":"boxes","entry":"make","params":{"length":7}}],"result":{}}});
        let opened = |h: &crate::scenario::Harness| h.app.plugin_menu.dialogs.iter().find(|d| d.entry == "make").map(|d| d.form_guard.clone());
        // The action is dispatched on this design: its reply opens the form.
        run_panel(&mut h.app, "sample.make".into(), json!({})).unwrap();
        let request = h.app.control_held.pop_back().unwrap();
        check_dispatch(&mut h.app, &request).unwrap();
        request.reply.send(asks.clone()).unwrap();
        poll(&mut h.app);
        let guard = opened(&h).expect("the requested form opens").expect("against the action's design");
        assert_eq!(guard.document_id, h.app.session.document_id);
        checked_prefill(&h.app);
        let dialog = h.app.plugin_menu.dialogs.iter().find(|d| d.entry == "make").unwrap();
        assert_eq!(dialog.ready(&h.app).unwrap(), json!({"length":7.0,"width":10.0,"height":3.0}));
        assert!(h.app.plugin_menu.panel_runs.is_empty());
        h.app.plugin_menu.dialogs.clear();
        // Another design comes to the front before the reply: the form waits for its own design.
        let first = h.app.docs.current_tab();
        run_panel(&mut h.app, "sample.make".into(), json!({})).unwrap();
        let request = h.app.control_held.pop_back().unwrap();
        check_dispatch(&mut h.app, &request).unwrap();
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        request.reply.send(asks).unwrap();
        poll(&mut h.app);
        assert!(opened(&h).is_none(), "not over another design");
        assert_eq!(h.app.plugin_menu.panel_runs.len(), 1, "held for its own design");
        assert!(crate::documents::select_tab(&mut h.app, first));
        poll(&mut h.app);
        assert!(opened(&h).is_some(), "opens when its design is back in front");
        assert!(h.app.plugin_menu.panel_runs.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_panel_press_waits_for_the_finishing_feature_and_applies_once() {
        panel_press_after_feature_in_view(false, false);
    }

    #[test]
    fn a_panel_press_waits_for_the_finishing_feature_on_home_and_applies_once() {
        panel_press_after_feature_in_view(true, false);
    }

    #[test]
    fn a_panel_press_waits_for_the_finishing_feature_in_clean_view_and_applies_once() {
        panel_press_after_feature_in_view(false, true);
    }

    fn panel_press_after_feature_in_view(home: bool, clean: bool) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let root = package("panel-after-feature");
        h.app.session.plugin_state.plugins_dir = Some(root.clone());
        let inspected = h.app.run("plugin.inspect", json!({"path":root.join("boxes")})).unwrap();
        h.app.start("solid.box");
        h.frames(2);
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let prepared = h.app.session.scratch().compute_commands(&commands, None).unwrap();
        let (finish, done) = std::sync::mpsc::channel();
        h.app.applying = Some(crate::dialogs::Applying {
            done,
            ready: None,
            seen: true,
            started: crate::now_ms(),
            cmds: commands,
            progress: Default::default(),
            quality: Default::default(),
        });
        run_panel(&mut h.app, "boxes.make".into(), json!({"approval":inspected["approval"],"params":{"length":2,"width":3,"height":4}})).unwrap();
        h.frames(1);
        assert_eq!(h.app.control_held.len(), 1, "the press waits before taking its source snapshot");
        assert!(h.app.plugin_menu.panel_runs[0].source_guard.is_none());
        h.app.home.open = home;
        if clean {
            h.app.run("tab.window.clean", json!({"on":true})).unwrap();
            assert!(crate::view_windows::is_clean(&h.app));
        }
        // A hidden dialog still holds the press until the feature commits.
        h.frames(1);
        assert_eq!(h.app.control_held.len(), 1);
        assert!(h.app.plugin_menu.panel_runs[0].source_guard.is_none());
        finish.send(Ok(prepared)).unwrap();
        h.frames(1);
        assert!(h.app.applying.is_none(), "the hidden apply is adopted before the next control drain");
        assert_eq!(h.app.session.doc.features.len(), 1, "only the committed feature exists before the panel starts");
        assert!(h.app.plugin_menu.panel_runs[0].source_guard.is_none());
        assert_eq!(h.app.home.open, home, "adopting the feature preserves Home");
        assert_eq!(crate::view_windows::is_clean(&h.app), clean, "adopting the feature preserves the clean view");
        settle(&mut h);
        h.frames(3);
        assert!(h.app.applying.is_none() && h.app.dialog.is_none());
        assert!(h.app.control_held.is_empty());
        assert_eq!(h.app.home.open, home);
        assert_eq!(crate::view_windows::is_clean(&h.app), clean);
        assert_eq!(h.app.session.doc.features.len(), 2, "both the finishing feature and exactly one panel edit apply");
    }

    /// What a docked panel's event sends to [`run_panel`].
    fn panel_call(event: &str, path: &str, value: Value) -> Value {
        let event = json!({"panel": "setup", "event": event, "path": path, "row": null, "value": value});
        json!({"approval": "reviewed", "params": event, "ui_event": event})
    }

    /// The waiting panel runs in the order they run: the event's path and its value.
    fn waiting_panel_calls(h: &crate::scenario::Harness) -> Vec<(String, Value)> {
        let event = |r: &solidcraft_control::ControlRequest| r.params["params"]["params"].clone();
        h.app.control_held.iter().map(|r| (event(r)["path"].as_str().unwrap().to_owned(), event(r)["value"].clone())).collect()
    }

    /// #33497: while a change of a panel's field waits its turn, a newer change of that field
    /// replaces it, so quick changes run the plugin once, for the latest value, and never fill
    /// the queue.
    #[test]
    fn quick_changes_of_a_panel_field_wait_as_one_run_for_the_latest_value() {
        let mut h = crate::scenario::Harness::new();
        for step in 0..40 {
            run_panel(&mut h.app, "sample.set".into(), panel_call("change", "/depth", json!(step))).expect("the queue never fills");
        }
        assert_eq!(waiting_panel_calls(&h), [("/depth".to_owned(), json!(39))]);
        assert_eq!((h.app.plugin_menu.panel_runs.len(), h.app.plugin_menu.pending.len()), (1, 1));
        let request = h.app.control_held.front().unwrap();
        assert_eq!(request.params["params"]["ui_event"], request.params["params"]["params"], "the run and its event agree");
        // Once the run has left the queue, the next change waits as a run of its own.
        let started = h.app.control_held.pop_front().unwrap();
        run_panel(&mut h.app, "sample.set".into(), panel_call("change", "/depth", json!(40))).unwrap();
        assert_eq!(started.params["params"]["params"]["value"], json!(39));
        assert_eq!(waiting_panel_calls(&h), [("/depth".to_owned(), json!(40))]);
        assert_eq!(h.app.plugin_menu.panel_runs.len(), 2);
    }

    /// #33497: only a change waiting last in the queue is replaced, by a change of the same
    /// field: presses, other fields, other panels, other entries, other approvals and anything
    /// queued in between keep their runs and their order.
    #[test]
    fn a_panel_change_replaces_no_other_waiting_run() {
        let mut h = crate::scenario::Harness::new();
        let send = |h: &mut crate::scenario::Harness, command: &str, params: Value| run_panel(&mut h.app, command.into(), params).unwrap();
        let depth = |value: i32| panel_call("change", "/depth", json!(value));
        send(&mut h, "sample.set", depth(1));
        send(&mut h, "sample.go", panel_call("press", "go", Value::Null));
        send(&mut h, "sample.go", panel_call("press", "go", Value::Null));
        send(&mut h, "sample.set", depth(2));
        send(&mut h, "sample.set", panel_call("change", "/width", json!(3)));
        send(&mut h, "sample.set", depth(4));
        let expected =
            [("/depth", json!(1)), ("go", Value::Null), ("go", Value::Null), ("/depth", json!(2)), ("/width", json!(3)), ("/depth", json!(4))];
        assert_eq!(waiting_panel_calls(&h), expected.map(|(path, value)| (path.to_owned(), value)));
        let mut other_panel = depth(5);
        other_panel["params"]["panel"] = json!("tools");
        other_panel["ui_event"]["panel"] = json!("tools");
        send(&mut h, "sample.set", other_panel);
        send(&mut h, "sample.other", depth(6));
        let mut other_approval = depth(7);
        other_approval["approval"] = json!("updated");
        send(&mut h, "sample.other", other_approval.clone());
        assert_eq!(h.app.control_held.len(), 9);
        // A request of someone else's came in between.
        let (request, _reply) = solidcraft_control::ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {}}));
        h.app.control_held.push_back(request);
        send(&mut h, "sample.other", other_approval.clone());
        assert_eq!(h.app.control_held.len(), 11);
        // A cancelled run is answered as cancelled: it takes no new value.
        h.app.control_held.back().unwrap().ticket.cancel();
        send(&mut h, "sample.other", other_approval.clone());
        assert_eq!(h.app.control_held.len(), 12);
        // Another design's change is a run of its own.
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        send(&mut h, "sample.other", other_approval);
        assert_eq!(h.app.control_held.len(), 13);
    }

    /// #29069: a plugin panel action whose entry returns `invalid-input` (such as clicking an
    /// action with no row picked) shows the refusal's reason as a plain status toast without the
    /// error styling or Report… action, whereas a real plugin failure (such as a trap) keeps the
    /// error toast and Report… prompt.
    #[test]
    fn panel_button_invalid_input_shows_plain_toast_without_report_action() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let folder = h.dir.join("sample");
        std::fs::create_dir_all(&folder).unwrap();
        let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
        let invalid_input_return = "      i32.const 0 i32.const 1 i32.store8\n      i32.const 4 i32.const 4 i32.store8\n      i32.const 8 i32.const 4200 i32.store\n      i32.const 12 i32.const 3 i32.store\n      i32.const 16 i32.const 4216 i32.store\n      i32.const 20 i32.const 16 i32.store\n      i32.const 0\n      return";
        let trap_return = "      i32.const 0 i32.const 1 i32.store8\n      i32.const 4 i32.const 5 i32.store8\n      i32.const 8 i32.const 4248 i32.store\n      i32.const 12 i32.const 4 i32.store\n      i32.const 0\n      return";
        let source = include_str!("../../craft-plugin-wasm/src/ui_fixture.wat")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", "inspect.measure")
            .replace("__COMMAND_LEN__", "15")
            .replace("__ARGS__", "{}")
            .replace("__ARGS_LEN__", "2")
            .replace(
                "    (func $execute (;3;) (type 1) (param i32 i32 i32 i32) (result i32)\n      call $box",
                &format!(
                    "    (func $execute (;3;) (type 1) (param i32 i32 i32 i32) (result i32)\n      local.get 0 i32.load8_u i32.const 101 i32.eq\n      if\n{invalid_input_return}\n      end\n      local.get 0 i32.load8_u i32.const 99 i32.eq\n      if\n{trap_return}\n      end\n      global.get $selected\n      if\n{invalid_input_return}\n      end\n      call $box"
                ),
            )
            .replacen(
                "    (@producers",
                "    (data (i32.const 4200) \"row\")\n    (data (i32.const 4216) \"pick a row first\")\n    (data (i32.const 4248) \"boom\")\n    (@producers",
                1,
            );
        std::fs::write(folder.join("plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let event_schema = json!({"type":"object","properties":{"panel":{"type":"string"},"event":{"type":"string"},"path":{"type":"string"},"row":{"type":["string","null"]},"value":{"type":["object","string","null"]}}});
        let manifest = json!({
            "id": "sample",
            "name": "Sample",
            "version": "1",
            "capabilities": ["commands@0.2", "ui@0.1"],
            "runtime": {
                "module": "plugin.wasm",
                "commands": ["inspect.measure"],
                "entries": [
                    {"name": "make", "effect": "read", "input_schema": event_schema},
                    {"name": "edit", "effect": "read", "input_schema": event_schema},
                    {"name": "crash", "effect": "read", "input_schema": event_schema}
                ],
                "limits": {"fuel": 1_000_000, "memory_mib": 2, "deadline_ms": 5000},
                "ui": {
                    "ui_version": 1,
                    "panels": [{
                        "id": "jobs",
                        "title": "Jobs",
                        "zones": ["bottom"],
                        "layout": {
                            "root": 0,
                            "nodes": [{
                                "widget": {
                                    "table": {
                                        "bind": "/jobs",
                                        "row_id": "id",
                                        "columns": [{"key": "state", "label": "state", "unit": null}],
                                        "select": "single",
                                        "on_select": "make",
                                        "on_edit": "make"
                                    }
                                }
                            }]
                        }
                    }],
                    "workspaces": []
                }
            }
        });
        std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        h.app.services.tickets_http = Some(Arc::new(|_, _| {}));
        let inspected = h.app.run("plugin.inspect", json!({"path": folder.to_string_lossy()})).unwrap();
        assert!(crate::issue_report::toast_offers_report(&h.app), "precondition: error toasts offer Report… here");

        // The structured control-channel reply carries the invalid-input refusal details.
        let (reply, _) =
            h.call_queued("engine.execute", json!({"command": "sample.edit", "params": {"approval": inspected["approval"], "params": {}}}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert_eq!(
            reply["plugin_error"],
            json!({"kind": "invalid_input", "plugin": "Sample", "field": "row", "reason": "pick a row first"}),
            "{reply}"
        );

        fn has_text(shapes: &[egui::epaint::ClippedShape], needle: &str) -> bool {
            fn in_shape(shape: &egui::Shape, needle: &str) -> bool {
                match shape {
                    egui::Shape::Text(text) => text.galley.job.text == needle,
                    egui::Shape::Vec(list) => list.iter().any(|item| in_shape(item, needle)),
                    _ => false,
                }
            }
            shapes.iter().any(|clipped| in_shape(&clipped.shape, needle))
        }

        // Populate the docked panel table, then trigger its action so the guest returns
        // invalid-input("row", "pick a row first"): shown as a plain toast with no Report… button.
        let (initial, _) =
            h.call_queued("engine.execute", json!({"command": "sample.make", "params": {"approval": inspected["approval"], "params": {}}}));
        assert_eq!(initial["ok"], true, "{initial}");
        h.app.status = None;
        h.frames(3);
        let row = crate::scenario::rect_of("plugin-panel:sample:jobs:row:op1").expect("docked panel row").center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(row, pressed));
        }
        settle(&mut h);
        let (msg, _, is_error) = h.app.status.clone().expect("plain status toast for invalid-input");
        assert_eq!(msg, "pick a row first");
        assert!(!is_error, "invalid-input refusal must not be treated as an error toast");
        h.frame();
        assert!(has_text(&h.shapes, "pick a row first"), "the refusal reason is visible in the toast");
        assert!(!has_text(&h.shapes, tr!("report.report_action")), "plain refusal toast must not offer Report…");
        assert!(h.app.issue_report.draft.is_none());

        // A real plugin trap from a panel action still raises an error toast offering Report….
        h.app.status = None;
        run_panel(&mut h.app, "sample.crash".into(), json!({"approval": inspected["approval"], "params": {}})).unwrap();
        settle(&mut h);
        let (msg, _, is_error) = h.app.status.clone().expect("error toast for plugin trap");
        assert!(is_error, "plugin trap must remain an error toast: {msg}");
        assert!(msg.contains("boom"), "trap reason stays visible: {msg}");
        h.frame();
        assert!(has_text(&h.shapes, tr!("report.report_action")), "real plugin trap error toast still offers Report…");

        // #30451: the plugin's own panel shows the failed run in a banner at its top, with Copy and
        // a close (×), after the toast is gone; closing hides it, and a successful run forgets it.
        h.app.status = None;
        let failure = h.app.session.plugin_state.run_failures.get("sample").cloned().expect("the failed run is kept");
        assert_eq!(failure.entry, "crash");
        assert!(failure.message.contains("boom"), "{}", failure.message);
        let banner = tr!("ui.plugin_run_failed", entry = "crash", error = &failure.message);
        h.frames(2);
        assert!(has_text(&h.shapes, &banner), "the panel shows the failure: {banner}");
        assert!(crate::scenario::rect_of("plugin-run-failed:sample:jobs:copy").is_some(), "the banner offers Copy");
        let close = crate::scenario::rect_of("plugin-run-failed:sample:jobs:close").expect("the banner has a close").center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(close, pressed));
        }
        // A later failure kept after the closed banner was drawn, before the next frame's sync,
        // stays shown: closing names the failure the banner showed, not only the plugin.
        h.app.session.plugin_state.run_failures.record("sample", "crash", "a later trap");
        let later = tr!("ui.plugin_run_failed", entry = "crash", error = "a later trap");
        h.frames(2);
        assert!(!has_text(&h.shapes, &banner), "the closed failure is gone");
        assert!(has_text(&h.shapes, &later), "the later failure shows: {later}");
        let close = crate::scenario::rect_of("plugin-run-failed:sample:jobs:close").expect("the later banner has a close").center();
        for pressed in [true, false] {
            h.frame_with(crate::test_support::pointer(close, pressed));
        }
        h.frames(2);
        assert!(!has_text(&h.shapes, &later), "a closed banner stays closed");
        assert!(h.app.session.plugin_state.run_failures.get("sample").is_some_and(|f| f.dismissed), "the plugin can still read it");
        let (again, _) =
            h.call_queued("engine.execute", json!({"command": "sample.make", "params": {"approval": inspected["approval"], "params": {}}}));
        assert_eq!(again["ok"], true, "{again}");
        assert!(h.app.session.plugin_state.run_failures.get("sample").is_none(), "a successful run forgets the failure");

        // Unit checks on panel_refusal_reason: unsupported is a plain refusal, blank reasons fall
        // back to error text, and host-internal package/wire fields stay real errors.
        assert_eq!(
            panel_refusal_reason(&json!({"ok": false, "error": "Sample: nope", "plugin_error": {"kind": "unsupported", "reason": "not planar"}}))
                .as_deref(),
            Some("not planar")
        );
        assert_eq!(
            panel_refusal_reason(
                &json!({"ok": false, "error": "Sample: missing row", "plugin_error": {"kind": "invalid_input", "field": "row", "reason": "  "}})
            )
            .as_deref(),
            Some("Sample: missing row")
        );
        for internal in [
            "component",
            "stack_bytes",
            "approval",
            "result",
            "ui",
            "ui.panel",
            "ui.path",
            "ui.data",
            "ui.event",
            "ui.event.value",
            "ui_event",
            "user-storage.value",
            "form",
            "progress",
        ] {
            assert_eq!(
                panel_refusal_reason(
                    &json!({"ok": false, "error": "bad", "plugin_error": {"kind": "invalid_input", "field": internal, "reason": "broken"}})
                ),
                None,
                "internal field `{internal}` must stay a real error"
            );
        }
    }

    #[test]
    fn interactive_guest_import_opens_the_same_prefilled_form_after_success() {
        let root = package("guest-form");
        let dir = root.join("boxes");
        let (name, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let original = include_str!("plugin_menu_fixture.wat").replace("PLUGIN_PACKAGE", name).replace("PLUGIN_VERSION", version);
        let source = original.replace("/commands@","/forms@").replace("\"run\"","\"open\"").replace("(param \"command\" string)","(param \"entry\" string)").replace("(param \"args\" 1)","(param \"params\" 1)")
            .replace("(result 1 (error 3))","(result (error 3))")
            .replace("i32.const 9","i32.const 4").replace("solid.box","edit")
            .replace("      call $run\n      i32.const 0", "      call $run\n      i32.const 0 i32.const 0 i32.store\n      i32.const 4 i32.const 2048 i32.store\n      i32.const 8 i32.const 2 i32.store\n      i32.const 0")
            .replacen("    (@producers", "    (data (i32.const 2048) \"{}\")\n    (@producers", 1);
        std::fs::write(dir.join("plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let mut m: Value = serde_json::from_slice(&std::fs::read(dir.join("plugin.json")).unwrap()).unwrap();
        let mut edit = m["runtime"]["entries"][0].clone();
        edit["name"] = json!("edit");
        let mut choose = edit.clone();
        choose["name"] = json!("choose");
        choose["effect"] = json!("read");
        m["capabilities"] = json!(["commands@0.2", "forms@0.1"]);
        m["runtime"]["entries"] = json!([choose, edit]);
        m["runtime"]["commands"] = json!([]);
        std::fs::write(dir.join("plugin.json"), m.to_string()).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let plugin = h.app.plugin_menu.listed[0].clone();
        let mut preview = h.app.session.scratch();
        dry_run(&mut preview, "boxes");
        let preview_reply =
            preview.execute("plugin.run", &json!({"path":plugin.path,"approval":plugin.approval,"entry":"choose","params":{}})).unwrap();
        assert_eq!(preview_reply["forms"].as_array().unwrap().len(), 1);
        assert!(h.app.plugin_menu.dialogs.is_empty(), "preview requests stay in the discarded scratch reply");
        assert_eq!(h.app.session.doc, preview.doc, "this preview commits nothing");
        let refused =
            h.app.session.execute("plugin.run", &json!({"path":plugin.path,"approval":plugin.approval,"entry":"choose","params":{}})).unwrap_err();
        assert!(matches!(refused.host_error(), Some(solidcraft_engine::plugin::HostError::InteractiveRequired { .. })), "{refused}");
        let before = h.app.session.doc.clone();
        open_entry(&mut h.app, 0, 0);
        run(&mut h.app).unwrap();
        settle(&mut h);
        checked_prefill(&h.app);
        let opened = h.app.plugin_menu.dialogs.iter().find(|d| d.entry == "edit").expect("guest form request opens after the read finishes");
        assert!(opened.form_guard.is_some());
        assert_eq!(opened.ready(&h.app).unwrap(), json!({"length":20.0,"width":10.0,"height":3.0}));
        assert_eq!(h.app.session.doc, before);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn prefilled_form_apply_revalidates_changes_and_cancel_keeps_design_equal() {
        let root = package("prefill-apply");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let values = json!({"length":30,"width":10,"height":3});
        open_form(&mut h.app, "boxes", "make", &values).unwrap();
        h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
        h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
        checked_prefill(&h.app);
        let newer = h.app.session.doc.clone();
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert_eq!(h.app.session.doc, newer, "stale Apply does not run");
        assert!(h.app.plugin_menu.dialog().unwrap().changed);
        let checked_revision = h.app.plugin_menu.dialog().unwrap().form_guard.as_ref().unwrap().revision;
        assert_eq!(checked_revision, h.app.session.design_revision(), "validation and the live design share one revision");
        let undo = h.app.session.undo.len();
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert!(h.app.plugin_menu.dialog().is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let after = h.app.session.doc.clone();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, newer);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, after);
        open_form(&mut h.app, "boxes", "make", &values).unwrap();
        h.app.plugin_menu.dialogs.last_mut().unwrap().preview = false;
        h.frames(3);
        let at = crate::scenario::handle_at("plugin_dialog:cancel").unwrap();
        h.step(&json!({"click":[at.x,at.y]})).unwrap();
        assert_eq!(h.app.session.doc, after, "Cancel leaves the design equal");
        let _ = std::fs::remove_dir_all(root);
    }

    /// #35773: a prefilled form runs on its first Apply when the design is as it was when the form
    /// opened, after an undo too.
    #[test]
    fn prefilled_form_runs_on_the_first_apply_with_and_without_an_undo_before_it() {
        for undone in [false, true] {
            let root = package(if undone { "prefill-undone" } else { "prefill-first" });
            let mut h = crate::scenario::Harness::new();
            h.app.plugin_menu.listed = list(&h.app, Some(&root));
            h.app.plugin_menu.loaded = true;
            h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
            if undone {
                h.app.run("edit.undo", json!({})).unwrap();
            }
            let undo = h.app.session.undo.len();
            open_form(&mut h.app, "boxes", "make", &json!({"length":30,"width":10,"height":3})).unwrap();
            h.frames(3);
            checked_prefill(&h.app);
            assert!(!h.app.plugin_menu.dialog().unwrap().changed, "undone {undone}: nothing changed yet");
            run(&mut h.app).unwrap();
            settle(&mut h);
            assert!(h.app.plugin_menu.dialog().is_none(), "undone {undone}: the first Apply runs the entry");
            assert_eq!(h.app.session.undo.len(), undo + 1, "undone {undone}");
            let _ = std::fs::remove_dir_all(root);
        }
    }

    /// #37179: a form an entry asks for after it changed the design opens against the design that
    /// entry left, so nothing has changed yet and the first Apply runs it. The entry runs from its
    /// dialog or from a docked panel.
    #[test]
    fn a_form_asked_for_by_an_entry_that_edits_runs_on_the_first_apply() {
        let root = package("form-after-edit");
        let dir = root.join("boxes");
        let (name, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let source = include_str!("plugin_menu_form_fixture.wat").replace("PLUGIN_PACKAGE", name).replace("PLUGIN_VERSION", version);
        std::fs::write(dir.join("plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(dir.join("plugin.json")).unwrap()).unwrap();
        let mut adjust = manifest["runtime"]["entries"][0].clone();
        adjust["name"] = json!("adjust");
        manifest["runtime"]["entries"].as_array_mut().unwrap().push(adjust);
        manifest["capabilities"] = json!(["commands@0.2", "forms@0.1"]);
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        for panel in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.plugin_menu.listed = list(&h.app, Some(&root));
            h.app.plugin_menu.loaded = true;
            let undo = h.app.session.undo.len();
            if panel {
                let plugin = &h.app.plugin_menu.listed[0];
                let params = json!({"path":plugin.path,"approval":plugin.approval,"entry":"make","params":{"length":20,"width":10,"height":3}});
                run_panel(&mut h.app, "plugin.run".into(), params).unwrap();
            } else {
                open_entry(&mut h.app, 0, 0);
                run(&mut h.app).unwrap();
            }
            settle(&mut h);
            assert_eq!(h.app.session.undo.len(), undo + 1, "panel {panel}: the entry's own edit is in");
            h.frames(3);
            checked_prefill(&h.app);
            let form = h.app.plugin_menu.dialog().expect("the requested form opens");
            assert_eq!(form.entry, "adjust", "panel {panel}");
            assert!(!form.changed, "panel {panel}: nothing changed since the entry's own edit");
            run(&mut h.app).unwrap();
            settle(&mut h);
            assert!(h.app.plugin_menu.dialog().is_none(), "panel {panel}: the first Apply runs the entry");
            assert_eq!(h.app.session.undo.len(), undo + 2, "panel {panel}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// #37179: a requested form still asks for a review when the design changed after its run's
    /// result went in, or before it. A panel action's run follows the same rule.
    #[test]
    fn a_form_asked_for_by_a_run_that_edits_reports_only_other_changes() {
        let root = package("form-other-edits");
        let edit = |h: &mut crate::scenario::Harness| {
            h.app.run("solid.box", json!({"length":1,"width":1,"height":1})).unwrap();
        };
        for (edited_before, edited_after) in [(false, false), (true, false), (false, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.plugin_menu.listed = list(&h.app, Some(&root));
            h.app.plugin_menu.loaded = true;
            run_panel(&mut h.app, "sample.make".into(), json!({})).unwrap();
            let request = h.app.control_held.pop_back().unwrap();
            check_dispatch(&mut h.app, &request).unwrap();
            if edited_before {
                edit(&mut h);
            }
            let before = h.app.session.design_revision();
            // The run's own edit.
            edit(&mut h);
            run_landed(&mut h.app, request.serial, before);
            if edited_after {
                edit(&mut h);
            }
            request.reply.send(json!({"ok":true,"result":{"forms":[{"plugin":"boxes","entry":"make","params":{"length":7}}],"result":{}}})).unwrap();
            poll(&mut h.app);
            let form = h.app.plugin_menu.dialog().expect("the requested form opens");
            assert_eq!(form.changed, edited_before || edited_after, "edited before {edited_before}, after {edited_after}");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn running_the_dialog_matches_plugin_run_with_the_same_params_as_one_undo_step() {
        let root = package("same");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        assert_eq!(h.app.plugin_menu.listed.len(), 1);
        let plugin = h.app.plugin_menu.listed[0].clone();
        // The same parameters through plugin.run, on a copy of the same design.
        let mut reference = h.app.session.scratch();
        let inspected = reference.execute("plugin.inspect", &json!({"path":plugin.path})).unwrap();
        assert_eq!(inspected["approval"], plugin.approval, "the menu's hash is the reviewed package hash");
        let params = json!({"length":30.0,"width":10.0,"height":3.0});
        reference.execute("plugin.run", &json!({"path":plugin.path,"approval":plugin.approval,"entry":"make","params":params})).unwrap();

        open_entry(&mut h.app, 0, 0);
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        assert_eq!(dialog.label, "Box");
        let fields = dialog.fields.as_mut().unwrap();
        fields.iter_mut().find(|(f, _)| f.key == "length").unwrap().1 = Input::Number(30.0);
        assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app), Ok(params));
        let undo = h.app.session.undo.len();
        let before = h.app.session.doc.clone();
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert!(h.app.plugin_menu.dialogs.is_empty(), "an edit closes the dialog");
        assert_eq!(h.app.session.doc.as_ref(), reference.doc.as_ref(), "same document as plugin.run");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.as_ref(), before.as_ref(), "undo takes back the whole run");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_run_is_for_the_design_its_dialog_opened_on() {
        let root = package("tabs");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        open_entry(&mut h.app, 0, 0);
        let first = h.app.session.uid;
        // Another tab, then Run: refused at once, nothing queued.
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert_ne!(h.app.session.uid, first);
        assert_eq!(run(&mut h.app), Err(h.app.tr_by_id("ui.plugin_dialog_other_design").to_string()));
        assert!(h.app.control_held.is_empty());
        // Back on its design it runs; a switch while the request waits in the queue refuses it.
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.uid, first);
        run(&mut h.app).unwrap();
        crate::documents::switch(&mut h.app, 1);
        let other = h.app.session.doc.clone();
        settle(&mut h);
        let error = h.app.plugin_menu.dialog().and_then(|d| d.error.clone()).expect("refused in the dialog");
        assert!(error.contains(h.app.tr_by_id("ui.plugin_dialog_other_design")), "{error}");
        assert!(std::sync::Arc::ptr_eq(&other, &h.app.session.doc), "the other design is untouched");
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.session.undo.is_empty(), "nor is its own");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_explicitly_inspected_package_wins_over_an_installed_one_with_its_id() {
        let installed = package("installed");
        let inspected = package("inspected");
        let mut h = crate::scenario::Harness::new();
        let path = inspected.join("boxes").to_string_lossy().into_owned();
        h.app.session.plugin_state.packages.insert("boxes".into(), path.clone());
        let listed = list(&h.app, Some(&installed));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, path);
        let _ = std::fs::remove_dir_all(installed);
        let _ = std::fs::remove_dir_all(inspected);
    }

    #[test]
    fn a_failed_run_says_why_in_the_dialog_and_changes_nothing() {
        let root = package("fails");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        open_entry(&mut h.app, 0, 0);
        // The package changed after the dialog read it: its hash no longer matches.
        std::fs::write(root.join("boxes/plugin.json"), std::fs::read_to_string(root.join("boxes/plugin.json")).unwrap() + " ").unwrap();
        let doc = h.app.session.doc.clone();
        h.app.home.open = true;
        run(&mut h.app).unwrap();
        settle(&mut h);
        let error = h.app.plugin_menu.dialog().and_then(|d| d.error.clone()).expect("the dialog stays with its error");
        assert!(error.contains("approval"), "{error}");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert!(h.app.home.open, "a failed run leaves the Start page up");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_edit_from_the_start_page_closes_it_and_lands_in_the_design() {
        let root = package("start");
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        open_entry(&mut h.app, 0, 0);
        let before = h.app.session.doc.clone();
        assert!(before.features.is_empty(), "a blank design");
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert!(!h.app.home.open, "the Start page closes when the design changes");
        assert!(!std::sync::Arc::ptr_eq(&before, &h.app.session.doc), "the edit replaced the document");
        assert!(!h.app.session.doc.features.is_empty(), "the edit is in the design");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_plugins_menu_opens_from_the_ribbon_group_and_its_entry_opens_the_dialog() {
        let root = package("menu");
        let mut h = crate::scenario::Harness::new();
        h.app.session.plugin_state.packages.insert("boxes".into(), root.join("boxes").to_string_lossy().into_owned());
        h.frames(2);
        // The ribbon's Plugins group label opens the menu below it.
        let ctx = h.ctx.clone();
        toggle_below(&mut h.app, &ctx, egui::Rect::from_min_size(egui::pos2(300.0, 100.0), egui::vec2(60.0, 20.0)));
        h.frames(2);
        assert!(h.app.plugin_menu.open && h.app.plugin_menu.listed.len() == 1);
        h.step(&json!({"widget":"Box…"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.plugin_menu.dialog().map(|d| d.entry.as_str()), Some("make"));
        assert!(crate::scenario::handle_at("plugin_dialog:field:length").is_some());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Frames until the preview is computed.
    fn previewed(h: &mut crate::scenario::Harness) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        h.frames(2);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the preview did not finish");
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.frames(1);
        }
        h.frames(1);
    }

    #[test]
    fn the_host_previews_what_run_would_change_and_changes_nothing() {
        let root = package("preview");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        open_entry(&mut h.app, 0, 0);
        previewed(&mut h);
        assert!(h.app.preview.active, "the box the entry makes is drawn: {:?}", h.app.preview.error);
        let size = |h: &crate::scenario::Harness| {
            let b = h.app.preview.bounds;
            ((b.max.x - b.min.x).round(), (b.max.y - b.min.y).round(), (b.max.z - b.min.z).round())
        };
        assert_eq!(size(&h), (20.0, 10.0, 3.0), "the defaults");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the design is untouched");
        assert_eq!(h.app.session.undo.len(), undo, "no undo step");
        // A changed value is previewed again.
        h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "length").unwrap().1 = Input::Number(30.0);
        previewed(&mut h);
        assert_eq!(size(&h), (30.0, 10.0, 3.0));
        // Preview off: nothing is drawn. A read entry or a native tool is never previewed here.
        h.app.plugin_menu.dialogs[0].preview = false;
        previewed(&mut h);
        assert!(!h.app.preview.active);
        h.app.plugin_menu.dialogs[0].preview = true;
        h.step(&json!({"start":"solid.fillet"})).unwrap();
        assert!(preview_commands(&h.app).is_none(), "the open tool's preview is the one shown");
        h.app.dialog = None;
        // Run applies the same box, once.
        previewed(&mut h);
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(h.app.plugin_menu.dialogs.is_empty());
        h.frames(2);
        assert!(!h.app.preview.active, "no dialog, no preview");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A preview that fails says why at the top of its dialog, in the error colour (#22297). The
    /// dialogs are out of the list while they are drawn, so the line used never to show.
    #[test]
    fn a_failed_preview_shows_its_error_at_the_top_of_the_dialog() {
        let root = view_package("preview-error");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let fail = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "fail").expect("fail");
        open_entry(&mut h.app, 0, fail);
        previewed(&mut h);
        let error = h.app.preview.error.clone().expect("the failed run's error");
        assert!(!h.app.preview.active, "nothing is drawn for a run that failed");
        h.frames(2);
        let line = tr!("ui.plugin_dialog_preview_failed", error = &error);
        let shown = solidcraft_ui_registry::rect_of(&format!("dialog:status:{line}")).expect("the dialog shows the preview's error");
        // Above the Preview box, which comes after the fields.
        let preview_box = h.widget("Preview").expect("the Preview box");
        assert!(f64::from(shown.center().y) < preview_box[1], "the error is above the fields and the Preview box: {shown:?} vs {preview_box:?}");
        // Preview off: no error is shown.
        h.app.plugin_menu.dialogs[0].preview = false;
        previewed(&mut h);
        assert!(preview_error(&h.app, &h.app.plugin_menu.dialogs[0]).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A number field keeps the keyboard while the preview error line above the fields comes
    /// and goes: typing "8" on the way to "80" made the preview fail, the line appeared, every
    /// field got a new id and the "0" went nowhere.
    #[test]
    fn a_number_field_keeps_the_keyboard_when_the_preview_error_appears() {
        let root = view_package("preview-error-focus");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let fit = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "fit").expect("fit");
        open_entry(&mut h.app, 0, fit);
        previewed(&mut h);
        h.step(&json!({"click":{"handle":"plugin_dialog:field:length"}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"8"})).unwrap();
        previewed(&mut h);
        assert!(h.ctx.memory(|m| m.focused().is_some()), "the field has the keyboard");
        // The run for "8" failed: its error shows above the fields.
        h.app.preview.error = Some("too short".into());
        h.frames(2);
        assert!(preview_error(&h.app, &h.app.plugin_menu.dialogs[0]).is_some());
        assert!(h.ctx.memory(|m| m.focused().is_some()), "the field keeps the keyboard when the error appears");
        h.step(&json!({"text":"0"})).unwrap();
        h.frames(2);
        let length = h.app.plugin_menu.dialogs[0].fields.as_ref().unwrap().iter().find(|(f, _)| f.key == "length").unwrap().1.clone();
        assert_eq!(length, Input::Number(80.0), "the next key goes into the field");
        assert!(h.ctx.memory(|m| m.focused().is_some()), "the field keeps the keyboard when the error goes away");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A package with `home` (a box, then view.home), `edit` (a box and no view command),
    /// `fail`, `place` (a new component moved 100 mm along X), `move` (only the move), and
    /// `both` (move the existing component, then make another box), `fit` (a box from the
    /// fields, then view.home followed by view.fit), and `glass` (a box named Stock from
    /// (-3, -3, -3) to (33, 23, 13), then an amber look at 35% opacity on it).
    fn view_package(tag: &str) -> std::path::PathBuf {
        let root = solidcraft_engine::io::vfs::temp_dir().join(format!("solidcraft-plugin-view-{}-{tag}", std::process::id()));
        let dir = root.join("frames");
        std::fs::create_dir_all(&dir).unwrap();
        let (name, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
        let wat = include_str!("plugin_view_fixture.wat").replace("PLUGIN_PACKAGE", name).replace("PLUGIN_VERSION", version);
        std::fs::write(dir.join("plugin.wasm"), wat::parse_str(&wat).unwrap()).unwrap();
        let entry = |entry_name: &str, label: &str| json!({"name": entry_name, "effect": "edit", "input_schema": {"type": "object"}, "slots": [{"kind": "menu", "name": label}]});
        let mut fit = entry("fit", "Fit");
        fit["input_schema"] = json!({"type":"object","required":["length","width","height"],"properties":{
            "length":{"type":"number","exclusiveMinimum":0,"default":20},
            "width":{"type":"number","exclusiveMinimum":0,"default":10},
            "height":{"type":"number","exclusiveMinimum":0,"default":3}}});
        let mut sketch = entry("sketch", "Sketch");
        sketch["input_schema"] = json!({"type":"object","required":["solid"],"properties":{
            "solid":{"type":"boolean","default":false}}});
        let mut zero = sketch.clone();
        zero["name"] = json!("zero");
        let manifest = json!({"id":"frames","name":"Frames","version":"0.1.0","capabilities":["commands@0.1"],"runtime":{
            "module":"plugin.wasm",
            "entries":[entry("home", "Home"), entry("edit", "Edit"), entry("fail", "Fail"), entry("place", "Place"), entry("move", "Move"), entry("both", "Both"), fit, sketch, zero, entry("consumed", "Consumed"), entry("glass", "Glass")],
            "commands":["solid.box", "view.fit", "view.home", "component.create", "occurrence.move", "sketch.create", "sketch.rectangle.two_point", "sketch.finish", "sketch.line", "solid.extrude", "appearance.assign"]}});
        std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
        root
    }

    /// A body a run makes see-through is previewed see-through, in the colour and at the
    /// opacity Run leaves it with (#33150): a CAM plugin's stock box around the part was drawn
    /// opaque, hiding the part inside it until Run.
    #[test]
    fn a_see_through_body_a_run_makes_is_previewed_see_through() {
        let root = view_package("glass");
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 30, "width": 20, "height": 10, "body_name": "Part"})).unwrap();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        let entry = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "glass").unwrap();
        open_entry(&mut h.app, 0, entry);
        previewed(&mut h);
        assert!(h.app.preview.active, "the stock is drawn: {:?}", h.app.preview.error);

        let (_, id, cmds) = preview_commands(&h.app).expect("the dialog is previewed");
        let mut scratch = h.app.session.scratch();
        dry_run(&mut scratch, &id);
        let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let built = crate::preview::compute(&scratch, &cmds, colors).unwrap();
        assert!(built.error.is_none(), "{:?}", built.error);
        // #f59e0b at 35%: 0.35 × 255 = 89.25.
        let stock = [245, 158, 11, 89];
        let (glass, rest) = built.scene.glass.as_chunks::<{ crate::gpu::TRI_SIZE }>();
        assert!(rest.is_empty() && !glass.is_empty(), "the stock is drawn see-through");
        for v in glass {
            let index = u32::from_le_bytes([v[24], v[25], v[26], v[27]]);
            assert_eq!(built.scene.palette.get(crate::gpu::PaletteIndex(index)), Some(stock), "in its colour, at its opacity");
        }
        // The part inside is the design's own, untouched: nothing opaque is drawn over it.
        assert!(built.scene.tris.is_empty() && built.replaced.is_empty(), "the part stays as the model draws it");

        // Run leaves the stock as it was previewed.
        run(&mut h.app).unwrap();
        settle(&mut h);
        let model = h.app.session.model.state();
        let body = model.body("Stock").expect("the run made the stock");
        let look = h.app.session.doc.model_display_look(body).expect("the stock has its look");
        assert_eq!(look.color, [245, 158, 11]);
        assert!((look.opacity - 0.35).abs() < 1e-9, "{}", look.opacity);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A run that makes a component and moves it is previewed where the run leaves it, also in
    /// a design where nothing was placed before: the preview used to show it on the origin
    /// then, and where it goes only once the design had a moved component.
    #[test]
    fn a_component_a_run_makes_and_moves_is_previewed_where_it_goes() {
        let root = view_package("place");
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        assert!(!solidcraft_engine::frames::placed(&h.app.session), "a design with nothing placed");
        open_entry(&mut h.app, 0, 3);
        previewed(&mut h);
        assert!(h.app.preview.active, "the moved box is drawn: {:?}", h.app.preview.error);
        let b = h.app.preview.bounds;
        assert_eq!((b.min.x.round(), b.max.x.round()), (100.0, 110.0), "where the run moved it, not on the origin");
        // The triangles the preview draws are the box there, not only the bounds it reports.
        let (_, id, cmds) = preview_commands(&h.app).expect("the dialog is previewed");
        let mut scratch = h.app.session.scratch();
        dry_run(&mut scratch, &id);
        let colors = crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let built = crate::preview::compute(&scratch, &cmds, colors).unwrap();
        let (vertices, rest) = built.scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>();
        assert!(rest.is_empty() && !vertices.is_empty(), "the box is drawn");
        let xs = vertices.iter().map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]]));
        let (lo, hi) = xs.fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        assert_eq!((lo.round(), hi.round()), (100.0, 110.0), "drawn where the run moved it");
        // Run leaves it there too.
        run(&mut h.app).unwrap();
        settle(&mut h);
        use solidcraft_engine::geom::MeshGeom as _;
        let world = h.app.session.world_state().unwrap();
        let placed = world.bodies.iter().fold(solidcraft_engine::geom::Aabb3::EMPTY, |acc, body| acc.union(&body.mesh().bounds()));
        assert_eq!((placed.min.x.round(), placed.max.x.round()), (100.0, 110.0));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Moving an existing component adds no material, even before the design has a placement.
    #[test]
    fn a_component_a_run_only_moves_keeps_its_body_colour_in_the_preview() {
        let root = view_package("move-colour");
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new_body"})).unwrap();
        h.app.preferences.preview_tint_new_faces = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        h.app.plugin_menu.loaded = true;
        assert!(!solidcraft_engine::frames::placed(&h.app.session), "the component starts at its definition");
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let entry = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "move").unwrap();
        open_entry(&mut h.app, 0, entry);
        previewed(&mut h);
        assert!(h.app.preview.active, "the moved box is drawn: {:?}", h.app.preview.error);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the preview leaves the design untouched");
        assert_eq!(h.app.session.undo.len(), undo, "the preview adds no undo step");

        let (_, id, cmds) = preview_commands(&h.app).expect("the dialog is previewed");
        let mut scratch = h.app.session.scratch();
        dry_run(&mut scratch, &id);
        let colors = crate::preview::Colors { tint_new: true, ..crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get()) };
        assert_ne!(colors.body, colors.added);
        assert_ne!(colors.body, colors.new_body);
        let built = crate::preview::compute(&scratch, &cmds, colors).unwrap();
        let (vertices, rest) = built.scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>();
        assert!(rest.is_empty() && !vertices.is_empty(), "the box has preview triangles");
        let xs = vertices.iter().map(|v| f32::from_le_bytes([v[0], v[1], v[2], v[3]]));
        let (lo, hi) = xs.fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        assert_eq!((lo.round(), hi.round()), (100.0, 110.0), "the preview moves the existing box 100 mm along X");
        assert!(!built.scene.ghost.is_empty(), "the old placement remains visible as a ghost");
        let count = |colour| {
            vertices
                .iter()
                .filter(|v| {
                    let index = u32::from_le_bytes([v[24], v[25], v[26], v[27]]);
                    built.scene.palette.get(crate::gpu::PaletteIndex(index)) == Some(colour)
                })
                .count()
        };
        if let Some(path) = std::env::var_os("SOLIDCRAFT_PLUGIN_PREVIEW_SHOT") {
            const SIZE: u32 = 512;
            h.app.cam.target = cad_values::Vec3::new(105.0, 5.0, 5.0);
            h.app.cam.distance = 35.0;
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SIZE as f32, SIZE as f32));
            let proj = crate::viewport::projection(&h.app, rect);
            let e = proj.cam.eye().to_f32();
            let eye = [e[0], e[1], e[2], if proj.cam.fov > 0.0 { 1.0 } else { 0.0 }];
            let pixels = crate::gpu::render_offscreen_preview(
                crate::gpu::GpuScene::default(),
                built.scene.clone(),
                None,
                proj.vp.to_f32(),
                proj.cam.back().to_f32(),
                eye,
                SIZE,
            )
            .expect("a GPU adapter is required for the requested preview capture");
            image::RgbaImage::from_raw(SIZE, SIZE, pixels).unwrap().save(path).unwrap();
        }
        let counts = (count(colors.body), count(colors.added), count(colors.new_body));
        let _ = std::fs::remove_dir_all(root);
        assert_eq!(counts, (vertices.len(), 0, 0), "moving an existing body adds no new surface or body");
    }

    /// Each body keeps its own preview role when a plugin moves a part and makes material.
    #[test]
    fn a_run_tints_only_new_bodies_even_when_an_existing_component_was_already_placed() {
        for (start, entry_name) in [(0, "both"), (20, "move"), (20, "both")] {
            let root = view_package(&format!("mixed-colour-{start}-{entry_name}"));
            let mut h = crate::scenario::Harness::new();
            h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new_body"})).unwrap();
            if start != 0 {
                h.app.run("occurrence.move", json!({"occurrence": "Part:1", "translate": [start, 0, 0]})).unwrap();
            }
            assert_eq!(solidcraft_engine::frames::placed(&h.app.session), start != 0);
            h.app.plugin_menu.listed = list(&h.app, Some(&root));
            h.app.plugin_menu.loaded = true;
            let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
            let entry = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == entry_name).unwrap();
            open_entry(&mut h.app, 0, entry);
            let (_, id, cmds) = preview_commands(&h.app).expect("the dialog is previewed");
            let mut scratch = h.app.session.scratch();
            dry_run(&mut scratch, &id);
            let colors = crate::preview::Colors { tint_new: true, ..crate::preview::Colors::from_tokens(&solidcraft_theme::Tokens::get()) };
            assert_ne!(colors.body, colors.added);
            assert_ne!(colors.body, colors.new_body);
            let built = crate::preview::compute(&scratch, &cmds, colors).unwrap();
            assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the preview leaves the design untouched");
            assert_eq!(h.app.session.undo.len(), undo, "the preview adds no undo step");
            assert!(built.scene.xray.is_empty(), "moving and making bodies removes no material");
            let (vertices, rest) = built.scene.tris.as_chunks::<{ crate::gpu::TRI_SIZE }>();
            assert!(rest.is_empty() && !vertices.is_empty());
            let mut moved = Vec::new();
            let mut made = Vec::new();
            for vertex in vertices {
                let index = u32::from_le_bytes([vertex[24], vertex[25], vertex[26], vertex[27]]);
                let colour = built.scene.palette.get(crate::gpu::PaletteIndex(index));
                let x = f32::from_le_bytes([vertex[0], vertex[1], vertex[2], vertex[3]]);
                if colour == Some(colors.body) {
                    moved.push(x);
                } else {
                    assert_eq!(colour, Some(colors.new_body), "{entry_name} from {start}: no existing surface is new");
                    made.push(x);
                }
            }
            let span = |xs: &[f32]| xs.iter().copied().fold((f32::MAX, f32::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
            // The original box spans 0..10; its old placement and the plugin's 100 mm move add.
            assert_eq!(span(&moved), ((start + 100) as f32, (start + 110) as f32), "{entry_name}: the existing box stays body-coloured");
            if entry_name == "both" {
                // solid.box takes world coordinates, even inside the now-moved component.
                assert_eq!(span(&made), (20.0, 30.0), "only the second box is new material");
            } else {
                assert!(made.is_empty(), "a move alone makes no new body");
            }
            let _ = std::fs::remove_dir_all(root);
        }
    }

    fn same_camera(a: &solidcraft_viewport::Camera, b: &solidcraft_viewport::Camera) -> bool {
        let near = |p: cad_values::Vec3, q: cad_values::Vec3| (p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6;
        near(a.target, b.target) && (a.distance - b.distance).abs() < 1e-6 && (a.yaw - b.yaw).abs() < 1e-9 && (a.pitch - b.pitch).abs() < 1e-9
    }

    #[test]
    fn the_first_plugin_preview_fits_once_and_reopening_fits_again() {
        let root = view_package("preview-fit");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let fit = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "fit").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Front);
        h.app.cam.distance = 800.0;
        let parked = h.app.cam;
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        open_entry(&mut h.app, 0, fit);
        previewed(&mut h);
        assert!(h.app.preview.active, "the box is drawn: {:?}", h.app.preview.error);
        let bounds = solidcraft_engine::geom::Aabb3 { min: cad_values::Vec3::ZERO, max: cad_values::Vec3::new(20.0, 10.0, 3.0) };
        let expected = h.app.fitted_bounds(parked, &bounds);
        assert!(!same_camera(&parked, &h.app.cam), "the first preview moves the camera to its result");
        assert!(same_camera(&expected, &h.app.cam), "the last command is Fit, retaining the Front direction");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);

        // Navigation stays available while the dialog is open, through the shared camera path.
        h.step(&json!({"call":"ui.scroll","params":{"x":800,"y":600,"delta":-100}})).unwrap();
        h.frames(20);
        let moved = h.app.cam;
        assert!(!same_camera(&expected, &moved), "the user can zoom the preview");
        let key = h.app.preview.key;
        h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "length").unwrap().1 = Input::Number(30.0);
        previewed(&mut h);
        assert_ne!(h.app.preview.key, key, "the changed field produced a new preview");
        assert_eq!(h.app.preview.bounds.max.x.round(), 30.0);
        assert!(same_camera(&moved, &h.app.cam), "later previews preserve the user's view");

        h.step(&json!({"click":{"handle":"plugin_dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.plugin_menu.dialogs.is_empty());
        open_entry(&mut h.app, 0, fit);
        previewed(&mut h);
        assert!(!same_camera(&moved, &h.app.cam), "a reopened dialog fits its first preview again");
        assert!(same_camera(&h.app.fitted_bounds(moved, &bounds), &h.app.cam));

        // OK still applies the last view command even after the preview already applied it.
        h.app.cancel_view_animation();
        h.app.cam = parked;
        run(&mut h.app).unwrap();
        settle(&mut h);
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 1);
        assert!(!same_camera(&parked, &h.app.cam));
        assert!(same_camera(&h.app.fitted(parked), &h.app.cam), "OK still fits the committed result");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_plugin_preview_applies_home_and_a_preview_without_a_view_command_leaves_the_camera() {
        let root = view_package("preview-home");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let home = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "home").unwrap();
        let edit = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "edit").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Front);
        h.app.cam.distance = 800.0;
        let parked = h.app.cam;
        open_entry(&mut h.app, 0, edit);
        previewed(&mut h);
        assert!(h.app.preview.active);
        assert!(same_camera(&parked, &h.app.cam), "a preview with no view command changes nothing");
        open_entry(&mut h.app, 0, home);
        previewed(&mut h);
        assert!(h.app.preview.active);
        let mut iso = parked;
        iso.set_view(solidcraft_viewport::StandardView::Iso);
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (iso.yaw, iso.pitch), "Home turns to the home direction");
        assert!(h.app.cam.distance < parked.distance, "Home fits the previewed box");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_sketch_only_first_plugin_preview_fits_once_and_a_later_solid_keeps_the_camera() {
        let root = view_package("preview-sketch-fit");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let sketch = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "sketch").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Top);
        h.app.cam.distance = 800.0;
        let parked = h.app.cam;
        open_entry(&mut h.app, 0, sketch);
        previewed(&mut h);
        assert!(h.app.preview.active, "the sketch preview is ready: {:?}", h.app.preview.error);
        assert_eq!(h.app.preview.sketches.len(), 1);
        assert_eq!(h.app.preview.bounds.max.z, 0.0, "the first result is a planar sketch");
        // The rectangle spans (100,20)..(120,30) in the XY plane, away from the origin.
        let bounds = solidcraft_engine::geom::Aabb3 { min: cad_values::Vec3::new(100.0, 20.0, 0.0), max: cad_values::Vec3::new(120.0, 30.0, 0.0) };
        let expected = h.app.fitted_bounds(parked, &bounds);
        assert!(same_camera(&expected, &h.app.cam), "Fit frames the preview's sketch geometry");
        assert!(h.app.plugin_menu.dialogs[0].preview_drawn, "the first sketch result consumes the view action");
        assert!(h.app.session.doc.features.is_empty(), "the sketch is only previewed");

        h.step(&json!({"call":"ui.scroll","params":{"x":800,"y":600,"delta":-100}})).unwrap();
        h.frames(20);
        let moved = h.app.cam;
        assert!(!same_camera(&expected, &moved), "navigation is available after the sketch preview");
        let key = h.app.preview.key;
        h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "solid").unwrap().1 = Input::Boolean(true);
        previewed(&mut h);
        assert_ne!(h.app.preview.key, key);
        assert!(h.app.preview.active, "the solid preview is ready: {:?}", h.app.preview.error);
        assert_eq!(h.app.preview.bounds.max.z.round(), 10.0, "the field change produces a solid");
        assert!(same_camera(&moved, &h.app.cam), "a later solid leaves the user's camera alone");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_unchanged_visible_sketch_is_included_in_the_first_plugin_preview_fit() {
        let root = view_package("preview-unchanged-sketch-fit");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[100,20],"p1":[120,30]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.world_state().unwrap().sketches[0].feature;
        assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let fit = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "fit").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Top);
        h.app.cam.distance = 800.0;
        let parked = h.app.cam;
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        open_entry(&mut h.app, 0, fit);
        previewed(&mut h);
        assert!(h.app.preview.active, "the preview is ready: {:?}", h.app.preview.error);
        assert!(h.app.preview.sketches.is_empty(), "the existing sketch is unchanged by the run");
        // The new box spans (0,0,0)..(20,10,3); the shown rectangle extends to (120,30,0).
        let bounds = solidcraft_engine::geom::Aabb3 { min: cad_values::Vec3::ZERO, max: cad_values::Vec3::new(120.0, 30.0, 3.0) };
        assert_eq!(h.app.preview.bounds, bounds, "framing includes the unchanged shown sketch");
        let expected = h.app.fitted_bounds(parked, &bounds);
        assert!(same_camera(&expected, &h.app.cam), "the first preview fits all shown geometry");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);

        h.app.cam = parked;
        run(&mut h.app).unwrap();
        settle(&mut h);
        h.frames(2);
        assert!(solidcraft_engine::view::sketch_shown(&h.app.session, sketch));
        assert_eq!(solidcraft_engine::view::bounds(&h.app.session).unwrap(), bounds);
        // The bounds above are the preview's; the dialog has closed, so Fit has the whole viewport.
        let committed = h.app.fitted_bounds(parked, &bounds);
        assert!(same_camera(&committed, &h.app.cam), "preview and committed Fit frame the same geometry");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_sketch_a_plugin_consumes_does_not_widen_its_first_preview_fit() {
        let root = view_package("preview-consumed-sketch-fit");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let entry = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "consumed").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Top);
        h.app.cam.distance = 800.0;
        let parked = h.app.cam;
        open_entry(&mut h.app, 0, entry);
        previewed(&mut h);
        assert!(h.app.preview.active, "the preview is ready: {:?}", h.app.preview.error);
        assert_eq!(h.app.preview.sketches.len(), 1, "the run changed the distant sketch's geometry");
        assert_eq!(
            solidcraft_engine::view::sketch_bounds(&h.app.preview.sketches[0].sketch).max.x,
            120.0,
            "the sketch itself extends past the solid"
        );
        // The rectangle extrudes to (0,0,0)..(10,10,10). Its sketch also has a construction
        // line ending at (120,30), which must not enlarge Fit once the sketch is consumed.
        let bounds = solidcraft_engine::geom::Aabb3 { min: cad_values::Vec3::new(0.0, 0.0, 0.0), max: cad_values::Vec3::new(10.0, 10.0, 10.0) };
        assert_eq!(h.app.preview.bounds, bounds, "only the shown box contributes to framing");
        let expected = h.app.fitted_bounds(parked, &bounds);
        assert!(same_camera(&expected, &h.app.cam), "the first preview fits only shown geometry");
        assert!(h.app.plugin_menu.dialogs[0].preview_drawn);
        assert!(h.app.session.doc.features.is_empty(), "the run is still only previewed");

        h.app.cam = parked;
        run(&mut h.app).unwrap();
        settle(&mut h);
        h.frames(2);
        let sketch = h.app.session.world_state().unwrap().sketches[0].feature;
        assert!(solidcraft_engine::view::sketch_consumed(&h.app.session, sketch), "the extrusion consumes the sketch");
        assert!(!solidcraft_engine::view::sketch_shown(&h.app.session, sketch), "the consumed sketch is hidden");
        assert_eq!(solidcraft_engine::view::bounds(&h.app.session).unwrap(), bounds);
        // The bounds above are the preview's; the dialog has closed, so Fit has the whole viewport.
        let committed = h.app.fitted_bounds(parked, &bounds);
        assert!(same_camera(&committed, &h.app.cam), "preview and committed Fit frame the same geometry");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_empty_first_plugin_preview_applies_home_once_and_a_later_solid_keeps_the_camera() {
        let root = view_package("preview-empty-home");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.loaded = true;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let zero = h.app.plugin_menu.listed[0].entries.iter().position(|e| e.name == "zero").unwrap();
        h.app.cam.set_view(solidcraft_viewport::StandardView::Front);
        h.app.cam.distance = 800.0;
        let mut iso = h.app.cam;
        iso.set_view(solidcraft_viewport::StandardView::Iso);
        open_entry(&mut h.app, 0, zero);
        previewed(&mut h);
        assert!(h.app.preview.active, "the empty result is ready: {:?}", h.app.preview.error);
        assert!(h.app.preview.bounds.is_empty());
        assert!(h.app.plugin_menu.dialogs[0].preview_drawn, "an empty result consumes the first preview");
        assert_eq!((h.app.cam.yaw, h.app.cam.pitch), (iso.yaw, iso.pitch), "Home needs no bounds");
        h.step(&json!({"call":"ui.scroll","params":{"x":800,"y":600,"delta":-100}})).unwrap();
        h.frames(20);
        let moved = h.app.cam;
        h.app.plugin_menu.dialogs[0].fields.as_mut().unwrap().iter_mut().find(|(f, _)| f.key == "solid").unwrap().1 = Input::Boolean(true);
        previewed(&mut h);
        assert!(!h.app.preview.bounds.is_empty(), "the later preview contains a solid");
        assert!(same_camera(&moved, &h.app.cam), "the later solid does not apply Home again");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_view_command_from_a_plugin_moves_the_camera_and_an_edit_without_one_leaves_it() {
        let root = view_package("camera");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.look_at_anim = false;
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        assert_eq!(h.app.plugin_menu.listed.len(), 1);
        let index = |name: &str| h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == name).expect(name);
        let home = index("home");
        let _ = (index("edit"), index("fail"));
        h.app.cam.set_view(solidcraft_viewport::StandardView::Front);
        h.app.cam.distance = 800.0;
        h.app.cam.target = cad_values::Vec3::ZERO;
        let parked = h.app.cam;

        open_entry(&mut h.app, 0, home);
        run(&mut h.app).unwrap();
        settle(&mut h);
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 1, "the entry inserted its box");
        let from_plugin = h.app.cam;
        h.app.cancel_view_animation();
        h.app.cam = parked;
        h.app.run("view.home", json!({})).unwrap();
        h.frames(2);
        assert!(same_camera(&from_plugin, &h.app.cam), "view.home frames the inserted box the way Home does: {from_plugin:?} vs {:?}", h.app.cam);
        let centre = h.app.cam.target;
        let on_box = (centre.x - 5.0).abs() < 5.0 && (centre.y - 5.0).abs() < 5.0 && (centre.z - 5.0).abs() < 5.0;
        assert!(on_box, "the frame is on that box: {centre:?}");

        let stayed = h.app.cam;
        // A frame can open the Plugins menu, and that reads the installed plugins again.
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let edit = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "edit").expect("edit");
        open_entry(&mut h.app, 0, edit);
        let opened = h.app.plugin_menu.dialog().map(|d| d.entry.clone());
        assert_eq!(
            opened.as_deref(),
            Some("edit"),
            "the second entry's dialog opened; listed {:?}",
            h.app.plugin_menu.listed.iter().map(|p| (p.id.clone(), p.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>()
        );
        run(&mut h.app).unwrap();
        assert!(h.app.plugin_menu.dialog().is_some_and(|d| d.running.is_some()), "the second entry was queued");
        settle(&mut h);
        h.frames(2);
        let why = h
            .app
            .plugin_menu
            .dialog()
            .map(|d| d.error.clone().unwrap_or_else(|| format!("dialog still open for {}", d.entry)))
            .unwrap_or_else(|| "dialog closed".into());
        let names: Vec<_> = h.app.session.doc.features.iter().map(|f| f.name.clone()).collect();
        assert_eq!(h.app.session.doc.features.len(), 2, "the second entry edited the design: {why}; features {names:?}; status {:?}", h.app.status);
        assert!(same_camera(&h.app.cam, &stayed), "an edit with no view command leaves the camera: {:?} vs {stayed:?}", h.app.cam);

        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        let fail = h.app.plugin_menu.listed[0].entries.iter().position(|entry| entry.name == "fail").expect("fail");
        open_entry(&mut h.app, 0, fail);
        run(&mut h.app).unwrap();
        settle(&mut h);
        h.frames(2);
        let error = h.app.plugin_menu.dialog().and_then(|d| d.error.clone()).expect("the failed run stays in the dialog");
        assert!(!error.is_empty(), "{error}");
        assert_eq!(h.app.session.doc.features.len(), 2, "the failed run changes nothing");
        assert!(same_camera(&h.app.cam, &stayed), "a failed run does not move the camera: {:?} vs {stayed:?}", h.app.cam);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn one_run_folder_consent_reaches_the_command_worker_without_changing_its_source_identity() {
        let root = package("folder-consent");
        let path = root.join("boxes/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["runtime"]["entries"][0]["input_schema"]["properties"]["library"] =
            json!({"type":"string","format":"directory","x-solidcraft-grant":"read"});
        std::fs::write(&path, manifest.to_string()).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.plugin_menu.listed = list(&h.app, Some(&root));
        open_entry(&mut h.app, 0, 0);
        let id = h.app.plugin_menu.dialog().unwrap().id;
        apply_browsed_folder(&mut h.app, id, "library", root.to_string_lossy().into_owned());
        run(&mut h.app).unwrap();
        settle(&mut h);
        assert!(h.app.plugin_menu.dialogs.is_empty(), "a successful edit must be accepted from its worker");
        assert!(h.app.session.plugin_state.user.dialog_folders.is_none());
        assert!(h.app.session.plugin_state.grants.is_empty() && h.app.preferences.plugin_grants.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn replacing_an_importer_file_invalidates_pending_general_patches_before_reading_the_new_file() {
    let mut h = crate::scenario::Harness::new();
    let mut entry = importing_entry();
    entry.dialog_hook = true;
    entry.input_schema["properties"]["bodies"] = json!({"type":"array","items":{"type":"string"}});
    h.app.session.selection = vec![Sel::Body { name: "prefilled".into() }];
    h.app.plugin_menu.listed = vec![listed("sample", vec![entry])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let id = dialog.id;
    let generation = dialog.hook.as_ref().unwrap().generation;
    let update = solidcraft_engine::plugin::dialog::apply(
        &dialog.hook.as_ref().unwrap().schema,
        &json!({}),
        &Default::default(),
        Some(r#"{"part":{"value":"old file"},"bodies":{"value":["computed"]}}"#),
        false,
    )
    .unwrap();
    assert!(apply_hook_reply(dialog, generation, update.clone()));
    let (send, receive) = std::sync::mpsc::channel();
    dialog.hook.as_mut().unwrap().pending = Some((generation, receive));
    h.app.dialog.as_mut().unwrap().inputs = dialog.selection_inputs();
    select_file(&mut h.app, id, "replacement.smp".into());
    sync_picks(&mut h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(dialog.hook.as_ref().unwrap().generation > generation);
    assert!(dialog.file_job.is_none(), "the new file reader waits for the previous hook worker");
    send.send(Ok(update)).unwrap();
    poll_hooks(&mut h.app, &h.ctx);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(dialog.hook.as_ref().unwrap().pending.is_none());
    assert!(dialog.file.is_none());
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["part"], "initial", "the old file's patch was discarded");
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["bodies"], json!(["prefilled"]), "the original viewport prefill survives");
}

#[test]
fn importer_file_conditions_and_general_patches_share_defaults_without_overwriting_edits() {
    let schema = json!({"type":"object","properties":{
        "width":{"type":"number","default":1,"x-solidcraft-defaults":[{"when":{"file":"extension","eq":"asm"},"value":6}]},
        "part":{"type":"string","default":"initial"},
        "detail":{"type":"string","default":"shown","x-solidcraft-visible-when":{"file":"extension","eq":"asm"}}
    }});
    let mut h = crate::scenario::Harness::new();
    let mut entry = importing_entry();
    entry.dialog_hook = true;
    entry.input_schema = schema.clone();
    h.app.plugin_menu.listed = vec![listed("sample", vec![entry])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    set_input(dialog.fields.as_mut().unwrap(), "part", Input::Text("chosen".into()));
    dialog.source = Some("parts.asm".into());
    dialog.file_generation = 1;
    let file = solidcraft_engine::plugin::dialog::FileFacts {
        name: "parts.asm".into(),
        extension: "asm".into(),
        size: 42,
        format: "sample.convert".into(),
        generation: 1,
    };
    let bound = solidcraft_engine::plugin::conditions::bind_file_conditions(&schema, Some(&file)).unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    dialog.file_job = Some(FileJob { generation: 1, reply: receive });
    send.send(Ok(solidcraft_engine::plugin::ImportDialog { file, schema: bound.clone(), hook: false })).unwrap();
    poll_file(dialog);
    assert_eq!(dialog.hook.as_ref().unwrap().schema, bound);
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["width"], 6.0);
    let update = solidcraft_engine::plugin::dialog::apply(
        &bound,
        &json!({"part":"chosen"}),
        &std::collections::BTreeSet::from(["part".into()]),
        Some(r#"{"width":{"default":24},"part":{"value":"computed"},"detail":{"visible":false,"enabled":false,"hint":"Header detail"}}"#),
        false,
    )
    .unwrap();
    assert!(update.warning.is_none());
    let generation = dialog.hook.as_ref().unwrap().generation;
    assert!(apply_hook_reply(dialog, generation, update));
    let fields = dialog.fields.as_ref().unwrap();
    let detail = &fields.iter().find(|(field, _)| field.key == "detail").unwrap().0;
    assert!(!detail.visible && !detail.enabled);
    assert_eq!(detail.hint.as_deref(), Some("Header detail"));
    assert_eq!(params(fields).unwrap()["width"], 24.0);
    assert_eq!(params(fields).unwrap()["part"], "chosen");
    assert!(!dialog.has_hook, "general patches do not resubmit the file-aware schema hook");
    let dialog = h.app.plugin_menu.dialogs.last().unwrap();
    assert!(dialog.ready(&h.app).is_ok());
}

fn importing_entry() -> solidcraft_engine::plugin::Entry {
    serde_json::from_value(json!({"name":"convert","kind":"importer","effect":"open","extensions":["smp"],
        "input_schema":{"type":"object","properties":{"part":{"type":"string","default":"initial"}}}}))
    .unwrap()
}

/// The same importer, whose manifest asks to choose the file before its options.
fn file_first_entry() -> solidcraft_engine::plugin::Entry {
    let mut entry = importing_entry();
    entry.file_first = true;
    entry
}

#[test]
fn importer_menu_picks_first_only_when_its_manifest_says_file_first_and_cancel_opens_no_form() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("sample", vec![file_first_entry()])];
    h.app.plugin_menu.loaded = true;
    h.app.services.pick_open = Some(Box::new(|groups| {
        assert_eq!(crate::OpenFilter::every(groups), ["smp"]);
        Box::pin(std::future::ready(None))
    }));
    open_entry(&mut h.app, 0, 0);
    assert!(h.app.plugin_menu.dialogs.is_empty(), "the picker comes before the form");
    h.frames(2);
    assert!(h.app.plugin_menu.dialogs.is_empty(), "cancel never runs the importer or opens a form");
    assert!(h.app.file_load.idle());
    h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::ready(Some("picked.smp".into())))));
    open_entry(&mut h.app, 0, 0);
    crate::file_picker::tick(&mut h.app, &h.ctx);
    assert_eq!(h.app.plugin_menu.dialog().unwrap().source.as_deref(), Some("picked.smp"));
    assert!(h.app.file_load.idle(), "choosing the file only starts its form");
    // An importer that does not say so keeps the options-first dialog, and never asks for a file.
    h.app.plugin_menu.dialogs.clear();
    h.app.plugin_menu.listed = vec![listed("sample", vec![importing_entry()])];
    h.app.services.pick_open = Some(Box::new(|_| panic!("an options-first importer does not pick a file first")));
    open_entry(&mut h.app, 0, 0);
    assert!(h.app.plugin_menu.dialog().unwrap().source.is_none(), "options come first");
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app), Ok(json!({"part":"initial"})));
    let saved = serde_json::to_value(&h.app.preferences).unwrap();
    assert!(saved.get("plugin_import_file_first").is_none(), "no preference chooses it");
}

#[test]
fn importer_file_generations_discard_late_updates_and_close_disconnects_the_worker() {
    let mut h = crate::scenario::Harness::new();
    h.app.plugin_menu.listed = vec![listed("sample", vec![importing_entry()])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.source = Some("new.smp".into());
    dialog.file_generation = 2;
    let result = |generation, name: &str| solidcraft_engine::plugin::ImportDialog {
        file: solidcraft_engine::plugin::dialog::FileFacts {
            name: name.into(),
            extension: "smp".into(),
            size: 24,
            format: "sample.convert".into(),
            generation,
        },
        schema: json!({"type":"object","properties":{"part":{"type":"string","enum":[name],"default":name}}}),
        hook: true,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    dialog.file_job = Some(FileJob { generation: 1, reply: rx });
    tx.send(Ok(result(1, "old.smp"))).unwrap();
    poll_file(dialog);
    assert!(dialog.file.is_none());
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap(), json!({"part":"initial"}));
    let (tx, rx) = std::sync::mpsc::channel();
    dialog.file_job = Some(FileJob { generation: 2, reply: rx });
    dialog.hook_values = Some(json!({"part":"new.smp"}));
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err());
    tx.send(Ok(result(2, "new.smp"))).unwrap();
    poll_file(h.app.plugin_menu.dialogs.last_mut().unwrap());
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert_eq!(dialog.file.as_ref().unwrap().name, "new.smp");
    assert_eq!(dialog.ready(&h.app).unwrap(), json!({"part":"new.smp"}));
    h.app.plugin_menu.dialogs.last_mut().unwrap().hook_values = Some(json!({"part":"previous input"}));
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err(), "Open cannot race the next input update");
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.plugin_menu.dialogs.last_mut().unwrap().file_job = Some(FileJob { generation: 2, reply: rx });
    h.app.plugin_menu.dialogs.clear();
    assert!(tx.send(Ok(result(2, "late.smp"))).is_err(), "closing drops the result receiver");
}

#[test]
fn interactive_open_and_drop_reuse_the_file_and_do_not_start_importing_before_the_form() {
    let root = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-plugin-file-form-{}", std::process::id()));
    let folder = root.join("plugins/sample");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2"],"runtime":{
        "module":"sample.wasm","commands":[],"entries":[importing_entry()]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("sample.wasm"), b"not run while choosing a file").unwrap();
    let path = root.join("part.smp").to_string_lossy().into_owned();
    std::fs::write(&path, b"header").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.session.plugin_state.plugins_dir = Some(root.join("plugins"));
    assert!(!offer_import(&mut h.app, &path), "an importer without file_first keeps direct Open/drop");
    assert!(h.app.plugin_menu.dialogs.is_empty());
    // The same importer, now asking for its file first in its manifest.
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2"],"runtime":{
        "module":"sample.wasm","commands":[],"entries":[file_first_entry()]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    for generation in 1..=2 {
        if generation == 1 {
            h.app.open_path_async(&path);
        } else {
            h.app.drop_path(&path);
        }
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert_eq!(dialog.source.as_deref(), Some(path.as_str()));
        assert_eq!(dialog.file_generation, generation);
        assert_eq!(h.app.plugin_menu.dialogs.len(), 1);
        assert!(h.app.file_load.idle(), "the form holds the path until Open is pressed");
        assert!(!h.app.file_picker_busy(), "Open and drops already have a file");
    }
    // Join the bounded file reader through its channel before removing the fixture's files.
    if let Some(job) = h.app.plugin_menu.dialogs.last_mut().and_then(|d| d.file_job.take()) {
        let _ = job.reply.recv();
    }
    // A script's `doc.open` never shows the form, whatever the manifest says.
    let shown = h.app.plugin_menu.dialogs.len();
    let _ = h.call("doc.open", json!({"path":path,"allow_paths":[root]}));
    assert_eq!(h.app.plugin_menu.dialogs.len(), shown, "scripts and MCP calls are unchanged");
    h.app.plugin_menu.dialogs.clear();
    std::fs::remove_dir_all(root).unwrap();
}

/// A file named on the command line, handed over by a second launch, or opened by the system
/// (`open_chosen_file`, with or without `--read-only`) goes where File > Open sends it: to the
/// importer plugin that claims its extension. Plugins installed after the first look are seen.
#[test]
fn a_file_given_at_launch_goes_to_the_importer_that_claims_it() {
    let root = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-plugin-launch-file-{}", std::process::id()));
    let folder = root.join("plugins/sample");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("part.smp").to_string_lossy().into_owned();
    std::fs::write(&path, b"header").unwrap();
    let mut h = crate::scenario::Harness::new();
    h.app.session.plugin_state.plugins_dir = Some(root.join("plugins"));
    // No plugin installed yet: nothing claims the file, so no form opens.
    h.app.open_chosen_file(&path);
    assert!(h.app.plugin_menu.dialogs.is_empty());
    h.app.file_load.cancel();
    // The plugin turns up afterwards: the next launch file finds it, read-only or not.
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2"],"runtime":{
        "module":"sample.wasm","commands":[],"entries":[file_first_entry()]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("sample.wasm"), b"not run while choosing a file").unwrap();
    for read_only in [false, true] {
        h.app.plugin_menu.dialogs.clear();
        if read_only {
            h.app.open_chosen_file_read_only(&path);
        } else {
            h.app.open_chosen_file(&path);
        }
        let dialog = h.app.plugin_menu.dialog().expect("the claiming importer takes the launch file");
        assert_eq!(dialog.source.as_deref(), Some(path.as_str()), "read_only={read_only}");
        assert!(h.app.file_load.idle(), "the form holds the path until Open is pressed");
        if let Some(job) = h.app.plugin_menu.dialogs.last_mut().and_then(|d| d.file_job.take()) {
            let _ = job.reply.recv();
        }
    }
    h.app.plugin_menu.dialogs.clear();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn importer_file_facts_drive_visibility_enabled_choices_and_defaults_without_running_wasm() {
    let schema = json!({"type":"object","properties":{
        "count":{"type":"integer","default":1,"x-solidcraft-defaults":[{"when":{"file":"extension","eq":"asm"},"value":3}]},
        "part":{"type":"string","default":"whole","oneOf":[{"const":"whole"},
            {"const":"assembly","x-solidcraft-when":{"file":"extension","eq":"asm"}}]},
        "flatten":{"type":"boolean","x-solidcraft-visible-when":{"file":"format","eq":"sample.convert"},
            "x-solidcraft-enabled-when":{"file":"extension","eq":"asm"}}
    }});
    let mut file = solidcraft_engine::plugin::dialog::FileFacts {
        name: "parts.asm".into(),
        extension: "asm".into(),
        size: 42,
        format: "sample.convert".into(),
        generation: 1,
    };
    let mut fields = form(&solidcraft_engine::plugin::conditions::bind_file_conditions(&schema, Some(&file)).unwrap()).unwrap();
    assert_eq!(params(&fields).unwrap()["count"], 3);
    assert!(fields.iter().find(|(f, _)| f.key == "flatten").unwrap().0.enabled);
    set_input(&mut fields, "part", Input::Choice(Some(1)));
    set_input(&mut fields, "count", Input::Integer(8));
    file.extension = "txt".into();
    file.generation = 2;
    let mut updated = form(&solidcraft_engine::plugin::conditions::bind_file_conditions(&schema, Some(&file)).unwrap()).unwrap();
    retain_edits(&mut updated, &fields);
    refresh_conditions(&mut updated);
    assert_eq!(params(&updated).unwrap()["part"], "whole", "an unavailable edited choice resets");
    assert_eq!(params(&updated).unwrap()["count"], 8, "custom input survives the file change");
    assert!(!updated.iter().find(|(f, _)| f.key == "flatten").unwrap().0.enabled);
    file.format = "different.convert".into();
    let fields = form(&solidcraft_engine::plugin::conditions::bind_file_conditions(&schema, Some(&file)).unwrap()).unwrap();
    assert!(params(&fields).unwrap().get("flatten").is_none());
}

#[test]
fn import_options_long_help_does_not_cover_footer() {
    let help = "Choose the direction that should point upwards after import. The source file may use a different coordinate convention from this design. Inspect the preview before opening the model and choose the axis that keeps the part in its intended working position. This choice rotates the imported geometry without changing its dimensions. If the file contains several parts, the same direction applies to every part so their relative positions stay consistent. Check the orientation of mounting faces and holes as well as the overall outline. When comparing several files from the same source, use the same axis convention for each import to keep their working directions aligned.";
    for language in ["en", "de"] {
        let _language = solidcraft_ui_text::scope(language);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = language.into();
        let mut importer = importing_entry();
        let schema = json!({"type":"object","properties":{
            "axis":{"type":"string","title":"Up axis","enum":["Y","Z"],"default":"Z","description":help}
        }});
        importer.input_schema = schema.clone();
        h.app.plugin_menu.listed = vec![listed("sample", vec![importer])];
        h.app.plugin_menu.loaded = true;
        h.app.home.open = false;
        open_entry(&mut h.app, 0, 0);
        // The form is read only, and its fields show no help, until the file's answer arrives.
        // Deliver that answer here instead of racing the "import-dialog" worker (#30693); the
        // snapshot matches the answer's defaults, so no frame starts a worker of its own.
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        dialog.source = Some("part.smp".into());
        dialog.hook_values = Some(dialog_values(dialog));
        finish_import_fields(dialog, schema);
        h.ctx.global_style_mut(|style| style.interaction.tooltip_delay = 0.0);
        h.frames(4);
        assert!(h.app.plugin_menu.dialogs.last().unwrap().file_job.is_none(), "no import-dialog worker is running");
        let at = crate::scenario::handle_at("plugin_dialog:field:axis").expect("axis choice");
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frames(4);
        let mut tooltip = None;
        for shape in &h.shapes {
            crate::test_support::each_shape(&shape.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape
                    && text.galley.text() == help
                {
                    tooltip = Some(egui::Rect::from_min_size(text.pos, text.galley.size()).expand(8.0));
                }
            });
        }
        let tooltip = tooltip.expect("description tooltip is painted");
        for key in ["dialog:cancel", "dialog:ok"] {
            let button = crate::scenario::rect_of(key).expect("footer button");
            assert!(!tooltip.intersects(button), "help {tooltip:?} covers {key} {button:?}");
        }
    }
}

/// Deliver a completed hook deterministically, preserving the snapshot set when it was submitted.
fn finish_import_fields(dialog: &mut EntryDialog, schema: Value) {
    let (tx, rx) = std::sync::mpsc::channel();
    dialog.file_job = Some(FileJob { generation: dialog.file_generation, reply: rx });
    tx.send(Ok(solidcraft_engine::plugin::ImportDialog {
        file: solidcraft_engine::plugin::dialog::FileFacts {
            name: "part.smp".into(),
            extension: "smp".into(),
            size: 24,
            format: "sample.convert".into(),
            generation: dialog.file_generation,
        },
        schema,
        hook: true,
    }))
    .unwrap();
    poll_file(dialog);
}

#[test]
fn hook_refresh_preserves_cleared_text_and_incomplete_numeric_edits() {
    let schema = json!({"type":"object","properties":{
        "text":{"type":"string","default":"initial"},
        "number":{"type":"number","default":1.5},
        "integer":{"type":"integer","default":2},
        "empty_number":{"type":"number","default":3.5}
    }});
    let mut h = crate::scenario::Harness::new();
    let mut entry = importing_entry();
    entry.input_schema = schema.clone();
    h.app.plugin_menu.listed = vec![listed("sample", vec![entry])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.source = Some("part.smp".into());
    let edits = [
        ("text", Input::Text(String::new())),
        ("number", Input::Typed("-".into())),
        ("integer", Input::Typed("2e+".into())),
        ("empty_number", Input::Typed(String::new())),
    ];
    for (key, value) in &edits {
        set_input(dialog.fields.as_mut().unwrap(), key, value.clone());
    }
    let submitted = dialog_values(dialog);
    assert_eq!(submitted, json!({}), "cleared and incomplete input has no scalar value");
    dialog.hook_values = Some(submitted.clone());
    finish_import_fields(dialog, schema);
    for (key, value) in edits {
        let (field, actual) = dialog.fields.as_ref().unwrap().iter().find(|(f, _)| f.key == key).unwrap();
        assert_eq!(*actual, value, "{key} must keep the raw edit");
        assert!(field.edited);
    }
    assert_eq!(dialog_values(dialog), submitted, "hook refresh must not restore omitted defaults");
}

#[test]
fn bounded_text_choice_updates_remain_drawable_and_keep_original_constraints() {
    let schema = json!({"type":"object","properties":{
        "part":{"type":"string","minLength":4,"maxLength":32,"format":"text","default":"plate"}
    }});
    for update in [
        json!({"fields":{"part":{"enum":["plate","cover"],"default":"plate"}}}),
        json!({"fields":{"part":{"oneOf":[{"const":"plate","title":"Plate"},{"const":"cover","title":"Cover"}],"default":"plate"}}}),
    ] {
        let updated = solidcraft_engine::plugin::dialog::apply_update(&schema, &update).unwrap();
        assert_eq!(updated["properties"]["part"]["minLength"], 4);
        assert_eq!(updated["properties"]["part"]["maxLength"], 32);
        let mut h = crate::scenario::Harness::new();
        let mut entry = importing_entry();
        entry.input_schema = schema.clone();
        h.app.plugin_menu.listed = vec![listed("sample", vec![entry])];
        h.app.plugin_menu.loaded = true;
        open_entry(&mut h.app, 0, 0);
        let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
        dialog.source = Some("part.smp".into());
        dialog.hook_values = Some(dialog_values(dialog));
        finish_import_fields(dialog, updated);
        assert!(!dialog.file_failed, "valid bounded choices must not disable the form");
        assert!(matches!(dialog.fields.as_ref().unwrap()[0].0.kind, Kind::Choice { .. }));
        assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"part":"plate"}));
    }
    for value in [json!("bad"), json!("x".repeat(33))] {
        let update = json!({"fields":{"part":{"enum":[value]}}});
        assert!(solidcraft_engine::plugin::dialog::apply_update(&schema, &update).is_err());
    }
    assert!(
        form(&json!({"type":"object","properties":{
            "part":{"type":"string","maxLength":3,"enum":["plate"]}
        }}))
        .is_none(),
        "static choices must obey the same length constraints"
    );
}

#[test]
fn hook_defaults_trigger_another_update_until_submitted_values_match_the_form() {
    let schema = json!({"type":"object","properties":{
        "mode":{"type":"boolean","default":false,"x-solidcraft-defaults":[
            {"when":{"file":"extension","eq":"smp"},"value":true}
        ]},
        "part":{"type":"string","default":"same"}
    }});
    let mut h = crate::scenario::Harness::new();
    let mut entry = importing_entry();
    entry.input_schema = schema.clone();
    h.app.plugin_menu.listed = vec![listed("sample", vec![entry])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.source = Some("part.smp".into());
    dialog.hook_values = Some(dialog_values(dialog));
    let submitted = dialog.hook_values.clone();
    assert_eq!(submitted, Some(json!({"mode":false,"part":"same"})));
    let file = solidcraft_engine::plugin::dialog::FileFacts {
        name: "part.smp".into(),
        extension: "smp".into(),
        size: 24,
        format: "sample.convert".into(),
        generation: dialog.file_generation,
    };
    let bound = solidcraft_engine::plugin::conditions::bind_file_conditions(&schema, Some(&file)).unwrap();
    let first =
        solidcraft_engine::plugin::dialog::apply_update(&bound, &json!({"fields":{"part":{"enum":["same","old"],"default":"same"}}})).unwrap();
    finish_import_fields(dialog, first);
    assert_eq!(dialog.hook_values, submitted, "displayed defaults were never submitted to this hook");
    assert_eq!(dialog_values(dialog), json!({"mode":true,"part":"same"}));
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err(), "Open waits for choices computed for mode=true");
    poll(&mut h.app);
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    assert!(dialog.file_job.is_some(), "poll queues the missing update");
    assert_eq!(dialog.hook_values, Some(json!({"mode":true,"part":"same"})));
    let second =
        solidcraft_engine::plugin::dialog::apply_update(&bound, &json!({"fields":{"part":{"enum":["same","new"],"default":"same"}}})).unwrap();
    finish_import_fields(dialog, second);
    assert_eq!(dialog.hook_values.as_ref(), Some(&dialog_values(dialog)));
    assert_eq!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).unwrap(), json!({"mode":true,"part":"same"}));
    poll(&mut h.app);
    assert!(h.app.plugin_menu.dialog().unwrap().file_job.is_none(), "unchanged values must not queue another update");
}

#[test]
fn dialog_hook_folder_defaults_do_not_grant_access_or_overwrite_a_browsed_folder() {
    use solidcraft_engine::plugin::dialog::apply;

    let mut h = hook_dialog_harness();
    let root = h.dir.join("hook-library");
    let other = h.dir.join("hook-other");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let schema = json!({"type":"object","properties":{
        "folder":{"type":"string","format":"directory","x-solidcraft-grant":"read"}
    }});
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    dialog.fields = form(&schema);
    dialog.hook.as_mut().unwrap().schema = schema.clone();
    let reply = json!({"folder":{"default":root}}).to_string();
    let update = apply(&schema, &json!({}), &Default::default(), Some(&reply), false).unwrap();
    assert!(apply_hook_reply(dialog, 0, update));
    assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["folder"], root.to_string_lossy().as_ref());
    assert!(dialog.folder_consent().unwrap().folders.is_empty(), "a hook default is not user consent");
    let id = dialog.id;
    apply_browsed_folder(&mut h.app, id, "folder", root.to_string_lossy().into_owned());
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let protected = std::collections::BTreeSet::from(["folder".into()]);
    let reply = json!({"folder":{"value":other}}).to_string();
    let update = apply(&schema, &hook_values(dialog.fields.as_ref().unwrap()), &protected, Some(&reply), false).unwrap();
    assert!(apply_hook_reply(dialog, 0, update));
    let consent = dialog.folder_consent().unwrap();
    assert_eq!(consent.folders.len(), 1);
    assert_eq!(consent.folders[0].folder, std::fs::canonicalize(&root).unwrap(), "the browsed value remains the granted root");
    for patch in [json!({"folder":{"visible":false}}), json!({"folder":{"enabled":false}})] {
        let reply = patch.to_string();
        let update = apply(&schema, &hook_values(dialog.fields.as_ref().unwrap()), &protected, Some(&reply), false).unwrap();
        assert!(apply_hook_reply(dialog, 0, update));
        assert!(dialog.folder_consent().unwrap().folders.is_empty(), "hook-hidden or disabled fields add no consent");
    }
}

#[test]
fn annotated_folder_fields_grant_only_edited_visible_values_for_the_internal_request() {
    let mut h = crate::scenario::Harness::new();
    let root = h.dir.join("library");
    let pasted = h.dir.join("pasted");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&pasted).unwrap();
    let mut command = entry("load", "read", json!([]));
    command.input_schema = json!({"type":"object","properties":{
        "use_library":{"type":"boolean","default":true},
        "folder":{"type":"string","title":"Library","format":"directory","default":root,
            "x-solidcraft-grant":"read","x-solidcraft-visible-when":{"field":"use_library","eq":true}}
    }});
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    h.app.services.pick_folder = Some(Box::new(|_| Box::pin(std::future::pending())));
    open_entry(&mut h.app, 0, 0);
    h.frames(2);
    let note = tr!(h.app, "ui.plugin_dialog_folder_read_once").to_owned();
    assert!(!h.widgets(&note).is_empty(), "the field explains the run-only read permission");
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_err(), "a default is not consent");
    let id = h.app.plugin_menu.dialog().unwrap().id;
    apply_browsed_folder(&mut h.app, id, "folder", root.to_string_lossy().into_owned());
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_ok(), "Browse consents even when it selects the default");
    h.frames(2);
    let editor = crate::scenario::handle_at("plugin_dialog:field:folder").expect("directory text editor is drawn");
    let browse = crate::scenario::handle_at("plugin_dialog:browse:folder").expect("Browse has a separate handle");
    assert_ne!(editor, browse);
    h.step(&json!({"click":{"handle":"plugin_dialog:field:folder"}})).unwrap();
    // Typed in the window: only the person picks the folder a run may read.
    let all = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    h.frame_with_modifiers(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }], all);
    h.frame_with_modifiers(vec![egui::Event::Text(pasted.to_string_lossy().into_owned())], egui::Modifiers::NONE);
    let consent = h.app.plugin_menu.dialog().unwrap().folder_consent().unwrap();
    assert_eq!(consent.folders[0].folder, std::fs::canonicalize(&pasted).unwrap());
    run(&mut h.app).unwrap();
    let request = h.app.control_held.back().unwrap();
    let serial = request.serial;
    assert_eq!(request.params["params"]["params"]["folder"], pasted.to_string_lossy().as_ref());
    assert!(request.params["params"].get("dialog_folders").is_none(), "consent is not a JSON parameter");
    assert!(take_folder_consent(&mut h.app, serial + 100).is_none());
    assert_eq!(take_folder_consent(&mut h.app, serial), Some(consent));
    assert!(take_folder_consent(&mut h.app, serial).is_none(), "one request consumes it");
    assert!(h.app.session.plugin_state.grants.is_empty() && h.app.preferences.plugin_grants.is_empty());
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    let fields = dialog.fields.as_mut().unwrap();
    fields.iter_mut().find(|(f, _)| f.key == "use_library").unwrap().1 = Input::Boolean(false);
    refresh_conditions(fields);
    assert!(dialog.folder_consent().unwrap().folders.is_empty(), "a hidden value adds no grant");
}

fn directory_intent_harness() -> crate::scenario::Harness {
    let mut h = crate::scenario::Harness::new();
    h.app.home.open = false;
    let mut command = entry("load", "read", json!([]));
    command.input_schema = json!({"type":"object","required":["folder"],"properties":{
        "folder":{"type":"string","format":"directory","x-solidcraft-grant":"read"}
    }});
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    h.app.plugin_menu.loaded = true;
    h.app.services.pick_folder = Some(Box::new(|_| Box::pin(std::future::pending())));
    open_entry(&mut h.app, 0, 0);
    h.frames(3);
    h
}

fn set_directory_intent(h: &mut crate::scenario::Harness, phase: &str, path: &std::path::Path) {
    let id = h.app.plugin_menu.dialog().unwrap().id;
    let key = format!("tool:plugin:{id}");
    let p = json!({
        "node":format!("{key}/plugin_field_folder"),
        "instance":{"module":key,"instance":id},
        "act":{"set":{"text":path.to_string_lossy()}},
        "phase":phase
    });
    let (tx, rx) = std::sync::mpsc::channel();
    h.app.post_module_intents(&h.ctx, &p, tx).unwrap();
    h.frames(2);
    assert_eq!(rx.try_recv().unwrap()["result"]["results"][0]["outcome"], "handled");
}

#[test]
fn directory_intent_never_grants_consent_for_a_fresh_field() {
    let mut h = directory_intent_harness();
    let path = h.dir.clone();
    set_directory_intent(&mut h, "commit", &path);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let (field, input) = &dialog.fields.as_ref().unwrap()[0];
    assert_eq!(*input, Input::Text(path.to_string_lossy().into_owned()));
    assert!(field.edited, "Commit still records the draft edit");
    assert!(dialog.folder_consent().unwrap().folders.is_empty());
    assert!(dialog.ready(&h.app).unwrap_err().contains("file path has no applicable folder grant"));
}

#[test]
fn directory_intent_revokes_browsed_consent_on_live_and_cancel_cannot_restore_it() {
    let mut h = directory_intent_harness();
    let chosen = h.dir.join("chosen");
    let other = h.dir.join("other");
    std::fs::create_dir(&chosen).unwrap();
    std::fs::create_dir(&other).unwrap();
    let id = h.app.plugin_menu.dialog().unwrap().id;
    apply_browsed_folder(&mut h.app, id, "folder", chosen.to_string_lossy().into_owned());
    h.frames(2);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let consent = dialog.folder_consent().unwrap();
    assert_eq!(consent.folders.len(), 1);
    assert_eq!(consent.folders[0].folder, std::fs::canonicalize(&chosen).unwrap());
    assert!(consent.folders[0].read && !consent.folders[0].write);
    assert!(dialog.ready(&h.app).is_ok());

    for (phase, expected) in [("live", &other), ("cancel", &chosen)] {
        set_directory_intent(&mut h, phase, &other);
        let dialog = h.app.plugin_menu.dialog().unwrap();
        assert_eq!(params(dialog.fields.as_ref().unwrap()).unwrap()["folder"], expected.to_string_lossy().as_ref());
        assert!(dialog.folder_consent().unwrap().folders.is_empty(), "{phase} cannot grant consent");
        assert!(dialog.ready(&h.app).unwrap_err().contains("file path has no applicable folder grant"));
    }

    h.step(&json!({"click":{"handle":"plugin_dialog:field:folder"}})).unwrap();
    // Typed in the window: only the person picks the folder a run may read.
    let all = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    h.frame_with_modifiers(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: all }], all);
    h.frame_with_modifiers(vec![egui::Event::Text(other.to_string_lossy().into_owned())], egui::Modifiers::NONE);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    let consent = dialog.folder_consent().unwrap();
    assert_eq!(consent.folders.len(), 1);
    assert_eq!(consent.folders[0].folder, std::fs::canonicalize(&other).unwrap());
    assert!(dialog.ready(&h.app).is_ok());
}

#[test]
fn stored_folder_values_need_actual_consent_and_file_refresh_keeps_a_chosen_folder() {
    let mut h = crate::scenario::Harness::new();
    let root = h.dir.join("stored-library");
    std::fs::create_dir_all(&root).unwrap();
    let schema = json!({"type":"object","properties":{
        "library":{"type":"string","format":"directory","x-solidcraft-grant":"read"}
    }});
    let mut command = entry("load", "read", json!([]));
    command.input_schema = schema.clone();
    h.app.plugin_menu.listed = vec![listed("files", vec![command])];
    h.app.plugin_menu.loaded = true;
    open_form(&mut h.app, "files", "load", &json!({"library":root})).unwrap();
    checked_prefill(&h.app);
    let dialog = h.app.plugin_menu.dialog().unwrap();
    assert!(dialog.fields.as_ref().unwrap()[0].0.edited, "stored input remains protected from hook defaults");
    assert!(dialog.folder_consent().unwrap().folders.is_empty(), "stored values do not grant read access");
    assert!(dialog.ready(&h.app).is_err());
    let id = dialog.id;
    apply_browsed_folder(&mut h.app, id, "library", root.to_string_lossy().into_owned());
    assert!(h.app.plugin_menu.dialog().unwrap().ready(&h.app).is_ok(), "choosing the same path supplies consent");
    h.app.plugin_menu.dialogs.clear();
    let mut importer = importing_entry();
    importer.input_schema = schema.clone();
    h.app.plugin_menu.listed = vec![listed("files", vec![importer])];
    open_entry(&mut h.app, 0, 0);
    let id = h.app.plugin_menu.dialog().unwrap().id;
    apply_browsed_folder(&mut h.app, id, "library", root.to_string_lossy().into_owned());
    let before = h.app.plugin_menu.dialog().unwrap().folder_consent().unwrap();
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    // A completed file-first form refresh rebuilds fields, retaining real user interaction.
    finish_import_fields(dialog, schema);
    assert_eq!(dialog.folder_consent().unwrap(), before);
}

#[test]
fn scoped_ui_file_import_keeps_its_caller_scope_when_submitted_from_a_normal_frame() {
    let mut h = crate::scenario::Harness::new();
    let root = h.dir.join("allowed");
    let folder = root.join("plugins/sample");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2"],"runtime":{
        "module":"sample.wasm","commands":[],"entries":[file_first_entry()]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("sample.wasm"), b"not executed by the dialog").unwrap();
    let path = root.join("part.smp").to_string_lossy().into_owned();
    std::fs::write(&path, b"header").unwrap();
    h.app.session.plugin_state.plugins_dir = Some(root.join("plugins"));
    let reply = h.call("ui.file", json!({"path":path,"allow_paths":[root]}));
    assert_eq!(reply["ok"], true, "{reply}");
    let id = h.app.plugin_menu.dialog().unwrap().id;
    // Join the facts worker without using frame timing; submit outside the caller's scope.
    let dialog = h.app.plugin_menu.dialogs.last_mut().unwrap();
    if let Some(job) = dialog.file_job.take() {
        let update = job.reply.recv().unwrap().unwrap();
        dialog.file = Some(update.file);
        dialog.fields = form(&update.schema);
        dialog.hook_values = Some(dialog_values(dialog));
    }
    assert!(solidcraft_engine::io::vfs::current_scope().is_none());
    h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
    h.app.pick_open_for(&["smp"], |_, _| {});
    run_dialog(&mut h.app, id).unwrap();
    let request = h.app.file_load.queued_requests().back().unwrap();
    assert_eq!(request.kind, crate::file_load::Kind::Open);
    assert_eq!(request.path, path);
    let scope = request.scope.as_ref().expect("the scoped ui.file authority survives the form");
    assert!(scope.check(&path).is_ok());
    let outside = h.dir.join("outside-caller-scope");
    std::fs::write(&outside, b"private").unwrap();
    assert!(scope.check(&outside.to_string_lossy()).is_err());
    h.app.file_load.cancel();
}

/// Every message the plugin dialog names is in the English catalog, so no button or line shows
/// its key instead of text (#22652).
#[test]
fn every_plugin_dialog_message_has_text() {
    crate::i18n::install();
    let mut missing: Vec<&str> =
        include_str!("plugin_menu.rs").split('"').filter(|s| s.starts_with("ui.plugin_dialog_") && solidcraft_ui_text::tr_by_id(s) == *s).collect();
    missing.sort_unstable();
    missing.dedup();
    assert!(missing.is_empty(), "no text for {missing:?}");
}

#[test]
fn entry_number_slider_annotation_requires_bounds_and_preserves_plain_fields() {
    let bounded = json!({"type":"number","minimum":0,"maximum":100,"default":20,"x-solidcraft-widget":"slider"});
    let (slider, input) = field("randomness", &bounded, true).unwrap();
    assert_eq!(slider.slider, Some((0.0, 100.0)));
    assert_eq!(input, Input::Number(20.0));
    let mut plain = bounded.clone();
    plain.as_object_mut().unwrap().remove(craft_plugin::WIDGET_KEY);
    assert_eq!(field("randomness", &plain, true).unwrap().0.slider, None);
    for missing in ["minimum", "maximum"] {
        let mut property = bounded.clone();
        property.as_object_mut().unwrap().remove(missing);
        assert_eq!(field("randomness", &property, true).unwrap().0.slider, None);
        let mut command = entry("texture", "edit", json!([]));
        command.input_schema = json!({"type":"object","properties":{"randomness":property}});
        let warnings = craft_plugin::widget_warnings(&[command]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("texture.randomness"));
        assert!(warnings[0].contains("minimum and maximum"));
    }
}

#[test]
fn entry_number_slider_uses_the_builtin_control() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_ui_intent::form::{Control, Element, Field as ToolField};

    struct Sliders(usize, bool);
    impl ToolBody for Sliders {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<ToolField<'_>>) {
            for field in fields {
                let Element::Control(Control::Slider { value, range, logarithmic, format, changed, .. }) = field.element else {
                    panic!("expected the built-in slider");
                };
                self.0 += 1;
                assert_eq!(range, 2.0..=8.0);
                assert!(!logarithmic);
                assert_eq!(format(4.0), "4");
                if self.1 {
                    *value = 6.0;
                    *changed = true;
                }
            }
        }
    }

    let app = SolveApp::new(Default::default(), Default::default());
    let plugin = listed("slider", Vec::new());
    for unit in [None, Some("mm"), Some("deg")] {
        let mut schema = json!({"type":"number","minimum":1,"maximum":9,"multipleOf":2,"x-solidcraft-widget":"slider"});
        if let Some(unit) = unit {
            schema["unit"] = json!(unit);
        }
        let (field, _) = field("n", &schema, true).unwrap();
        for mut input in [Input::Number(4.0), Input::Typed(String::new())] {
            let before = input.clone();
            let mut host = Sliders(0, false);
            assert!(!form_fields::describe_field(&app, &mut host, &plugin, &field, &mut input, Vec::new()).1);
            assert_eq!(input, before, "rendering alone does not supply a value");
            host.1 = true;
            assert!(form_fields::describe_field(&app, &mut host, &plugin, &field, &mut input, Vec::new()).1);
            assert_eq!(host.0, 2);
            assert_eq!(input, Input::Number(6.0));
        }
    }
}

#[test]
fn entry_number_slider_hides_conditionally_hidden_fields() {
    let ctx = crate::fonts::test_context();
    let app = SolveApp::new(Default::default(), Default::default());
    let plugin = listed("slider", Vec::new());
    let (mut field, mut input) =
        field("randomness", &json!({"type":"number","minimum":0,"maximum":100,"default":20,"x-solidcraft-widget":"slider"}), true).unwrap();
    field.visible = false;
    form_frame(&ctx, |ui| {
        let before = ui.min_rect();
        assert_eq!(form_fields::field_row(&app, ui, &plugin, &field, &mut input), (false, false, None));
        assert_eq!(ui.min_rect(), before, "a hidden slider must not allocate a row");
    });
    assert_eq!(input, Input::Number(20.0));
}

#[test]
fn entry_number_slider_multiple_grid_starts_at_zero() {
    // Multiples of two in [1, 9] are 2, 4, 6, 8, so the endpoints are 2 and 8.
    let (slider, _) = field("n", &json!({"type":"number","minimum":1,"maximum":9,"multipleOf":2,"x-solidcraft-widget":"slider"}), true).unwrap();
    assert_eq!(slider.slider, Some((2.0, 8.0)));
    assert!(params(&[(slider, Input::Number(2.0))]).is_ok());
    // No multiple of two lies between 0.1 and 0.9: retain the ordinary numeric editor.
    let (slider, _) = field("n", &json!({"type":"number","minimum":0.1,"maximum":0.9,"multipleOf":2,"x-solidcraft-widget":"slider"}), true).unwrap();
    assert_eq!(slider.slider, None);
}

#[test]
fn entry_number_slider_snaps_dragged_values_to_the_step() {
    use crate::dialogs::tool_body::{Picks, ToolBody};
    use solidcraft_ui_intent::form::{Control, Element, Field as ToolField};

    struct Drag;
    impl ToolBody for Drag {
        fn picks(&mut self, _: Picks<'_>) {}
        fn fields(&mut self, fields: Vec<ToolField<'_>>) {
            for field in fields {
                let Element::Control(Control::Slider { value, range, changed, .. }) = field.element else {
                    panic!("expected the built-in slider");
                };
                assert_eq!(range, 2.0..=8.0);
                *value = 4.37;
                *changed = true;
            }
        }
    }

    let app = SolveApp::new(Default::default(), Default::default());
    let plugin = listed("slider", Vec::new());
    let (field, _) = field("n", &json!({"type":"number","minimum":1,"maximum":9,"multipleOf":2,"x-solidcraft-widget":"slider"}), true).unwrap();
    for mut input in [Input::Number(6.0), Input::Typed(String::new())] {
        assert!(form_fields::describe_field(&app, &mut Drag, &plugin, &field, &mut input, Vec::new()).1);
        // round(4.37 / 2) * 2 = 4, within the permitted multiples 2, 4, 6, 8.
        assert_eq!(input, Input::Number(4.0));
        let values = params(&[(field.clone(), input)]).unwrap();
        assert_eq!(values["n"], json!(4.0));
    }
}

/// A plugin preview waits for its inputs to stand still on the clock the frames are drawn on, not
/// the wall clock (#34316): a scripted run settles in the same frames however loaded the machine
/// is, and an open plugin dialog at rest stops redrawing. On the wall clock the wait outlived the
/// harness's simulated second, so the dialog redrew every frame of it (21 frames at rest) and the
/// count varied with load.
#[test]
fn a_plugin_dialog_at_rest_stops_redrawing_on_the_frame_clock() {
    let mut form = entry("pocket", "edit", json!([]));
    form.input_schema = json!({"type":"object","properties":{"safe_z":{"type":"number","title":"Safe height","default":10,"unit":"mm"}}});
    let mut h = harness_after_plugin_scan();
    h.app.plugin_menu.listed = vec![listed("cam", vec![form])];
    h.app.plugin_menu.loaded = true;
    open_entry(&mut h.app, 0, 0);
    // The form previews, so the dialog first waits for its inputs to stand still: without that
    // wait the settle check below would pass with nothing to settle.
    let waiting = (0..6).filter(|_| {
        h.frame();
        h.app.preview.busy
    });
    assert!(waiting.count() > 0, "the plugin preview waits for its inputs to stand still");
    // Each frame waits for the preview worker's answer, so only the quiet wait counts.
    let busy = (0..30).take_while(|_| {
        h.frames_after_preview(1);
        h.app.preview.busy
    });
    assert!(busy.count() < 30, "the preview settles within 30 frames (0.5 s of frame time)");
    let rest = frames_at_rest_after_plugin_events(&mut h);
    assert!(rest <= 2, "{rest} frames drawn in a second at rest");
}

/// Several files for one `file_first` importer, dropped or handed over together, do not replace
/// each other's form, and a design opened with them does not take the form's tab.
#[test]
fn several_files_for_an_importer_form_are_none_of_them_dropped() {
    let root = solidcraft_engine::io::vfs::temp_dir().join(format!("sc-plugin-several-files-{}", std::process::id()));
    let folder = root.join("plugins/sample");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.2"],"runtime":{
        "module":"sample.wasm","commands":[],"entries":[file_first_entry()]}});
    std::fs::write(folder.join("plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("sample.wasm"), b"not a module").unwrap();
    let a = root.join("a.smp").to_string_lossy().into_owned();
    let b = root.join("b.smp").to_string_lossy().into_owned();
    let design = root.join("c.sc").to_string_lossy().into_owned();
    std::fs::write(&a, b"header").unwrap();
    std::fs::write(&b, b"header").unwrap();
    let mut saved = solidcraft_engine_app::session();
    saved.execute("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
    saved.execute("file.save", &json!({"path":design,"cache":false})).unwrap();
    let harness = || {
        let mut h = crate::scenario::Harness::new();
        h.app.session.plugin_state.plugins_dir = Some(root.join("plugins"));
        h
    };
    let settle = |h: &mut crate::scenario::Harness| {
        for _ in 0..1000 {
            h.frames(1);
            if h.app.file_load.idle() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the files did not finish loading");
    };

    for handed in [false, true] {
        let mut h = harness();
        let uid = h.app.session.uid;
        if handed {
            h.app.open_handed_files([(a.clone(), false), (b.clone(), false)]);
        } else {
            h.app.drop_paths(&[a.clone(), b.clone()]);
        }
        assert_eq!(h.app.plugin_menu.dialogs.len(), 1, "handed={handed}");
        let form = &h.app.plugin_menu.dialogs[0];
        assert_eq!((form.session, form.source.as_deref()), (uid, Some(a.as_str())), "handed={handed}: the first file keeps the form");
        // The second file goes to the importer without the form (here it is refused: no module).
        settle(&mut h);
        assert!(h.app.status.as_ref().is_some_and(|s| s.2), "handed={handed}: the second file was tried, {:?}", h.app.status);
    }
    // One file dropped on the open form still takes the other's place.
    let mut h = harness();
    h.app.drop_paths(std::slice::from_ref(&a));
    h.app.drop_paths(std::slice::from_ref(&b));
    assert_eq!(h.app.plugin_menu.dialog().unwrap().source.as_deref(), Some(b.as_str()));
    // A design among the files opens in a tab of its own, in either order.
    for paths in [[a.clone(), design.clone()], [design.clone(), a.clone()]] {
        let mut h = harness();
        h.app.drop_paths(&paths);
        settle(&mut h);
        assert_eq!(h.app.docs.count(), 2, "{paths:?}: {:?}", h.app.status);
        let form = h.app.plugin_menu.dialogs.first().expect("the form stays");
        let session = form.session;
        let open = h.app.session.uid == session || h.app.docs.background().any(|s| s.uid == session);
        assert!(open, "{paths:?}: the form's design is still open");
    }
    // With every tab taken, the form's Open still goes into its own blank design.
    let mut h = harness();
    while h.app.docs.count() < crate::documents::MAX_OPEN {
        crate::documents::new_tab(&mut h.app);
    }
    h.app.session.plugin_state.plugins_dir = Some(root.join("plugins"));
    h.app.drop_paths(std::slice::from_ref(&a));
    for _ in 0..1000 {
        if h.app.plugin_menu.dialog().is_some_and(|d| d.file.is_some()) {
            break;
        }
        h.frames(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let id = h.app.plugin_menu.dialog().unwrap().id;
    // An open picker holds file operations back, so the request can be seen waiting.
    h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
    h.app.pick_open_for(&["smp"], |_, _| {});
    run_dialog(&mut h.app, id).unwrap();
    assert_eq!(h.app.file_load.queued_requests().back().map(|r| r.path.as_str()), Some(a.as_str()), "{:?}", h.app.status);
    std::fs::remove_dir_all(root).unwrap();
}
