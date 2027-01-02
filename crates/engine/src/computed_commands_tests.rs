//! Prepared transactions preserve live state until accepted and reject stale sources.
use crate::Session;
use solidcraft_derive::json;
use std::sync::Arc;

fn commands() -> Vec<(String, serde_json::Value)> {
    vec![("solid.box".into(), json!({"length":2,"width":3,"height":4}))]
}

#[test]
fn acceptance_preserves_file_history_and_prepared_world_without_evaluation() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    session.path = Some("working.solidcraft".into());
    let saved = session.saved.clone();
    let checkpoint = session.checkpoint();
    let history = session.undo.len();
    let prepared = session.scratch().compute_commands(&commands(), None).unwrap();
    prepared.warm_meshes(|| true).unwrap();
    let world = prepared.computed.world_state().unwrap();
    let before = session.evaluations;
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.evaluations, before);
    assert_eq!(session.path.as_deref(), Some("working.solidcraft"));
    assert!(Arc::ptr_eq(&saved, &session.saved));
    assert_eq!(session.undo.len(), history + 1);
    assert!(Arc::ptr_eq(&world, &session.world_state().unwrap()));
    session.restore_checkpoint(checkpoint).unwrap();
    assert_eq!(session.undo.len(), history);
    assert_eq!(session.doc.features.len(), 1);
}

/// #42177 (review): what is hid while several commands compute is hid in the undo step of each, also
/// of one that an earlier command had changed the view before; what that one hid is there from its
/// own step on.
#[test]
fn a_hide_made_while_commands_computed_stays_in_each_undo_step() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    let history = session.undo.len();
    let mut prepared = session.scratch().compute_commands(&commands(), None).unwrap();
    prepared.computed.visibility.hidden_sketches.push(77);
    let (id, params) = commands().remove(0);
    prepared.execute_after(&id, &params).unwrap();
    session.visibility.hidden_origin.push("xy".into());
    session.visibility.hidden_sketches.push(5);
    session.accept_commands(prepared).unwrap();
    let steps: Vec<_> =
        session.undo.iter().skip(history).map(|s| (s.visibility.hidden_origin.clone(), s.visibility.hidden_sketches.clone())).collect();
    assert_eq!(steps, [(vec!["xy".to_owned()], vec![5]), (vec!["xy".to_owned()], vec![5, 77])]);
}

#[test]
fn checkpoint_restores_a_prepared_finish_without_putting_the_draft_in_document_undo() {
    let mut s = Session::default();
    let empty = s.checkpoint();
    s.execute("form.prototype.create", &json!({"primitive":"box","size":10,"segments":[1,1,1],"levels":1})).unwrap();
    s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-6,-5,-5]]})).unwrap();
    let edited = s.execute("form.prototype.inspect", &json!({})).unwrap();
    s.execute("form.prototype.undo", &json!({})).unwrap();
    let draft = s.execute("form.prototype.inspect", &json!({})).unwrap();
    let open = s.checkpoint();
    let before = s.doc.clone();

    let prepared = s.scratch().compute_commands(&[("form.prototype.commit".into(), json!({"tolerance":0.05}))], None).unwrap();
    s.accept_commands(prepared).unwrap();
    assert!(s.forms_prototype.is_none());
    assert_eq!(s.doc.features.len(), 1);
    s.restore_checkpoint(open).unwrap();
    assert!(Arc::ptr_eq(&s.doc, &before));
    assert!(s.undo.is_empty());
    assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap(), draft);
    s.execute("form.prototype.redo", &json!({})).unwrap();
    assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap()["points"], edited["points"]);

    let open = s.checkpoint();
    s.execute("file.new", &json!({})).unwrap();
    assert!(s.forms_prototype.is_none());
    s.restore_checkpoint(open).unwrap();
    assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap()["points"], edited["points"]);
    s.restore_checkpoint(empty).unwrap();
    assert!(s.forms_prototype.is_none());

    s.execute("form.prototype.create", &json!({"primitive":"box","size":10,"segments":[1,1,1],"levels":1})).unwrap();
    s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.forms_prototype.is_none());
    assert!(s.doc.features.is_empty());
}

#[test]
fn prepared_preview_includes_visibility_and_command_replies() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1,"body_name":"Hidden"})).unwrap();
    session.execute("browser.visibility", &json!({"items":["Hidden"],"visible":false})).unwrap();
    let history = session.undo.len();
    let document = session.doc.clone();
    let prepared = session.scratch().compute_commands(&commands(), None).unwrap();

    let preview = prepared.preview_visible_world().unwrap();
    assert!(preview.before.bodies.is_empty());
    assert_eq!(preview.after.bodies.len(), 1);
    assert_eq!(preview.replies.as_slice(), std::slice::from_ref(&prepared.steps[0].reply));
    assert!(prepared.changes_document());
    assert!(Arc::ptr_eq(&document, &session.doc));
    assert_eq!(session.undo.len(), history);
}

#[test]
fn an_equal_document_in_a_new_allocation_is_unchanged() {
    let session = Session::default();
    let mut prepared = session.scratch().compute_commands(&[], None).unwrap();
    prepared.computed.doc = Arc::new((*prepared.computed.doc).clone());
    assert!(!Arc::ptr_eq(&prepared.source.doc, &prepared.computed.doc));
    assert!(!prepared.changes_document());
}

#[test]
fn prepared_model_commands_preserve_live_sheet_focus_and_selection() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    session.execute("drawing.create", &json!({})).unwrap();
    let drawing = session.open_drawing.unwrap();
    let sheet = solidcraft_doc::ids::encode(session.doc.drawing(drawing).unwrap().sheets[0].id);
    let note = session.execute("drawing.note.add", &json!({"anchor":{"sheet":sheet},"at":[20,20],"content":"Selected note"})).unwrap();
    let note = solidcraft_doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
    session.model_focus = true;
    let prepared = session.scratch().compute_commands(&commands(), None).unwrap();
    session.model_focus = false;
    session.selection = vec![crate::Sel::Drawing { drawing, object: note }];
    let selection = session.selection.clone();
    assert!(prepared.is_current(&session), "picking in the focused Sheet does not change the Model worker's inputs");
    session.accept_commands(prepared).unwrap();
    assert!(!session.model_focus, "worker acceptance never restores its old focused domain");
    assert_eq!(session.selection, selection, "the focused Sheet keeps its current selection");
    assert_eq!(session.open_drawing, Some(drawing));
    assert_eq!(session.doc.features.len(), 2);
}

#[test]
fn prepared_model_commands_keep_authoring_and_selection_stale_guards_after_sheet_focus() {
    for change in 0..7 {
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        session.execute("drawing.create", &json!({})).unwrap();
        let drawing = session.open_drawing.unwrap();
        let sheet = solidcraft_doc::ids::encode(session.doc.drawing(drawing).unwrap().sheets[0].id);
        let note_params = json!({"anchor":{"sheet":sheet},"at":[20,20],"content":"Selected note"});
        let note = session.execute("drawing.note.add", &note_params).unwrap();
        let note = solidcraft_doc::ids::decode(note["note"].as_str().unwrap()).unwrap();
        let other = if change == 5 {
            let made = session.execute("drawing.create", &json!({"name":"Other drawing"})).unwrap();
            let other_drawing = session.open_drawing.unwrap();
            let other_note = session
                .execute("drawing.note.add", &json!({"anchor":{"sheet":made["sheets"][0]["id"]},"at":[20,20],"content":"Other selection"}))
                .unwrap();
            session.open_drawing = Some(drawing);
            Some((other_drawing, solidcraft_doc::ids::decode(other_note["note"].as_str().unwrap()).unwrap()))
        } else {
            None
        };
        session.model_focus = true;
        let mut batch = commands();
        if change == 4 {
            batch.push(("drawing.note.add".into(), note_params));
        }
        let prepared = session.scratch().compute_commands(&batch, None).unwrap();
        session.model_focus = false;
        session.selection = vec![crate::Sel::Drawing { drawing, object: note }];
        match change {
            0 => session.revision += 1,
            1 => session.model_focus = true,
            2 => session.selection.push(crate::Sel::Axis { name: "X".into(), feature: None }),
            3 => session.selection = vec![crate::Sel::Drawing { drawing, object: u64::MAX }],
            5 => {
                let (drawing, object) = other.unwrap();
                session.open_drawing = Some(drawing);
                session.selection = vec![crate::Sel::Drawing { drawing, object }];
            }
            6 => session.selection = vec![crate::Sel::Drawing { drawing: u64::MAX, object: note }],
            _ => {}
        }
        let document = session.doc.clone();
        let selection = session.selection.clone();
        let history = (session.undo.len(), session.redo.len());
        assert!(!prepared.is_current(&session), "case {change}");
        assert!(session.accept_commands(prepared).is_err(), "case {change}");
        assert!(Arc::ptr_eq(&document, &session.doc), "case {change}");
        assert_eq!(session.selection, selection, "case {change}");
        assert_eq!((session.undo.len(), session.redo.len()), history, "case {change}");
    }
}

