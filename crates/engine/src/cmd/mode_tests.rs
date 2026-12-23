//! The mode table: what each mode lets run, and Assemble mode's Finish and Cancel.
use serde_json::{Value, json};

use super::{MODES, Mode, Verdict, verdict};
use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command}: {e}"))
}

fn refused(s: &mut Session, command: &str, params: Value) -> String {
    match s.execute(command, &params) {
        Ok(reply) => panic!("{command} should refuse: {reply}"),
        Err(e) => e.to_string(),
    }
}

fn spec(id: &str) -> &'static crate::CommandSpec {
    crate::find_command(id).unwrap_or_else(|| panic!("no command {id}"))
}

/// A grounded base and a free 10 mm cube 20 mm beside it, each its own component at the design's
/// root: (session, free occurrence).
fn two_parts() -> (Session, u64) {
    let mut s = Session::default();
    let mut free = 0;
    for (name, corner) in [("Base", [-5, -5, 0]), ("Free", [20, 0, 0])] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        free = run(&mut s, "component.create", json!({"name": name}))["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": corner}));
    }
    run(&mut s, "component.activate", json!({"component": "root"}));
    (s, free)
}

fn origin(s: &Session, occurrence: u64) -> [f64; 3] {
    let w = s.occurrence_placement(&[occurrence]).unwrap().world;
    [w[3][0], w[3][1], w[3][2]]
}

fn drag(s: &mut Session, occurrence: u64, by: [f64; 3]) {
    run(s, "occurrence.drag", json!({"occurrence": occurrence, "at": [0, 0, 0], "point": by}));
}

/// Each Capture Position marker: how many inputs it has, and their names.
fn marker_names(s: &solidcraft_doc::Document) -> Vec<(usize, Vec<String>)> {
    s.features
        .iter()
        .filter(|f| matches!(f.kind, solidcraft_doc::FeatureKind::CapturePosition { .. }))
        .map(|f| (f.kind.inputs().len(), f.param_names.clone()))
        .collect()
}

/// A drag of another part that the marker of earlier drags takes names its move's inputs, as a
/// new marker does, so the design opens again as it was saved; a part dragged again keeps the
/// names its move had.
#[test]
fn a_marker_names_every_move_it_takes() {
    let (mut s, free) = two_parts();
    let other = run(&mut s, "component.create", json!({"name": "Other"}))["occurrence"].as_u64().unwrap();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "assemble.begin", json!({}));
    drag(&mut s, free, [0.0, 10.0, 0.0]);
    let first = marker_names(&s.doc);
    assert_eq!(first.len(), 1, "one marker: {first:?}");
    drag(&mut s, other, [0.0, 0.0, 5.0]);
    drag(&mut s, free, [5.0, 0.0, 0.0]);
    let names = marker_names(&s.doc);
    assert_eq!(names.len(), 1, "still one marker: {names:?}");
    let (inputs, names) = &names[0];
    assert_eq!(names.len(), *inputs, "every input of the marker is named: {names:?}");
    assert!(names.iter().all(|n| !n.is_empty()));
    assert_eq!(names[..first[0].1.len()], first[0].1[..], "the part dragged again keeps its names");
    let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
    assert_eq!(marker_names(&reopened), marker_names(&s.doc), "the design opens as it was saved");
    run(&mut s, "assemble.finish", json!({}));
    assert_eq!(origin(&s, free), [5.0, 10.0, 0.0]);
    assert_eq!(origin(&s, other), [0.0, 0.0, 5.0]);
}

/// Every mode has one row, and each row's Begin, Finish and Cancel are registered commands.
#[test]
fn every_mode_has_one_row_naming_registered_commands() {
    for mode in [Mode::Sketch, Mode::Annotate, Mode::Assemble, Mode::Form] {
        assert_eq!(MODES.iter().filter(|row| row.mode == mode).count(), 1, "{mode:?}");
    }
    for row in MODES {
        for id in row.begin.iter().chain([&row.finish, &row.cancel]) {
            spec(id);
        }
    }
}