#[test]
fn failure_discards_the_entire_batch() {
    let session = Session::default();
    let document = session.doc.clone();
    let mut batch = commands();
    batch.push(("solid.box".into(), json!({"length":-1})));
    assert!(session.scratch().compute_commands(&batch, None).is_err());
    assert!(Arc::ptr_eq(&document, &session.doc));
    assert!(session.undo.is_empty());
}

#[test]
fn revision_context_selection_and_replaced_document_reject_old_work() {
    for change in 0..5 {
        let mut session = Session::default();
        let prepared = session.scratch().compute_commands(&commands(), None).unwrap();
        match change {
            0 => session.revision += 1,
            1 => session.active_component = 17,
            2 => session.active_occurrence_path = Some(vec![1]),
            3 => session.selection.push(crate::Sel::Axis { name: "X".into(), feature: None }),
            _ => session = Session::default(),
        }
        let document = session.doc.clone();
        assert!(!prepared.is_current(&session));
        assert!(session.accept_commands(prepared).is_err());
        assert!(Arc::ptr_eq(&document, &session.doc));
        assert!(session.undo.is_empty());
    }
}

#[test]
fn view_invalidation_keeps_prepared_form_edits_current_across_tab_revision_jumps() {
    for offset in [0, 1_000] {
        let mut session = Session::default();
        session.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let command = ("form.prototype.set_vertices".into(), json!({"vertices":[0],"positions":[[-6,-5,5]]}));
        let prepared = session.scratch().compute_commands(&[command], None).unwrap();
        let document = session.doc.clone();
        let authoring = session.authoring_revision();
        session.refresh_display();
        let previous = session.revision + offset;
        session.invalidate_view(previous);
        assert!(session.revision > previous);
        assert_eq!(session.authoring_revision(), authoring);
        assert!(Arc::ptr_eq(&document, &session.doc));
        assert!(prepared.is_current(&session));
        session.accept_commands(prepared).unwrap();
        assert_eq!(session.authoring_revision(), authoring, "adopting a transient Form edit must not invent a document/model change");
        assert_eq!(session.execute("form.prototype.inspect", &json!({})).unwrap()["undo"], 1);
        assert_eq!(session.forms_prototype.as_ref().unwrap().cage.points[0], solidcraft_kernel::api::record::Vec3::new(-6., -5., 5.));
    }
}

#[test]
fn acceptance_keeps_the_computed_authoring_revision_after_a_large_display_jump() {
    let mut session = Session::default();
    session.refresh_display();
    let original = session.authoring_revision();
    let prepared = session.scratch().compute_commands(&commands(), None).unwrap();
    let expected = prepared.computed.authoring_revision();
    assert!(expected > original, "the prepared box really changed the document/model");
    session.invalidate_view(session.revision + 100_000);
    assert_eq!(session.authoring_revision(), original);
    assert!(prepared.is_current(&session));
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.authoring_revision(), expected, "revision and display-only increments must be adopted as one history");
    let previous = session.revision;
    session.invalidate_view(previous + 100_000);
    assert_eq!(session.authoring_revision(), expected);
    assert_eq!(session.doc.features.len(), 1);
}

#[test]
fn view_invalidation_does_not_hide_authored_source_context_or_support_changes() {
    for change in 0..9 {
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Support"})).unwrap();
        let primitive = json!({"size":10,"segments":[1,1,1],"levels":1});
        session.execute("form.prototype.create", &primitive).unwrap();
        let command = ("form.prototype.set_vertices".into(), json!({"vertices":[0],"positions":[[-6,-5,5]]}));
        let prepared = session.scratch().compute_commands(&[command], None).unwrap();
        let authoring = session.authoring_revision();
        session.invalidate_view(session.revision + 1_000);
        assert_eq!(session.authoring_revision(), authoring);
        assert!(prepared.is_current(&session));
        match change {
            0 => {
                session.execute("parameters.add", &json!({"name":"changed","expression":"2 mm"})).unwrap();
            }
            1 => {
                session.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-7,-5,5]]})).unwrap();
            }
            2 => {
                session.execute("form.prototype.close", &json!({})).unwrap();
                session.execute("form.prototype.create", &primitive).unwrap();
            }
            3 => session.active_component = 17,
            4 => session.active_occurrence_path = Some(vec![1]),
            5 => session.selection.push(crate::Sel::Axis { name: "X".into(), feature: None }),
            6 => {
                session.pending_moves.insert(
                    41,
                    crate::doc::rigid(
                        solidcraft_kernel::api::record::Vec3::X,
                        solidcraft_kernel::api::record::Vec3::ZERO,
                        solidcraft_kernel::api::record::Vec3::Z,
                        0.0,
                    ),
                );
            }
            7 => {
                let document = session.doc.clone();
                session.refresh();
                assert!(Arc::ptr_eq(&document, &session.doc));
                assert!(session.authoring_revision() > authoring, "a model refresh is not display-only");
            }
            _ => {
                let crate::doc::FeatureKind::Box { height, .. } = &mut session.doc_mut().features[0].kind else { panic!("expected support box") };
                *height = "8 mm".into();
                session.refresh();
            }
        }
        let document = session.doc.clone();
        let draft = session.forms_prototype.as_ref().unwrap().definition();
        assert!(!prepared.is_current(&session), "source change {change} must refuse old work");
        assert!(session.accept_commands(prepared).is_err());
        assert!(Arc::ptr_eq(&document, &session.doc));
        assert_eq!(session.forms_prototype.as_ref().unwrap().definition(), draft);
    }
}

#[test]
fn prepared_form_commands_reject_an_identical_replacement_draft() {
    let mut session = Session::default();
    let primitive = json!({"size":10,"segments":[1,1,1],"levels":1});
    session.execute("form.prototype.create", &primitive).unwrap();
    let edit = ("form.prototype.set_vertices".into(), json!({"vertices":[0],"positions":[[-6,-5,-5]]}));
    let prepared = session.scratch().compute_commands(&[edit], None).unwrap();
    assert!(prepared.is_current(&session));
    let original = session.execute("form.prototype.inspect", &json!({})).unwrap();

    session.execute("form.prototype.close", &json!({})).unwrap();
    session.execute("form.prototype.create", &primitive).unwrap();
    assert_eq!(session.execute("form.prototype.inspect", &json!({})).unwrap(), original);
    assert!(session.accept_commands(prepared).is_err());
    assert_eq!(session.execute("form.prototype.inspect", &json!({})).unwrap(), original);
}

#[test]
fn editor_marker_restoration_reuses_the_pinned_model_with_an_empty_cache() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    let world = session.world_state().unwrap();
    let original = session.scratch();
    session.execute("timeline.roll_to", &json!({"position":0})).unwrap();
    let source = session.scratch();
    *session.model.cache.lock().unwrap() = Default::default();
    let prepared = session.scratch().compute_editor_commands(&[], &source, original).unwrap();
    assert_eq!(prepared.computed.evaluations, 0, "restoring the marker must never evaluate the old suffix");
    assert!(Arc::ptr_eq(&world, &prepared.computed.world_state().unwrap()));
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.doc.marker, None);
}

#[test]
fn an_editor_cannot_take_a_pinned_model_from_another_document() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    session.execute("timeline.roll_to", &json!({"position":0})).unwrap();
    let source = session.scratch();
    let document = session.doc.clone();
    assert!(session.scratch().compute_editor_commands(&[], &source, Session::default()).is_err());
    assert!(Arc::ptr_eq(&document, &session.doc));
}

fn extrusion_editor() -> (Session, Session, Session, Vec<(String, serde_json::Value)>) {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"corner":[-10,0,0],"length":2,"width":3,"height":4,"body_name":"Other"})).unwrap();
    let sketch = session.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[30,20]})).unwrap();
    session.execute("sketch.finish", &json!({})).unwrap();
    let feature = session.execute("solid.extrude", &json!({"distance":10,"operation":"new"})).unwrap()["feature"].as_u64().unwrap();
    let original = session.scratch();
    // The UI's temporary rollback does not create an undo step.
    let undo = std::mem::take(&mut session.undo);
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.undo = undo;
    let source = session.scratch();
    let commands = vec![(
        "timeline.redefine".into(),
        json!({"feature":feature,"command":"solid.extrude","params":{"sketch":sketch,"profiles":"all","distance":20,"operation":"new"}}),
    )];
    (session, source, original, commands)
}

/// A joined Pattern the editor's rollback takes past the marker records its pieces (#40123),
/// which is no change to the design: OK on the Pattern, or on a feature before it, is applied.
#[test]
fn editor_ok_applies_when_the_rollback_passes_a_joined_pattern() {
    for (kind, params) in [
        ("solid.pattern.rectangular", json!({"bodies":["Body1"],"dir1":[1,0,0],"count1":2,"spacing1":10,"join":true})),
        ("solid.pattern.circular", json!({"bodies":["Body1"],"axis":"Z","count":2,"join":true})),
    ] {
        for edited in ["the box", "the pattern"] {
            let mut session = Session::default();
            let block = session.execute("solid.box", &json!({"corner":[0,0,0],"length":10,"width":4,"height":2})).unwrap()["feature"].clone();
            let pattern = session.execute(kind, &params).unwrap()["feature"].clone();
            let original = session.scratch();
            let undo = std::mem::take(&mut session.undo);
            session.execute("timeline.roll_to", &json!({"position": if edited == "the box" { 0 } else { 1 }})).unwrap();
            session.undo = undo;
            let source = session.scratch();
            let command = if edited == "the box" {
                let params = json!({"corner":[0,0,0],"length":10,"width":4,"height":4});
                json!({"feature":block,"command":"solid.box","params":params})
            } else {
                let mut params = params.clone();
                params["join"] = json!(true);
                json!({"feature":pattern,"command":kind,"params":params})
            };
            let prepared = session.scratch().compute_editor_commands(&[("timeline.redefine".into(), command)], &source, original);
            session.accept_commands(prepared.unwrap_or_else(|e| panic!("{kind}, {edited}: {e}"))).unwrap();
            // Two 10 x 4 x 2 boxes joined; twice as tall once the box is.
            assert_editor_volume(&mut session, if edited == "the box" { 320.0 } else { 160.0 });
        }
    }
}

fn assert_editor_volume(session: &mut Session, volume: f64) {
    assert_eq!(session.doc.marker, None, "visibility history must not restore the editor's temporary rollback");
    let actual = session.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((actual - volume).abs() < 1e-6, "expected {volume}, got {actual}");
}

#[test]
fn unchanged_redefine_preserves_redo_of_an_equivalent_distance_expression() {
    for pinned in [false, true] {
        let (mut session, source, original, mut commands) = extrusion_editor();
        let history = session.undo.len();
        let before = original.doc.clone();
        commands[0].1["params"]["distance"] = json!("5 mm + 5 mm");
        let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
        session.accept_commands(prepared).unwrap();
        let edited = session.doc.clone();
        let crate::doc::FeatureKind::Extrude { extent, .. } = &edited.features.last().unwrap().kind else { panic!("extrude") };
        assert_eq!(extent.distance.to_string(), "5 mm + 5 mm");
        assert_eq!(session.undo.len(), history + 1);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(session.doc, before);

        // Reopen as the UI does, keeping both stacks across the temporary rollback.
        let original = session.scratch();
        let undo = std::mem::take(&mut session.undo);
        let redo = std::mem::take(&mut session.redo);
        session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
        session.undo = undo;
        session.redo = redo;
        commands[0].1["params"]["distance"] = json!(10);
        let prepared = if pinned {
            session.scratch().compute_editor_commands(&commands, &session.scratch(), original)
        } else {
            session.scratch().compute_commands(&commands, Some(original.doc.marker))
        };
        session.accept_commands(prepared.unwrap()).unwrap();
        assert_eq!(session.doc, before);
        assert_eq!((session.undo.len(), session.redo.len()), (history, 1));
        session.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(session.doc, edited);
    }
}

#[test]
fn editor_visibility_changes_allow_apply_and_preserve_separate_undo_steps() {
    for params in [
        json!({"items":["Other"],"visible":false}),
        json!({"items":["XY"],"visible":false}),
        json!({"items":["Sketch1"],"visible":false}),
        json!({"tree_folders":["c0/bodies"],"visible":false}),
    ] {
        let (mut session, source, original, commands) = extrusion_editor();
        let shown = session.visibility.clone();
        let history = session.undo.len();
        session.execute("browser.visibility", &params).unwrap();
        let hidden = session.visibility.clone();
        assert_ne!(hidden, shown, "{params}");
        assert!(Arc::ptr_eq(&source.doc, &session.doc));
        let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
        session.accept_commands(prepared).unwrap();
        assert_eq!(session.undo.len(), history + 2, "hide and edit are separate undo steps");
        assert_eq!(session.visibility, hidden);
        assert_editor_volume(&mut session, 12024.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(session.visibility, hidden);
        assert_editor_volume(&mut session, 6024.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(session.visibility, shown);
        assert_editor_volume(&mut session, 6024.0);
        session.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(session.visibility, hidden);
        assert_editor_volume(&mut session, 6024.0);
        session.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(session.visibility, hidden);
        assert_editor_volume(&mut session, 12024.0);
    }
}

/// The commands of one OK folded into one undo step (Move/Copy, with a new name too) go back to the
/// design as it was before the editor rolled History to its feature, not to the rolled back one. A
/// parameter added while the editor was open stays.
#[test]
fn one_undo_of_an_editors_folded_commands_puts_the_history_marker_back() {
    for parameter in [false, true] {
        let (mut session, source, original, mut commands) = extrusion_editor();
        let feature = commands[0].1["feature"].clone();
        let name = |session: &Session| session.doc.features.last().unwrap().name.clone();
        let named = name(&session);
        commands.push(("timeline.rename".into(), json!({"feature": feature, "name": "Block"})));
        if parameter {
            session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
        }
        let history = session.undo.len();
        let mut prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
        prepared.coalesce_undo("Edit");
        session.accept_commands(prepared).unwrap();
        assert_eq!((session.undo.len(), name(&session).as_str()), (history + 1, "Block"));
        assert_eq!(session.undo.last().map(|step| (step.label.as_str(), step.steps)), Some(("Edit", 2)));
        assert_editor_volume(&mut session, 12024.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(name(&session), named);
        assert_editor_volume(&mut session, 6024.0);
        assert_eq!(session.doc.params.iter().any(|param| param.name == "len"), parameter);
        session.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(name(&session), "Block");
        assert_editor_volume(&mut session, 12024.0);
    }
}

/// A section, an analysis or the selection changed while an editor is open changes only what is
/// shown: OK still applies the edit and Cancel puts the design back (#10687).
#[test]
fn editor_display_changes_allow_apply_and_cancel() {
    let cases: [&[(&str, serde_json::Value)]; 5] = [
        &[("inspect.section", json!({"plane":"XZ","offset":1}))],
        &[("inspect.section", json!({"plane":"XZ","offset":1})), ("inspect.section", json!({"clear":true}))],
        &[("inspect.zebra", json!({"stripes":14.5}))],
        &[("select.set", json!({"items":[{"type":"body","name":"Other"}]}))],
        &[("select.clear", json!({}))],
    ];
    for display in cases {
        let (mut session, source, original, commands) = extrusion_editor();
        for (id, params) in display {
            session.execute(id, params).unwrap();
        }
        let prepared =
            session.scratch().compute_editor_commands(&commands, &source, original).unwrap_or_else(|e| panic!("OK after {display:?}: {e}"));
        session.accept_commands(prepared).unwrap();
        assert_editor_volume(&mut session, 12024.0);
        let (mut session, source, original, _) = extrusion_editor();
        for (id, params) in display {
            session.execute(id, params).unwrap();
        }
        session.restore_editor(&source, original).unwrap_or_else(|e| panic!("Cancel after {display:?}: {e}"));
        assert_editor_volume(&mut session, 6024.0);
    }
}

/// #9223: a parameter added while the feature editor is open is part of the edit the user is
/// making, not an outside change: the editor's OK applies the edit and the design keeps the
/// parameter the edit uses.
#[test]
fn a_parameter_added_while_the_editor_is_open_keeps_the_edit() {
    let (mut session, source, original, commands) = extrusion_editor();
    // The edited feature's distance is driven by the parameter the user is about to add.
    let mut commands = commands;
    commands[0].1["params"]["distance"] = json!("len");
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    let prepared = session
        .scratch()
        .compute_editor_commands(&commands, &source, original)
        .unwrap_or_else(|error| panic!("the editor refused the edit: {error}"));
    session.accept_commands(prepared).unwrap();
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "the design keeps the parameter");
    let feature = session.doc.features.last().unwrap();
    let solidcraft_doc::FeatureKind::Extrude { extent, .. } = &feature.kind else {
        panic!("the edited feature is the extrude");
    };
    assert_eq!(extent.distance.as_str(), "len", "the feature's distance is the parameter");
    assert_editor_volume(&mut session, 12024.0);
}

/// #9223: a parameter added while the feature editor is open is not part of the edit the
/// editor is cancelling either: Cancel rolls the editor's rollback back and the design keeps
/// the parameter.
#[test]
fn cancelling_after_a_parameter_was_added_keeps_the_parameter() {
    let (mut session, source, original, _commands) = extrusion_editor();
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "the design keeps the parameter");
    assert_editor_volume(&mut session, 6024.0);
}

/// #9223: a redo step holds the parameters the design had when the step was taken, which a later
/// undo can take away again. The editor's Cancel rewrites the step with the design's own state,
/// so a later Redo restores the design and not the editor's temporary rollback.
#[test]
fn a_redo_after_an_undone_parameter_restores_the_designs_own_state() {
    let (mut session, source, original, _commands) = extrusion_editor();
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    session.execute("parameters.add", &json!({"name": "width", "expression": "5 mm"})).unwrap();
    // Undoing the second parameter takes it away: the redo step holds both of them.
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(!session.doc.params.iter().any(|param| param.name == "width"), "undoing the parameter takes it away");
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert_editor_volume(&mut session, 6024.0);
    // The redo brings the parameter back, and the design with it: the design's own timeline, not
    // the editor's temporary rollback.
    session.execute("edit.redo", &json!({})).unwrap();
    assert!(session.doc.params.iter().any(|param| param.name == "width"), "the redo brings the parameter back");
    assert_editor_volume(&mut session, 6024.0);
}

/// A design with three features, a feature editor open at the middle of them: the user rolled the
/// marker back and forward again before the editor opened, and each of those rolls is an undoable
/// step of its own.
fn rolled_editor() -> (Session, Session, Session) {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    // The user's own rolls: each one saves the design it started from as an undo step.
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.execute("timeline.roll_to", &json!({})).unwrap();
    let original = session.scratch();
    // The editor opens at the middle, the way the window opens it: the temporary rollback does
    // not create an undo step.
    let undo = std::mem::take(&mut session.undo);
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.undo = undo;
    let source = session.scratch();
    (session, source, original)
}

/// #9223: a step the user made before the editor opened is the user's own. The editor's Cancel
/// rewrites only the steps the editor session recorded, so undoing returns to the position the
/// user rolled to, and not to the end of the design.
#[test]
fn a_users_own_rollback_step_survives_an_editors_cancel() {
    let (mut session, source, original) = rolled_editor();
    // A parameter added while the editor is open is not part of the edit being cancelled.
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    // Undoing the parameter takes it away.
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(!session.doc.params.iter().any(|param| param.name == "len"), "undoing the parameter takes it away");
    // Undoing again returns to the step the user made: the design rolled back to the middle.
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.doc.marker, Some(2), "undoing returns to the position the user rolled to");
}