/// While Assemble mode is open, commands that make or change geometry are refused with "Finish
/// Assemble first", and listed greyed with that reason; reading, measuring, components, joints,
/// drawings and rendering are not. After Finish they run again.
#[test]
fn assemble_mode_blocks_geometry_commands_until_it_is_finished() {
    let (mut s, _) = two_parts();
    run(&mut s, "assemble.begin", json!({}));
    let why = refused(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-40, -40, 0]}));
    assert!(why.contains("Finish Assemble first"), "{why}");
    for id in [
        "solid.box",
        "solid.extrude",
        "solid.fillet",
        "construct.plane_offset",
        "sheet.flange",
        "form.prototype.create",
        "timeline.edit",
        "timeline.suppress",
    ] {
        if let Some(spec) = crate::find_command(id) {
            assert_eq!(verdict(&s, spec), Verdict::Blocked, "{id}");
            assert_eq!(spec.info(&s).disabled_reason.as_deref(), Some("Finish Assemble first"), "{id}");
        }
    }
    for id in [
        "occurrence.drag",
        "component.create",
        "joint.create",
        "edit.undo",
        "view.fit",
        "file.save",
        "assemble.finish",
        "assemble.cancel",
        "timeline.roll_to",
        "timeline.rename",
    ] {
        if let Some(spec) = crate::find_command(id) {
            assert_ne!(verdict(&s, spec), Verdict::Blocked, "{id}");
        }
    }
    // Workspaces stay independent: no Drawing or Render command is ever blocked.
    for spec in super::super::all_command_specs().iter().copied().filter(|spec| spec.id.starts_with("drawing.") || spec.id.starts_with("render.")) {
        assert_ne!(verdict(&s, spec), Verdict::Blocked, "{}", spec.id);
    }
    run(&mut s, "assemble.finish", json!({}));
    assert_eq!(verdict(&s, spec("solid.box")), Verdict::Inside);
    run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-40, -40, 0]}));
}

/// A command that a running command runs for itself is part of that command: the gate only
/// refuses commands asked for directly.
#[test]
fn the_gate_refuses_only_commands_asked_for_directly() {
    let (mut s, _) = two_parts();
    run(&mut s, "assemble.begin", json!({}));
    assert!(spec("solid.box").allowed(&s).is_err());
    let (_inside, outermost) = crate::frames::Nested::enter("parts.insert");
    assert!(outermost);
    assert!(spec("solid.box").allowed(&s).is_ok(), "run by another command");
}

/// Sketch and Form are rows through adapters: they never refuse a command, so nothing about them
/// changes.
#[test]
fn the_sketch_and_form_adapters_block_nothing() {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert_eq!(super::open(&s).map(|row| row.mode), Some(Mode::Sketch));
    for spec in super::super::all_command_specs().iter().copied() {
        assert_ne!(verdict(&s, spec), Verdict::Blocked, "{}", spec.id);
    }
    run(&mut s, "sketch.finish", json!({}));
    assert!(super::open(&s).is_none());
    run(&mut s, "form.prototype.create", json!({"primitive": "box"}));
    assert_eq!(super::open(&s).map(|row| row.mode), Some(Mode::Form));
    for spec in super::super::all_command_specs().iter().copied() {
        assert_ne!(verdict(&s, spec), Verdict::Blocked, "{}", spec.id);
    }
}

/// Finish keeps everything dragged in Assemble mode as one undo step; Cancel puts every part
/// back where it was when the mode began, in one step that Undo brings back.
#[test]
fn assemble_finish_is_one_undo_step_and_cancel_puts_the_parts_back() {
    let (mut s, free) = two_parts();
    let steps = s.undo.len();
    run(&mut s, "assemble.begin", json!({}));
    drag(&mut s, free, [0.0, 10.0, 0.0]);
    drag(&mut s, free, [5.0, 0.0, 0.0]);
    assert_eq!(s.undo.len(), steps + 2, "each drag is a step while the mode is open");
    let finished = run(&mut s, "assemble.finish", json!({}));
    assert_eq!((finished["assembling"].as_bool(), finished["steps"].as_u64()), (Some(false), Some(2)));
    assert_eq!(s.undo.len(), steps + 1, "one step for the whole mode");
    assert_eq!(s.undo.last().map(|step| step.label.as_str()), Some("Assemble"));
    assert_eq!(origin(&s, free), [5.0, 10.0, 0.0]);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(origin(&s, free), [0.0, 0.0, 0.0], "one Undo takes it all back");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(origin(&s, free), [5.0, 10.0, 0.0]);

    run(&mut s, "assemble.begin", json!({}));
    drag(&mut s, free, [0.0, 0.0, 7.0]);
    let cancelled = run(&mut s, "assemble.cancel", json!({}));
    assert_eq!((cancelled["assembling"].as_bool(), cancelled["steps"].as_u64()), (Some(false), Some(1)));
    assert_eq!(origin(&s, free), [5.0, 10.0, 0.0], "Cancel puts the part back");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(origin(&s, free), [5.0, 10.0, 7.0], "Undo brings the cancelled drag back");
    assert!(refused(&mut s, "assemble.cancel", json!({})).contains("not in Assemble mode"));
}