/// #9223: the parameters the design gained while the feature editor was open are not part of
/// the editor's edit: the history keeps them, so undoing a visibility change made while the
/// editor was open does not take the parameter away.
#[test]
fn undoing_a_visibility_change_keeps_the_parameter_the_design_gained() {
    let (mut session, source, original, commands) = extrusion_editor();
    let mut commands = commands;
    commands[0].1["params"]["distance"] = json!("len");
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    session.execute("browser.visibility", &json!({"items": ["Other"], "visible": false})).unwrap();
    let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
    session.accept_commands(prepared).unwrap();
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "the design keeps the parameter");
    assert_editor_volume(&mut session, 12024.0);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 6024.0);
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "undoing the edit keeps the parameter");
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 6024.0);
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "undoing the visibility change keeps the parameter");
    session.execute("edit.undo", &json!({})).unwrap();
    assert!(!session.doc.params.iter().any(|param| param.name == "len"), "undoing the parameter takes it away");
    assert_editor_volume(&mut session, 6024.0);
}

/// #9223: the edit is computed on the design as it was when the editor was opened, with the
/// parameters it gained since: the poses the editor's rollback solved are not the design's.
#[test]
fn a_parameter_added_while_the_editor_is_open_keeps_the_designs_poses() {
    let mut session = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        session.execute("component.activate", &json!({"component": "root"})).unwrap();
        session.execute("component.create", &json!({"name": name})).unwrap();
        session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    let component = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
    let occurrence = |s: &Session, name: &str| {
        let component = component(s, name);
        s.doc.occurrences.iter().find(|o| o.component == component).cloned().unwrap()
    };
    session.execute("occurrence.ground", &json!({"occurrence": occurrence(&session, "A").id, "grounded": true})).unwrap();
    session
        .execute("joint.create", &json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": 5, "name": "Seat"}))
        .unwrap();
    let seated = occurrence(&session, "B").transform;
    session.execute("component.activate", &json!({"component": "A"})).unwrap();
    let a = component(&session, "A");
    let body = session.model.state().bodies.iter().find(|b| b.component == a).map(|b| b.name.clone()).unwrap();
    session.execute("solid.move", &json!({"bodies": [body], "translate": [30, 0, 0]})).unwrap();
    let moved = occurrence(&session, "B").transform;
    assert_ne!(moved, seated, "B follows the box it is seated on");
    let original = session.scratch();
    session.execute("timeline.roll_to", &json!({"position": 2})).unwrap();
    let source = session.scratch();
    assert_eq!(occurrence(&session, "B").transform, seated, "before the move, B sits where the box was");
    session.execute("parameters.add", &json!({"name": "len", "expression": "20 mm"})).unwrap();
    let prepared = session.scratch().compute_editor_commands(&[], &source, original).unwrap();
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.doc.marker, None);
    assert!(session.doc.params.iter().any(|param| param.name == "len"), "the design keeps the parameter");
    assert_eq!(occurrence(&session, "B").transform, moved, "the design keeps the pose it had when the editor opened");
}

/// A block of 2 x 3 x 4 = 24 mm3, a 30 x 20 mm sketch extruded by the parameter `thickness`
/// (10 mm) and a 1 mm3 cube after it, with the extrude's editor open. The whole design is
/// 24 + 600 x thickness + 1 mm3: 6025 at 10 mm. The commands make the distance `thickness * 2`.
fn parameter_editor() -> (Session, Session, Session, Vec<(String, serde_json::Value)>) {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"corner":[-10,0,0],"length":2,"width":3,"height":4,"body_name":"Other"})).unwrap();
    session.execute("parameters.add", &json!({"name":"thickness","expression":"10 mm"})).unwrap();
    session.execute("parameters.add", &json!({"name":"spare","expression":"3 mm"})).unwrap();
    let sketch = session.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
    session.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[30,20]})).unwrap();
    session.execute("sketch.finish", &json!({})).unwrap();
    let feature = session.execute("solid.extrude", &json!({"distance":"thickness","operation":"new"})).unwrap()["feature"].as_u64().unwrap();
    session.execute("solid.box", &json!({"corner":[-20,0,0],"length":1,"width":1,"height":1})).unwrap();
    assert_editor_volume(&mut session, 6025.0);
    let original = session.scratch();
    // The UI's temporary rollback does not create an undo step.
    let undo = std::mem::take(&mut session.undo);
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.undo = undo;
    let source = session.scratch();
    let commands = vec![(
        "timeline.redefine".into(),
        json!({"feature":feature,"command":"solid.extrude","params":{"sketch":sketch,"profiles":"all","distance":"thickness * 2","operation":"new"}}),
    )];
    (session, source, original, commands)
}

fn parameter(session: &Session, name: &str) -> Option<String> {
    session.doc.params.iter().find(|param| param.name == name).map(|param| param.expr.clone())
}

/// #38464: a parameter given another value while the feature editor is open is the user's edit
/// outside the editor. OK applies the feature edit with the new value and brings the later
/// features back; Undo takes back the feature edit first, then the value.
#[test]
fn a_parameter_value_changed_while_the_editor_is_open_keeps_the_edit() {
    for change in [json!({"name":"thickness","expression":"15 mm"}), json!({"changes":{"thickness":"15 mm"}})] {
        let (mut session, source, original, commands) = parameter_editor();
        let history = session.undo.len();
        session.execute("parameters.change", &change).unwrap();
        let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap_or_else(|error| panic!("{change}: {error}"));
        session.accept_commands(prepared).unwrap();
        assert_eq!(session.undo.len(), history + 2, "the value and the feature edit are separate undo steps");
        // 24 + 600 x 30 + 1.
        assert_editor_volume(&mut session, 18025.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(parameter(&session, "thickness").as_deref(), Some("15 mm"), "undoing the edit keeps the new value");
        // 24 + 600 x 15 + 1.
        assert_editor_volume(&mut session, 9025.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(parameter(&session, "thickness").as_deref(), Some("10 mm"));
        assert_editor_volume(&mut session, 6025.0);
        session.execute("edit.redo", &json!({})).unwrap();
        assert_editor_volume(&mut session, 9025.0);
        session.execute("edit.redo", &json!({})).unwrap();
        assert_editor_volume(&mut session, 18025.0);
    }
}

/// #38464: Cancel leaves the parameter with its new value and brings the later features back with
/// it. Each value set meanwhile, and a hide between them, stays an undo step of the whole design.
#[test]
fn cancelling_after_a_parameter_value_changed_keeps_the_value() {
    let (mut session, source, original, _commands) = parameter_editor();
    let shown = session.visibility.clone();
    session.execute("parameters.change", &json!({"name":"thickness","expression":"12 mm"})).unwrap();
    session.execute("browser.visibility", &json!({"items":["XY"],"visible":false})).unwrap();
    let hidden = session.visibility.clone();
    session.execute("parameters.change", &json!({"name":"thickness","expression":"15 mm"})).unwrap();
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert_eq!(parameter(&session, "thickness").as_deref(), Some("15 mm"), "Cancel does not take the value back");
    assert_editor_volume(&mut session, 9025.0);
    session.execute("edit.undo", &json!({})).unwrap();
    // 24 + 600 x 12 + 1.
    assert_editor_volume(&mut session, 7225.0);
    assert_eq!(session.visibility, hidden);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 7225.0);
    assert_eq!(session.visibility, shown);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 6025.0);
    for volume in [7225.0, 7225.0, 9025.0] {
        session.execute("edit.redo", &json!({})).unwrap();
        assert_editor_volume(&mut session, volume);
    }
}

/// #38464: what else the parameters list does to a parameter (a name, a comment, deleting one
/// nothing uses) keeps the editor working too. An edit that still names a parameter by its old
/// name is refused as any unknown name is, and the editor can still be cancelled.
#[test]
fn a_parameter_renamed_commented_or_deleted_while_the_editor_is_open_keeps_the_editor() {
    let (mut session, source, original, mut commands) = parameter_editor();
    session.execute("parameters.rename", &json!({"name":"thickness","new_name":"depth"})).unwrap();
    session.execute("parameters.comment", &json!({"name":"depth","comment":"plate"})).unwrap();
    session.execute("parameters.delete", &json!({"name":"spare"})).unwrap();
    let live = session.doc.clone();
    let refused = session.scratch().compute_editor_commands(&commands, &source, original.scratch());
    let why = refused.err().map(|error| error.to_string()).unwrap_or_default();
    assert!(why.contains("thickness"), "the old name is refused: {why:?}");
    assert!(Arc::ptr_eq(&session.doc, &live));
    // The same edit by the new name goes through.
    commands[0].1["params"]["distance"] = json!("depth * 2");
    let prepared = session.scratch().compute_editor_commands(&commands, &source, original.scratch()).unwrap();
    // 24 + 600 x 20 + 1.
    let volume = prepared.computed.scratch().execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 12025.0).abs() < 1e-6, "{volume}");
    drop(prepared);
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert_editor_volume(&mut session, 6025.0);
    assert_eq!(parameter(&session, "depth").as_deref(), Some("10 mm"));
    assert_eq!(parameter(&session, "spare"), None);
    for _ in 0..3 {
        session.execute("edit.undo", &json!({})).unwrap();
        assert_editor_volume(&mut session, 6025.0);
    }
    assert_eq!(parameter(&session, "thickness").as_deref(), Some("10 mm"));
    assert_eq!(parameter(&session, "spare").as_deref(), Some("3 mm"));
}

/// #38464: a value the edited feature cannot be built with does not hold the editor open. Cancel
/// brings the later features back with the feature failing, as the value would without the
/// editor, and OK with a distance that works mends it.
#[test]
fn a_parameter_value_that_fails_the_edited_feature_still_closes_the_editor() {
    let (mut session, source, original, mut commands) = parameter_editor();
    let feature = commands[0].1["feature"].as_u64().unwrap();
    session.execute("parameters.change", &json!({"name":"thickness","expression":"0 mm"})).unwrap();
    commands[0].1["params"]["distance"] = json!("20 mm");
    let prepared = session.scratch().compute_editor_commands(&commands, &source, original.scratch()).unwrap();
    // 24 + 600 x 20 + 1.
    let volume = prepared.computed.scratch().execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap();
    assert!((volume - 12025.0).abs() < 1e-6, "{volume}");
    drop(prepared);
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert!(session.model.result(feature).unwrap().error.is_some(), "the extrude of 0 mm fails");
    // The two boxes only: 24 + 1.
    assert_editor_volume(&mut session, 25.0);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 6025.0);
}

/// #38464: a value undone while the editor is open leaves the design as the editor found it, and
/// Redo after the Cancel brings the value back to the whole design.
#[test]
fn a_parameter_value_undone_while_the_editor_is_open_allows_cancel() {
    let (mut session, source, original, _commands) = parameter_editor();
    session.execute("parameters.change", &json!({"name":"thickness","expression":"15 mm"})).unwrap();
    session.execute("edit.undo", &json!({})).unwrap();
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    assert_editor_volume(&mut session, 6025.0);
    session.execute("edit.redo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 9025.0);
}

/// #38464: a value the parameter cannot take, or the one it already has, leaves the design as it
/// was: no undo step, and OK and Cancel close the editor as if nothing had been typed.
#[test]
fn a_refused_or_unchanged_parameter_value_keeps_the_editor() {
    for (value, accepted) in [("5 deg", false), ("10 mm", true)] {
        for ok in [true, false] {
            let (mut session, source, original, commands) = parameter_editor();
            let history = session.undo.len();
            let changed = session.execute("parameters.change", &json!({"name":"thickness","expression":value}));
            assert_eq!(changed.is_ok(), accepted, "{value}");
            assert!(Arc::ptr_eq(&session.doc, &source.doc), "{value} leaves the design as it was");
            assert!(!session.same_document_context(&source), "{value} evaluated the design again, which is what closed the editor off");
            assert_eq!(session.undo.len(), history);
            if ok {
                let prepared =
                    session.scratch().compute_editor_commands(&commands, &source, original).unwrap_or_else(|e| panic!("OK after {value}: {e}"));
                session.accept_commands(prepared).unwrap();
                // 24 + 600 x 20 + 1.
                assert_editor_volume(&mut session, 12025.0);
                session.execute("edit.undo", &json!({})).unwrap();
            } else {
                session.restore_editor(&source, original).unwrap_or_else(|e| panic!("Cancel after {value}: {e}"));
            }
            assert_eq!(session.undo.len(), history);
            assert_editor_volume(&mut session, 6025.0);
        }
    }
}

/// #38464: the edited feature's own input can be changed in the parameters list too. OK applies
/// what the editor shows, over the list's value; Cancel keeps the list's value.
#[test]
fn the_edited_features_own_input_changed_in_the_list_gives_way_to_ok_only() {
    for ok in [true, false] {
        let (mut session, source, original, mut commands) = parameter_editor();
        let (input, ..) = session.doc.all_param_exprs().into_iter().find(|(_, expression, _)| expression == "thickness").unwrap();
        session.execute("parameters.change", &json!({"name":input,"expression":"15 mm"})).unwrap();
        if ok {
            commands[0].1["params"]["distance"] = json!("20 mm");
            let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
            session.accept_commands(prepared).unwrap();
            // 24 + 600 x 20 + 1.
            assert_editor_volume(&mut session, 12025.0);
            session.execute("edit.undo", &json!({})).unwrap();
        } else {
            session.restore_editor(&source, original).unwrap();
        }
        // 24 + 600 x 15 + 1.
        assert_editor_volume(&mut session, 9025.0);
        session.execute("edit.undo", &json!({})).unwrap();
        assert_editor_volume(&mut session, 6025.0);
    }
}

/// #38464: another edit of the design, before or after the parameter's, leaves the editor stale,
/// and so does a Form started meanwhile.
#[test]
fn a_parameter_value_does_not_make_a_stale_editor_current() {
    let value = ("parameters.change", json!({"name":"thickness","expression":"15 mm"}));
    let cube = ("solid.box", json!({"corner":[-30,0,0],"length":1,"width":1,"height":1}));
    let form = ("form.prototype.create", json!({"primitive":"box","size":10,"segments":[1,1,1],"levels":1}));
    for steps in [[&value, &cube], [&cube, &value], [&value, &form]] {
        let (mut session, source, original, commands) = parameter_editor();
        for (id, params) in steps {
            session.execute(id, params).unwrap();
        }
        let doc = session.doc.clone();
        assert!(session.scratch().compute_editor_commands(&commands, &source, original.scratch()).is_err(), "{}", steps[0].0);
        assert!(session.restore_editor(&source, original).is_err(), "{}", steps[0].0);
        assert!(Arc::ptr_eq(&session.doc, &doc));
    }
}

/// #38464: a value changed at a position the user rolled to before the editor opened is the
/// user's own step, however like the editor's rollback it looks: undoing returns to that position.
#[test]
fn a_users_own_rolled_back_value_step_survives_an_editors_cancel() {
    let mut session = Session::default();
    session.execute("parameters.add", &json!({"name":"side","expression":"1 mm"})).unwrap();
    session.execute("solid.box", &json!({"length":"side","width":3,"height":4})).unwrap();
    for _ in 0..2 {
        session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
    }
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.execute("parameters.change", &json!({"name":"side","expression":"2 mm"})).unwrap();
    session.execute("timeline.roll_to", &json!({})).unwrap();
    let original = session.scratch();
    let undo = std::mem::take(&mut session.undo);
    session.execute("timeline.roll_to", &json!({"position":2})).unwrap();
    session.undo = undo;
    let source = session.scratch();
    session.execute("parameters.change", &json!({"name":"side","expression":"3 mm"})).unwrap();
    session.restore_editor(&source, original).unwrap_or_else(|error| panic!("the editor refused the cancel: {error}"));
    // The design when each step was taken, newest first: the editor's value change, the roll to
    // the end, the first value change and the roll back.
    let undone = [("2 mm", None), ("2 mm", Some(2)), ("1 mm", Some(2)), ("1 mm", None)];
    assert_eq!((parameter(&session, "side").as_deref(), session.doc.marker), (Some("3 mm"), None));
    for (side, marker) in undone {
        session.execute("edit.undo", &json!({})).unwrap();
        assert_eq!((parameter(&session, "side").as_deref(), session.doc.marker), (Some(side), marker));
    }
}

/// #38464: a joint's offset follows its parameter through OK and Cancel, and the part keeps the
/// place a later move of the body it is seated on gave it, not the one the editor's rollback
/// solved: 3 mm more offset lifts it 3 mm from there.
#[test]
fn a_joint_offset_parameter_changed_while_the_editor_is_open_moves_the_part_from_its_own_pose() {
    for ok in [true, false] {
        let mut session = Session::default();
        session.execute("parameters.add", &json!({"name":"gap","expression":"5 mm"})).unwrap();
        for (name, x) in [("A", 0), ("B", 20)] {
            session.execute("component.activate", &json!({"component": "root"})).unwrap();
            session.execute("component.create", &json!({"name": name})).unwrap();
            session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        let component = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
        let occurrence = |s: &Session, name: &str| {
            let component = component(s, name);
            s.doc.occurrences.iter().find(|o| o.component == component).cloned().unwrap()
        };
        let place = |s: &Session| solidcraft_doc::apply_point(&occurrence(s, "B").transform, crate::Vec3::new(20.0, 0.0, 0.0));
        session.execute("occurrence.ground", &json!({"occurrence": occurrence(&session, "A").id, "grounded": true})).unwrap();
        session
            .execute("joint.create", &json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "gap", "name": "Seat"}))
            .unwrap();
        session.execute("component.activate", &json!({"component": "A"})).unwrap();
        let a = component(&session, "A");
        let body = session.model.state().bodies.iter().find(|b| b.component == a).map(|b| b.name.clone()).unwrap();
        session.execute("solid.move", &json!({"bodies": [body], "translate": [30, 0, 0]})).unwrap();
        let moved = place(&session);
        let original = session.scratch();
        let undo = std::mem::take(&mut session.undo);
        session.execute("timeline.roll_to", &json!({"position": 2})).unwrap();
        session.undo = undo;
        let source = session.scratch();
        assert!((place(&session).x - moved.x).abs() > 1.0, "before the move, B sits where the box was");
        session.execute("parameters.change", &json!({"name":"gap","expression":"8 mm"})).unwrap();
        if ok {
            let prepared = session.scratch().compute_editor_commands(&[], &source, original).unwrap();
            session.accept_commands(prepared).unwrap();
        } else {
            session.restore_editor(&source, original).unwrap();
        }
        assert_eq!(session.doc.marker, None);
        let now = place(&session);
        let off = [now.x - moved.x, now.y - moved.y, now.z - moved.z - 3.0];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "ok={ok}: {off:?}");
        session.execute("edit.undo", &json!({})).unwrap();
        let back = place(&session);
        let off = [back.x - moved.x, back.y - moved.y, back.z - moved.z];
        assert!(off.iter().all(|d| d.abs() < 1e-6), "ok={ok}, undone: {off:?}");
    }
}