/// Entering a sketch or Annotate mode finishes Assemble mode first, keeping what it did; Annotate
/// mode is finished the same way by Assemble Mode.
#[test]
fn another_mode_finishes_assemble_mode_first() {
    let (mut s, free) = two_parts();
    let steps = s.undo.len();
    run(&mut s, "assemble.begin", json!({}));
    drag(&mut s, free, [0.0, 10.0, 0.0]);
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    assert!(!s.assembling(), "Create Sketch ends Assemble mode");
    assert_eq!(s.undo.get(steps).map(|step| step.label.as_str()), Some("Assemble"));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "annotation.begin", json!({}));
    assert!(!s.assembling() && s.annotating());
    run(&mut s, "assemble.begin", json!({}));
    assert!(s.assembling() && !s.annotating());
}

/// Cancel also puts back the placements not captured yet: a part moved without capture in the
/// mode goes back to where it was shown when the mode began.
#[test]
fn assemble_cancel_puts_back_moves_not_captured() {
    let (mut s, free) = two_parts();
    run(&mut s, "assemble.begin", json!({}));
    run(&mut s, "occurrence.move", json!({"occurrence": free, "translate": [0, 0, 9], "capture": false}));
    assert_eq!(origin(&s, free), [0.0, 0.0, 9.0], "the move is shown");
    run(&mut s, "assemble.cancel", json!({}));
    assert_eq!(origin(&s, free), [0.0, 0.0, 0.0], "Cancel takes the move back");
    assert!(s.pending_moves.is_empty());
}

/// Hiding a weld changes no geometry, so Assemble mode lets it through, as it does hiding a body;
/// the commands that make or change a weld still wait (#36094).
#[test]
fn assemble_mode_hides_and_shows_a_weld() {
    let (mut s, _, b) = crate::tests::two_welds();
    run(&mut s, "assemble.begin", json!({}));
    assert_eq!(verdict(&s, spec("weld.create")), Verdict::Blocked);
    for (visible, want) in [(false, (false, false)), (true, (true, true))] {
        run(&mut s, "weld.symbol.visibility", json!({"ids": [b], "visible": visible, "beads": true}));
        assert_eq!(crate::tests::welds_shown(&s), [(true, true), want], "visible={visible}");
    }
    assert!(s.assembling(), "the mode stays open");
}

/// The one step a finished mode leaves takes back the beads hidden in it with the symbols, also
/// where its first step hid a symbol alone (#36094).
#[test]
fn a_finished_modes_step_undoes_a_hidden_weld_with_its_bead() {
    let (mut s, a, b) = crate::tests::two_welds();
    for (begin, finish) in [("annotation.begin", "annotation.finish"), ("assemble.begin", "assemble.finish")] {
        run(&mut s, begin, json!({}));
        run(&mut s, "weld.symbol.visibility", json!({"ids": [a], "visible": false}));
        run(&mut s, "weld.symbol.visibility", json!({"ids": [b], "visible": false, "beads": true}));
        assert_eq!(run(&mut s, finish, json!({}))["steps"], json!(2), "{finish}");
        for (command, want) in [("edit.undo", [(true, true); 2]), ("edit.redo", [(true, false), (false, false)]), ("edit.undo", [(true, true); 2])] {
            run(&mut s, command, json!({}));
            assert_eq!(crate::tests::welds_shown(&s), want, "{finish}, {command}");
        }
    }
}