#[test]
fn editor_tab_view_invalidations_allow_apply_and_cancel() {
    for jump in [0, 10_000] {
        let (mut session, source, original, commands) = extrusion_editor();
        let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
        let authoring = session.authoring_revision();
        session.invalidate_view(session.revision + jump);
        assert_eq!(session.authoring_revision(), authoring);
        assert!(prepared.is_current(&session));
        session.accept_commands(prepared).unwrap();
        assert_editor_volume(&mut session, 12024.0);

        let (mut session, source, original, _) = extrusion_editor();
        let authoring = source.authoring_revision();
        let history = (session.undo.len(), session.redo.len());
        session.invalidate_view(session.revision + jump);
        session.restore_editor(&source, original).unwrap();
        assert_eq!(source.authoring_revision(), authoring, "the saved editor source remains untouched");
        assert_eq!((session.undo.len(), session.redo.len()), history);
        assert!(session.doc.marker.is_none());
        assert_editor_volume(&mut session, 6024.0);
    }
}

#[test]
fn cancelling_a_previewed_editor_restores_authored_bytes_with_a_fresh_plugin_token() {
    let (mut session, source, original, commands) = extrusion_editor();
    let bytes = original.doc.to_json();
    let historical = original.design_token();
    let rolled_back = session.design_token();
    session.preview(&commands).unwrap();
    session.restore_editor(&source, original).unwrap();
    assert_eq!(session.doc.to_json(), bytes);
    assert_ne!(session.design_token(), historical);
    assert_ne!(session.design_token(), rolled_back);
}

#[test]
fn editor_visibility_changes_allow_cancel_and_keep_undo_and_redo_at_the_original_marker() {
    for undo_hide in [false, true] {
        let (mut session, source, original, _) = extrusion_editor();
        let shown = session.visibility.clone();
        session.execute("browser.visibility", &json!({"items":["Other","XY"],"visible":false})).unwrap();
        let hidden = session.visibility.clone();
        if undo_hide {
            session.execute("edit.undo", &json!({})).unwrap();
        }
        let history = (session.undo.len(), session.redo.len());
        let live = session.visibility.clone();
        *session.model.cache.lock().unwrap() = Default::default();
        let evaluations = session.evaluations;
        session.restore_editor(&source, original).unwrap();
        assert_eq!(session.evaluations, evaluations, "Cancel reuses the pinned model");
        assert_eq!(session.visibility, live);
        assert_eq!((session.undo.len(), session.redo.len()), history);
        assert_editor_volume(&mut session, 6024.0);
        if undo_hide {
            session.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(session.visibility, hidden);
        } else {
            session.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(session.visibility, shown);
        }
        assert_editor_volume(&mut session, 6024.0);
    }
}

#[test]
fn visibility_changes_while_an_editor_computes_preserve_the_latest_view() {
    let (mut session, source, original, commands) = extrusion_editor();
    let prepared = session.scratch().compute_editor_commands(&commands, &source, original).unwrap();
    session.execute("browser.visibility", &json!({"items":["Other","XY"],"visible":false})).unwrap();
    let visibility = session.visibility.clone();
    assert!(prepared.is_current(&session));
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.visibility, visibility);
    assert_editor_volume(&mut session, 12024.0);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.visibility, visibility);
    assert_editor_volume(&mut session, 6024.0);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_editor_volume(&mut session, 6024.0);
}

#[test]
fn visibility_does_not_make_a_stale_editor_current() {
    for change in 0..7 {
        let (mut session, source, original, commands) = extrusion_editor();
        match change {
            0 => session.revision += 1,
            1 => session.active_sketch = Some(2),
            2 => session.active_component = 17,
            3 => session.active_occurrence_path = Some(vec![1]),
            4 => {
                session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
            }
            5 => {
                session.pending_moves.insert(1, solidcraft_doc::IDENTITY);
            }
            _ => session = Session::default(),
        }
        session.execute("browser.visibility", &json!({"items":["XY"],"visible":false})).unwrap();
        session.invalidate_view(session.revision + 10_000);
        let doc = session.doc.clone();
        let visibility = session.visibility.clone();
        assert!(session.scratch().compute_editor_commands(&commands, &source, original.scratch()).is_err(), "change {change}");
        assert!(session.restore_editor(&source, original).is_err(), "change {change}");
        assert!(Arc::ptr_eq(&session.doc, &doc));
        assert_eq!(session.visibility, visibility);
    }
}

#[test]
fn accepting_commands_keeps_a_joint_shown_while_the_worker_ran() {
    let mut session = Session::default();
    let part = session.execute("component.create", &json!({"name":"Part","activate":false})).unwrap();
    let occurrence = part["occurrence"].as_u64().unwrap();
    let joint = session.execute("joint.as_built", &json!({"type":"revolute","a":0,"b":occurrence})).unwrap()["joint"].as_u64().unwrap();
    session.execute("browser.visibility", &json!({"joints":[joint],"visible":false})).unwrap();
    let prepared = session.scratch().compute_commands(&commands(), None).unwrap();
    session.execute("browser.visibility", &json!({"joints":[joint],"visible":true})).unwrap();
    session.execute("browser.visibility", &json!({"paths":[[occurrence]],"visible":false})).unwrap();
    let visibility = session.visibility.clone();
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.visibility, visibility, "the worker's old joint hide must not be merged back");
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.visibility, visibility, "undoing geometry keeps both concurrent visibility changes");
}

#[test]
fn cancelling_an_editor_with_visibility_changes_restores_an_existing_history_marker() {
    let (mut session, source, mut original, _) = extrusion_editor();
    original.execute("timeline.roll_to", &json!({"position":1})).unwrap();
    session.execute("browser.visibility", &json!({"items":["XY"],"visible":false})).unwrap();
    session.restore_editor(&source, original).unwrap();
    assert_eq!(session.doc.marker, Some(1));
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(session.doc.marker, Some(1));
    assert!(session.visibility.hidden_origin.is_empty());
}

/// Rolling the marker back before a move of the body a joint seats on solves the joints again,
/// which puts the seated occurrence back where the body was: the editor's pinned model differs
/// from its source there, and only there, and the edit still goes through.
#[test]
fn an_editor_accepts_the_placements_rolling_the_marker_solves() {
    let mut session = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        session.execute("component.activate", &json!({"component": "root"})).unwrap();
        session.execute("component.create", &json!({"name": name})).unwrap();
        session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    let component = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
    let occurrence = |s: &Session, name: &str| {
        let component = component(s, name);
        s.doc.occurrences.iter().find(|o| o.component == component).cloned().unwrap()
    };
    session.execute("occurrence.ground", &json!({"occurrence": occurrence(&session, "A").id, "grounded": true})).unwrap();
    session
        .execute("joint.create", &json!({"type": "rigid", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": 5, "name": "Seat"}))
        .unwrap();
    let seated = occurrence(&session, "B").transform;
    // A's box moves along, and B, seated on it, with it.
    session.execute("component.activate", &json!({"component": "A"})).unwrap();
    let a = component(&session, "A");
    let body = session.model.state().bodies.iter().find(|b| b.component == a).map(|b| b.name.clone()).unwrap();
    session.execute("solid.move", &json!({"bodies": [body], "translate": [30, 0, 0]})).unwrap();
    let moved = occurrence(&session, "B").transform;
    assert_ne!(moved, seated, "B follows the box it is seated on");
    let original = session.scratch();
    session.execute("timeline.roll_to", &json!({"position": 2})).unwrap();
    let source = session.scratch();
    assert_eq!(occurrence(&session, "B").transform, seated, "before the move, B sits where the box was");
    let prepared = session.scratch().compute_editor_commands(&[], &source, original).unwrap();
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.doc.marker, None);
    assert_eq!(occurrence(&session, "B").transform, moved);
}

/// #18695: editing a feature in a design with joints whose values or expressions are re-solved
/// when the marker rolls back accepts the re-solved values: the editor's pinned model differs
/// from its source there, and OK still applies without "original editor model does not match".
#[test]
fn an_editor_accepts_the_joint_values_rolling_the_marker_solves() {
    let mut session = Session::default();
    for (name, x) in [("A", 0), ("B", 20)] {
        session.execute("component.activate", &json!({"component": "root"})).unwrap();
        session.execute("component.create", &json!({"name": name})).unwrap();
        session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
    }
    let component = |s: &Session, name: &str| s.doc.components.iter().find(|c| c.name == name).map(|c| c.id).unwrap();
    let occurrence = |s: &Session, name: &str| {
        let component = component(s, name);
        s.doc.occurrences.iter().find(|o| o.component == component).cloned().unwrap()
    };
    session.execute("occurrence.ground", &json!({"occurrence": occurrence(&session, "A").id, "grounded": true})).unwrap();
    session
        .execute("joint.create", &json!({"type": "slider", "a": {"face": [5, 5, 10]}, "b": {"face": [25, 5, 0]}, "offset": "5 mm", "name": "Slide"}))
        .unwrap();
    session.execute("joint.drive", &json!({"joint": "Slide", "value": 15})).unwrap();
    assert_eq!(session.doc.assembly.joints[0].values, vec![15.0]);

    session.execute("component.activate", &json!({"component": "A"})).unwrap();
    let a = component(&session, "A");
    let body = session.model.state().bodies.iter().find(|b| b.component == a).map(|b| b.name.clone()).unwrap();
    session.execute("solid.move", &json!({"bodies": [body], "translate": [30, 0, 0]})).unwrap();

    let original = session.scratch();
    session.execute("timeline.roll_to", &json!({"position": 2})).unwrap();
    let source = session.scratch();

    let prepared = session.scratch().compute_editor_commands(&[], &source, original).unwrap();
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.doc.marker, None);
}

/// Cancel on a computing OK (solidcore#3247): a dialog's computation of a long Combine Cut (a
/// coil cut from a cylinder, as in #3962) stops within 500 ms of Cancel, with most of the cut still
/// to do, and says it was cancelled. Nothing it computed is kept in the evaluation cache the session
/// shares: OK again computes the cut anew, and finishes.
#[test]
fn a_cancelled_computation_stops_promptly_and_is_never_cached() {
    use solidcraft_doc::progress::{Progress, watch};
    use std::time::{Duration, Instant};
    let design = || {
        let mut session = Session::default();
        session.execute("solid.cylinder", &json!({"radius": 20, "height": 330, "body_name": "Stock"})).unwrap();
        let coil = json!({"diameter": 51, "pitch": 15.24, "turns": 20, "section": "square", "section_size": 13, "body_name": "Tool", "operation": "new", "base": [0, 0, 12]});
        session.execute("solid.coil", &coil).unwrap();
        session
    };
    let cut = vec![("solid.combine".to_string(), json!({"operation": "cut", "target": "Stock", "tools": ["Tool"]}))];
    // The whole cut, in a design of its own, so none of it is there for the one that is cancelled.
    let other = design().scratch();
    let started = Instant::now();
    other.compute_commands(&cut, None).unwrap();
    let whole = started.elapsed();

    let session = design();
    let progress = Arc::new(Progress::default());
    let (watching, scratch, commands) = (progress.clone(), session.scratch(), cut.clone());
    let worker = std::thread::spawn(move || {
        let r = scratch.stop_token().within(|| watch(watching, || scratch.compute_commands(&commands, None)));
        (r.map(|_| ()).map_err(|e| e.to_string()), Instant::now())
    });
    // Cancelled a fifth of the way through the cut, the third feature, however long it takes here.
    while progress.features().0 < 2 && !worker.is_finished() {
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(whole / 5);
    let cancelled = Instant::now();
    progress.cancel();
    let (r, returned) = worker.join().unwrap();
    let took = returned.saturating_duration_since(cancelled);
    eprintln!("the whole cut took {whole:?}, Cancel {took:?}");
    assert!(r.as_ref().is_err_and(|e| e.contains("cancelled")), "{r:?}");
    assert!(took < Duration::from_millis(500), "returned {took:?} after Cancel");
    // A cut that ran to its end would take the other four fifths.
    assert!(took < whole / 4, "returned {took:?} after Cancel, of a cut that takes {whole:?}: not stopped, or too short a cut to tell");
    let again = session.scratch().compute_commands(&cut, None).unwrap();
    // The cut is the one feature computed anew (the session's counter carries over to its copies).
    assert_eq!(again.computed.model.recomputed, session.model.recomputed + 1, "nothing of the cancelled run was cached");
    assert!(again.computed.model.results.iter().all(|r| r.error.is_none()), "OK again finishes the cut");
}

#[test]
fn computed_sketch_ownership_rejects_closed_targets_and_keeps_live_view_metadata() {
    use crate::{ViewContext, ViewDescriptor};
    use solidcraft_views::ViewKind;
    let context = |window| {
        ViewContext::new(
            vec![
                ViewDescriptor { id: 1, kind: ViewKind::Model, window: 0, subject: None },
                ViewDescriptor { id: 2, kind: ViewKind::Model, window, subject: None },
            ],
            1,
            vec![1, 2],
        )
        .unwrap()
    };
    let mut session = Session::default();
    session.set_view_context(context(1)).unwrap();
    let commands = vec![("sketch.create".into(), json!({"plane":"XY","view":2}))];
    let prepared = session.scratch().compute_commands(&commands, None).unwrap();
    session.set_view_context(ViewContext::default()).unwrap();
    let before = (session.doc.to_json(), session.undo.len(), session.revision);
    assert!(!prepared.is_current(&session));
    assert!(session.accept_commands(prepared).is_err());
    assert_eq!((session.doc.to_json(), session.undo.len(), session.revision), before);
    session.set_view_context(context(1)).unwrap();
    let mut computed = session.scratch();
    computed.execute("sketch.create", &json!({"view":2})).unwrap();
    session.set_view_context(ViewContext::default()).unwrap();
    assert!(session.accept_computed(computed).is_err());
    assert_eq!((session.doc.to_json(), session.undo.len(), session.revision), before);
    session.set_view_context(context(1)).unwrap();
    let prepared = session.scratch().compute_commands(&commands, None).unwrap();
    session.set_view_context(context(2)).unwrap();
    assert!(prepared.is_current(&session), "moving the same open Model is valid");
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.sketching_view, Some(2));
    assert_eq!(session.view_context, context(2), "adoption cannot reinstall the worker's stale window placement");
}

#[test]
fn edit_start_transactions_are_atomic_and_adoption_never_replays_consumed_events() {
    let mut s = Session::default();
    s.execute("sketch.create", &json!({"name":"Initial"})).unwrap();
    s.execute("sketch.line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    let doc = s.doc.to_json();
    let active = s.active_sketch;
    let batch = vec![("solid.box".into(), json!({"length":2,"width":3,"height":4})), ("solid.fillet".into(), json!({"radius":-1}))];
    assert!(s.scratch().compute_commands(&batch, None).is_err());
    assert_eq!(s.doc.to_json(), doc);
    assert_eq!(s.active_sketch, active);
    assert!(s.take_sketch_finish_event().is_none(), "failed isolated transaction publishes nothing");
    let first = s.prepare_edit_start("solid.box", &serde_json::Value::Null).unwrap().unwrap();
    let prepared = s.scratch().compute_commands(&batch[..1], None).unwrap();
    assert_eq!(s.take_sketch_finish_event().unwrap().sequence, first.sequence);
    s.accept_commands(prepared).unwrap();
    assert!(s.take_sketch_finish_event().is_none(), "source event was consumed while worker ran");
    s.execute("sketch.create", &json!({"name":"Next"})).unwrap();
    s.execute("sketch.line", &json!({"points":[[0,0],[5,0]]})).unwrap();
    let entry = s.edit_start_sequence();
    let prepared = s.scratch().compute_commands(&batch[..1], None).unwrap();
    assert!(s.take_sketch_finish_event().is_none());
    s.accept_commands(prepared).unwrap();
    let event = s.take_sketch_finish_event().unwrap();
    assert!(event.sequence > first.sequence);
    assert_eq!(event.name, "Next");
    assert!(s.edit_start_sequence() > entry);
    assert!(s.take_sketch_finish_event().is_none());
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(s.take_sketch_finish_event().is_none(), "history never replays events");
}

#[test]
fn edit_start_cache_catchup_is_receiver_explicit_and_never_adopts_authoring_state() {
    use solidcraft_doc::display_quality::DisplayQuality;
    let mut s = Session::default();
    let id = s.execute("sketch.create", &json!({"name":"Catch up"})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    s.execute("sketch.edit", &json!({"sketch":id})).unwrap();
    assert!(s.doc.marker.is_some());
    s.execute("drawing.create", &json!({})).unwrap();
    let drawing = s.open_drawing;
    let feature = s.doc.features.iter().find(|feature| feature.id != id).unwrap().id;
    s.prepare_feature_edit_start(feature).unwrap();
    assert!(s.needs_sketch_finish_evaluation());
    assert_eq!(s.doc.marker, None);
    let pending = s.ahead();
    let revision = s.revision;
    s.selection.push(crate::Sel::Feature { id: feature });
    let selection = s.selection.clone();
    let undo = s.undo.len();
    let context = s.view_context.clone();
    s.set_command_check(Some(std::sync::Arc::new(|_, _, _| Err("no commands allowed".into()))));
    let ready = pending.refresh_sketch_model(DisplayQuality::Normal).unwrap();
    assert!(s.accept_refreshed_sketch_model(ready), "cache preparation needs no Model command or permission and works from Drawing");
    assert!(!s.needs_sketch_finish_evaluation());
    assert!(s.revision > revision);
    assert_eq!(s.selection, selection);
    assert_eq!(s.undo.len(), undo);
    assert_eq!(s.view_context, context);
    assert_eq!(s.open_drawing, drawing);
    assert_eq!(s.take_sketch_finish_event().unwrap().sketch, id, "cache acceptance preserves the live queue");
    assert!(s.take_sketch_finish_event().is_none());
}

#[test]
fn edit_start_cache_catchup_rejects_changed_editor_or_document_source() {
    use solidcraft_doc::display_quality::DisplayQuality;
    for changed in 0..3 {
        let mut s = Session::default();
        let id = s.execute("sketch.create", &json!({})).unwrap()["sketch"].as_u64().unwrap();
        s.mark_sketch_entered_by_person();
        s.prepare_view_close(1).unwrap();
        assert!(s.doc.feature(id).is_none());
        let ready = s.ahead().refresh_sketch_model(DisplayQuality::Normal).unwrap();
        match changed {
            0 => s.revision += 1,
            1 => {
                s.active_sketch = Some(99);
                s.sketching_view = Some(1);
            }
            _ => {
                s.doc_mut().name = "Changed".into();
            }
        }
        let doc = s.doc.clone();
        let active = s.active_sketch;
        let undo = s.undo.len();
        assert!(!s.accept_refreshed_sketch_model(ready));
        assert!(s.needs_sketch_finish_evaluation());
        assert!(Arc::ptr_eq(&s.doc, &doc));
        assert_eq!(s.active_sketch, active);
        assert_eq!(s.undo.len(), undo);
    }
}

#[test]
fn edit_start_cache_catchup_keeps_worker_prepared_occurrences() {
    use solidcraft_doc::display_quality::DisplayQuality;
    let mut s = Session::default();
    s.execute("component.create", &json!({"name":"Part"})).unwrap();
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    s.execute("sketch.create", &json!({})).unwrap();
    s.mark_sketch_entered_by_person();
    s.prepare_view_close(1).unwrap();
    assert!(s.needs_sketch_finish_evaluation());
    let ready = s.ahead().refresh_sketch_model(DisplayQuality::Normal).unwrap();
    let evaluations = s.evaluations;
    assert!(s.accept_refreshed_sketch_model(ready));
    let warmed = s.world_cache.lock().unwrap().as_ref().unwrap().world.as_ref().unwrap().clone();
    assert!(Arc::ptr_eq(&warmed, &s.world_state().unwrap()), "the window reuses placements already warmed by the worker");
    assert_eq!(s.evaluations, evaluations + 1);
}

#[test]
fn edit_start_component_restore_does_not_evaluate_the_pending_suffix() {
    let mut s = Session::default();
    s.execute("component.create", &json!({"name":"Part"})).unwrap();
    let component = s.active_component;
    let occurrence = s.doc.occurrences.iter().find(|occurrence| occurrence.component == component).unwrap().id;
    let sketch = s.execute("sketch.create", &json!({})).unwrap()["sketch"].as_u64().unwrap();
    s.execute("sketch.line", &json!({"points":[[0,0],[10,0]]})).unwrap();
    s.execute("sketch.finish", &json!({})).unwrap();
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
    s.execute("sketch.edit", &json!({"sketch":sketch})).unwrap();
    assert!(s.doc.marker.is_some());
    s.prepare_view_close(1).unwrap();
    assert!(s.needs_sketch_finish_evaluation());
    assert_eq!(s.doc.marker, None);
    let model = s.model.state();
    let evaluations = s.evaluations;
    s.execute("component.activate", &json!({"component":0})).unwrap();
    s.execute("component.activate", &json!({"component":component,"occurrence":occurrence,"path":[occurrence]})).unwrap();
    assert_eq!(s.active_component, component);
    assert_eq!(s.active_occurrence_path, Some(vec![occurrence]));
    assert_eq!(s.evaluations, evaluations, "restoring the sketch's original placement leaves suffix rebuilding to the worker");
    assert!(Arc::ptr_eq(&model, &s.model.state()));
    assert!(s.needs_sketch_finish_evaluation());
}

/// A joint hidden before commands run off the window thread stays hidden after them, and one shown
/// meanwhile stays shown; cancelling the feature editor does the same.
#[test]
fn hidden_joints_follow_the_session_through_prepared_commands_and_an_editor_cancel() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4, "name": "Block"})).unwrap();
    session.visibility.hidden_joints = vec![7, 8];
    let prepared = session.scratch().compute_commands(&[("solid.box".into(), json!({"length": 1, "width": 1, "height": 1}))], None).unwrap();
    session.visibility.hidden_joints.retain(|joint| *joint != 8);
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.visibility.hidden_joints, [7]);

    let (mut session, source, mut original, _commands) = extrusion_editor();
    original.visibility.hidden_joints = vec![7, 8];
    original.scratch_visibility = Some(Box::new(original.visibility.clone()));
    session.visibility.hidden_joints = vec![7];
    session.restore_editor(&source, original).unwrap();
    assert_eq!(session.visibility.hidden_joints, [7]);
}

/// A gesture run frame by frame on a copy (`execute_step`): the steps with one id fold into one
/// step and one undo step that goes back to before the first, the source is untouched until the
/// result is accepted, and a source changed meanwhile refuses the result.
#[test]
fn steps_run_one_by_one_fold_into_one_undo_step() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
    let (history, document) = (session.undo.len(), session.doc.clone());
    let mut prepared = session.scratch().compute_commands(&[], None).unwrap();
    for name in ["a", "b", "c"] {
        prepared.execute_step("parameters.add", &json!({"name": name, "expression": "10 mm"})).unwrap();
    }
    assert_eq!(prepared.computed_doc().params.len(), document.params.len() + 3);
    assert_eq!((prepared.steps.len(), prepared.computed.undo.len()), (1, 1), "one step, one undo step");
    assert!(Arc::ptr_eq(&document, &session.doc) && session.undo.len() == history, "the source is untouched");
    assert!(prepared.is_current(&session) && prepared.changes_document());
    session.accept_commands(prepared).unwrap();
    assert_eq!(session.undo.len(), history + 1);
    assert_eq!(session.doc.params.len(), document.params.len() + 3);
    session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(*session.doc, *document, "one undo takes all three back");

    let mut prepared = session.scratch().compute_commands(&[], None).unwrap();
    prepared.execute_step("parameters.add", &json!({"name": "d", "expression": "1 mm"})).unwrap();
    session.execute("parameters.add", &json!({"name": "e", "expression": "1 mm"})).unwrap();
    assert!(!prepared.is_current(&session), "the source changed");
    assert!(session.accept_commands(prepared).is_err());
    assert!(!session.doc.params.iter().any(|p| p.name == "d"));
}
