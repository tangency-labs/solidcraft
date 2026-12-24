//! The Notes panel (`ui.notes`): write a note on what is selected, see the
//! design's notes, tick them off, and copy the open ones for an agent to work off.
//!
//! The panel is thin: every change runs a note command (`note.add`, `note.update`,
//! `note.delete`), so notes are saved and undone like any other design change, and an agent
//! reads the same notes with `note.list` over MCP.

use std::collections::HashMap;

use egui::RichText;
use serde_json::{Value, json};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{Note, NoteTarget, face_numbers};
use solidcraft_ui_text::{format as trf, tr};

use crate::SolveApp;

/// What the panel keeps between frames: the new note's text, the note being edited and the
/// filter. Drafts belong to the design they were written in.
#[derive(Default)]
pub(crate) struct State {
    document: String,
    draft: String,
    editing: Option<(ObjectId, String)>,
    /// Edit was just clicked: its text field takes the keyboard when it is first drawn.
    edit_opened: bool,
    show_done: bool,
    /// How high each note's row was when it was last drawn, and the list's width then: a row out
    /// of view only takes its place.
    row_heights: HashMap<ObjectId, f32>,
    row_width: f32,
}

/// Show or hide the panel (`ui.notes`).
pub(crate) fn toggle(app: &mut SolveApp) {
    if let Err(reason) = crate::panel_runtime::toggle_notes(app) {
        app.set_status(solidcraft_engine::panels::commands::error_text(reason), true);
    }
}

/// The open notes as text for an agent, copied to the clipboard (the panel's header action). The app
/// writes it on the next frame, so it is copied while the panel is folded too.
pub(crate) fn copy_for_agent(app: &mut SolveApp) {
    app.clipboard_text = Some(agent_text(app));
    app.set_status(tr("ui.notes_copied"), false);
}

/// The panel's content.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    if app.notes.document != app.session.document_id {
        app.notes = State { document: app.session.document_id.clone(), ..State::default() };
    }
    let top = ui.cursor().top();
    let t = solidcraft_theme::Tokens::get();

    new_note(app, ui, &t);
    ui.add_space(t.space_6);
    ui.separator();

    let doc = app.session.doc.clone();
    let notes = &doc.notes;
    let open = notes.iter().filter(|note| !note.done).count();
    ui.horizontal(|ui| {
        ui.label(RichText::new(trf("ui.notes_open_count", &[("open", &open.to_string()), ("all", &notes.len().to_string())])).color(t.text_dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut show_done = app.notes.show_done;
            let response = crate::ui_kit::checkbox(ui, tr("ui.notes_show_done"), &mut show_done);
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            app.notes.show_done = show_done;
        });
    });

    let shown: Vec<_> = notes.iter().filter(|note| app.notes.show_done || !note.done).collect();
    if shown.is_empty() {
        ui.add_space(t.space_8);
        ui.label(RichText::new(tr(if notes.is_empty() { "ui.notes_empty" } else { "ui.notes_all_done" })).color(t.text_dim));
    }
    let max = ui.available_height().max(t.control_height * 3.0);
    let scroll = egui::ScrollArea::vertical().id_salt("notes-list").min_scrolled_height(0.0).max_height(max).show(ui, |ui| rows(app, ui, &t, &shown));

    ui.add_space(t.space_6);
    let copy = crate::ui_kit::button(ui, tr("ui.notes_copy_for_agent"), crate::ui_kit::Button::Enabled(open > 0));
    crate::panel_runtime::register_content_focus(ui.ctx(), &copy);
    if copy.clicked() {
        ui.ctx().copy_text(agent_text(app));
        app.set_status(tr("ui.notes_copied"), false);
    }
    let natural = (ui.cursor().top() - top) + scroll.content_size.y - scroll.inner_rect.height();
    crate::panel_runtime::report_content_extent(ui, top, natural.max(t.control_height), false);
}

/// The text field and button that make a note on the selection.
fn new_note(app: &mut SolveApp, ui: &mut egui::Ui, t: &solidcraft_theme::Tokens) {
    ui.label(RichText::new(goes_where(app)).color(t.text_dim).size(t.font_caption));
    let id = egui::Id::unique("notes-panel-draft");
    let mut draft = std::mem::take(&mut app.notes.draft);
    // Kept while there is text, or the field and Add note would move at the first letter typed.
    ui.label(RichText::new(tr("ui.notes_draft_hint")).color(t.text_dim).size(t.font_caption));
    let field = crate::ui_kit::text_area(ui, tr("ui.notes_title"), id, &mut draft, 3, solidcraft_engine::doc::notes::MAX_NOTE_CHARS);
    crate::panel_runtime::register_content_focus(ui.ctx(), &field);
    let submit_key = field.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter) && i.modifiers.command);
    let add = crate::ui_kit::button(ui, tr("ui.notes_add"), crate::ui_kit::Button::Enabled(!draft.trim().is_empty()));
    crate::panel_runtime::register_content_focus(ui.ctx(), &add);
    if (add.clicked() || submit_key) && !draft.trim().is_empty() {
        match app.run("note.add", json!({ "text": draft.trim() })) {
            Ok(_) => draft.clear(),
            Err(e) => app.set_status(e, true),
        }
    }
    app.notes.draft = draft;
}

/// The list's rows. Only those in view are laid out and drawn (a design may hold 1,000 notes); the
/// others take the height they had when last drawn, or a usual one until they have been.
fn rows(app: &mut SolveApp, ui: &mut egui::Ui, t: &solidcraft_theme::Tokens, shown: &[&Note]) {
    let width = ui.available_width();
    if (app.notes.row_width - width).abs() > 0.5 {
        // Its text wraps otherwise now.
        app.notes.row_heights.clear();
        app.notes.row_width = width;
    }
    let usual = t.control_height * 3.0;
    let view = ui.clip_rect();
    for note in shown {
        let top = ui.cursor().top();
        let height = app.notes.row_heights.get(&note.id).copied().unwrap_or(usual);
        if top + height < view.top() || top > view.bottom() {
            ui.add_space(height);
            continue;
        }
        ui.push_id(note.id, |ui| note_row(app, ui, t, note));
        app.notes.row_heights.insert(note.id, ui.cursor().top() - top);
    }
}

/// One note: done box, text, what it is on, and its actions.
fn note_row(app: &mut SolveApp, ui: &mut egui::Ui, t: &solidcraft_theme::Tokens, note: &Note) {
    ui.add_space(t.space_4);
    let editing = app.notes.editing.as_ref().is_some_and(|(id, _)| *id == note.id);
    ui.horizontal_top(|ui| {
        let mut done = note.done;
        let check = crate::ui_kit::checkbox(ui, "", &mut done);
        crate::panel_runtime::register_content_focus(ui.ctx(), &check);
        if done != note.done {
            run(app, "note.update", json!({ "note": note.id, "done": done }));
        }
        ui.vertical(|ui| {
            if editing {
                edit_row(app, ui, note.id);
            } else {
                let mut text = RichText::new(&note.text).color(if note.done { t.text_dim } else { t.text });
                if note.done {
                    text = text.strikethrough();
                }
                ui.add(egui::Label::new(text).wrap());
            }
            ui.label(RichText::new(where_text(app, note)).color(t.text_dim).size(t.font_caption));
            if !editing {
                ui.horizontal_wrapped(|ui| {
                    let show = crate::ui_kit::button(ui, tr("ui.notes_show"), crate::ui_kit::Button::Small);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &show);
                    if show.clicked() {
                        show_note(app, note);
                    }
                    let edit = crate::ui_kit::button(ui, tr("ui.notes_edit"), crate::ui_kit::Button::Small);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &edit);
                    if edit.clicked() {
                        app.notes.editing = Some((note.id, note.text.clone()));
                        app.notes.edit_opened = true;
                    }
                    let hide_key = if note.hidden { "ui.notes_unhide" } else { "ui.notes_hide" };
                    let hide = crate::ui_kit::button(ui, tr(hide_key), crate::ui_kit::Button::Small);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &hide);
                    if hide.clicked() {
                        run(app, "note.update", json!({ "note": note.id, "hidden": !note.hidden }));
                    }
                    let delete = crate::ui_kit::button(ui, tr("ui.notes_delete"), crate::ui_kit::Button::Small);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &delete);
                    if delete.clicked() {
                        run(app, "note.delete", json!({ "note": note.id }));
                    }
                });
            }
        });
    });
    ui.separator();
}

/// The text field of the note being edited, with Save and Cancel.
fn edit_row(app: &mut SolveApp, ui: &mut egui::Ui, id: ObjectId) {
    let Some((_, mut text)) = app.notes.editing.take() else { return };
    let field_id = egui::Id::unique(("notes-panel-edit", id));
    let field = crate::ui_kit::text_area(ui, tr("ui.notes_edit"), field_id, &mut text, 3, solidcraft_engine::doc::notes::MAX_NOTE_CHARS);
    crate::panel_runtime::register_content_focus(ui.ctx(), &field);
    if std::mem::take(&mut app.notes.edit_opened) {
        // Without the keyboard, what is typed next would start tools by their shortcuts. The caret
        // goes to the end: an edit mostly adds to the note, and typing must not replace it.
        let end = egui::text::CCursor::new(text.chars().count());
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field_id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        state.store(ui.ctx(), field_id);
        crate::ui_kit::keep_caret(ui.ctx(), field_id);
        field.request_focus();
    }
    let mut keep = true;
    ui.horizontal(|ui| {
        let save = crate::ui_kit::button(ui, tr("ui.notes_save"), crate::ui_kit::Button::Enabled(!text.trim().is_empty()));
        crate::panel_runtime::register_content_focus(ui.ctx(), &save);
        if save.clicked() && !text.trim().is_empty() {
            keep = !run(app, "note.update", json!({ "note": id, "text": text.trim() }));
        }
        let cancel = crate::ui_kit::button(ui, tr("ui.notes_cancel"), crate::ui_kit::Button::Small);
        crate::panel_runtime::register_content_focus(ui.ctx(), &cancel);
        if cancel.clicked() {
            keep = false;
        }
    });
    if keep {
        app.notes.editing = Some((id, text));
    }
}

/// Run a note command; a refusal shows in the status bar. True when it ran.
fn run(app: &mut SolveApp, id: &str, params: Value) -> bool {
    match app.run(id, params) {
        Ok(_) => true,
        Err(e) => {
            app.set_status(e, true);
            false
        }
    }
}

/// Select what the note is on, so it lights up in the viewport.
fn show_note(app: &mut SolveApp, note: &Note) {
    let point = [note.anchor.x, note.anchor.y, note.anchor.z];
    let item = match &note.target {
        Some(target) if target.kind == "body" => json!({ "type": "body", "name": target.body }),
        Some(target) => json!({ "type": target.kind, "body": target.body, "point": point }),
        None => {
            app.set_status(tr("ui.notes_no_target"), false);
            return;
        }
    };
    run(app, "select.set", json!({ "items": [item] }));
}

/// What a note is on and where, for the list: in the design's unit, a face by the number people read.
fn where_text(app: &SolveApp, note: &Note) -> String {
    let length = |mm| crate::prefs::format_length(mm, &app.session.doc.units, app.preferences.length_decimals);
    let at = format!("({}, {}, {})", length(note.anchor.x), length(note.anchor.y), length(note.anchor.z));
    on_and_at(note.target.as_ref().map(target_text), &at)
}

/// The same for an agent: in millimetres and with a face's or an edge's index too, as the commands take them.
fn where_for_agent(note: &Note) -> String {
    let at = format!("({:.1}, {:.1}, {:.1}) mm", note.anchor.x, note.anchor.y, note.anchor.z);
    let target = note.target.as_ref().map(|target| match (target.kind.as_str(), target.index) {
        ("face", Some(index)) => named(target, &format!("{} (index {index})", face_numbers::number(index))),
        ("edge", Some(index)) => named(target, &format!("{} (index {index})", index + 1)),
        _ => target_text(target),
    });
    on_and_at(target, &at)
}

fn on_and_at(target: Option<String>, at: &str) -> String {
    match target {
        Some(target) => trf("ui.notes_where_target", &[("target", &target), ("at", at)]),
        None => trf("ui.notes_where_point", &[("at", at)]),
    }
}

/// What a note is on, as people read it: faces and edges are counted from 1, as in Select Other.
fn target_text(target: &NoteTarget) -> String {
    let number = match (target.kind.as_str(), target.index) {
        ("face", Some(index)) => face_numbers::number(index).to_string(),
        ("edge", Some(index)) => (index + 1).to_string(),
        (_, Some(index)) => index.to_string(),
        (_, None) => String::new(),
    };
    named(target, &number)
}

fn named(target: &NoteTarget, number: &str) -> String {
    let key = match target.kind.as_str() {
        "face" => "ui.notes_target_face",
        "edge" => "ui.notes_target_edge",
        "vertex" => "ui.notes_target_vertex",
        _ => "ui.notes_target_body",
    };
    trf(key, &[("body", &target.body), ("index", number)])
}

/// Where a note made now goes, for the line above its text.
fn goes_where(app: &SolveApp) -> String {
    match selection_target(app) {
        Some(target) => trf("ui.notes_new_on", &[("target", &target)]),
        // A plane, an axis, a sketch point or an assembly part.
        None if solidcraft_engine::cmd::note_point_from_selection(&app.session).is_some() => tr("ui.notes_new_at_selection").to_string(),
        None => tr("ui.notes_new_nothing_selected").to_string(),
    }
}

/// What a note made now would be on: the item the engine takes the anchor from.
fn selection_target(app: &SolveApp) -> Option<String> {
    // The engine's rule, so the label names what `note.add` will save as the target.
    solidcraft_engine::cmd::note_target_from_selection(&app.session).map(|t| target_text(&t))
}

/// The open notes, numbered, with what each is on, the design and how to tick them off.
fn agent_text(app: &SolveApp) -> String {
    let mut out = trf("ui.notes_agent_header", &[("design", &app.session.doc.name)]);
    out.push('\n');
    if let Some(path) = app.session.path.as_ref() {
        out.push_str(path);
        out.push('\n');
    }
    out.push('\n');
    for (n, note) in app.session.doc.notes.iter().filter(|note| !note.done).enumerate() {
        out.push_str(&format!("{}. [note {}] {}\n", n + 1, note.id, where_for_agent(note)));
        for line in note.text.lines() {
            out.push_str(&format!("   {line}\n"));
        }
    }
    out.push('\n');
    out.push_str(tr("ui.notes_agent_footer"));
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_text_lists_open_notes_with_their_target() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "face", "body": "Box", "point": [5.0, 10.0, 30.0]}]})).unwrap();
        h.app.run("note.add", json!({"text": "Bore this to 8.5"})).unwrap();
        let done = h.app.run("note.add", json!({"anchor": [0.0, 0.0, 0.0], "text": "Already handled"})).unwrap()["note"].clone();
        h.app.run("note.update", json!({"note": done, "done": true})).unwrap();
        let text = agent_text(&h.app);
        assert!(text.contains("Bore this to 8.5"));
        assert!(text.contains("Box"));
        assert!(!text.contains("Already handled"));
    }

    /// The list names a face by the number people read, counted from 1 (#34670); the copied text adds
    /// the index the commands take.
    #[test]
    fn a_face_is_numbered_as_everywhere_else_and_the_agent_gets_its_index_too() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "face", "body": "Box", "point": [5.0, 10.0, 30.0]}]})).unwrap();
        h.app.run("note.add", json!({"text": "Bore this"})).unwrap();
        let index = h.app.session.doc.notes[0].target.as_ref().unwrap().index.unwrap();
        assert_eq!(selection_target(&h.app).unwrap(), format!("face {} of \"Box\"", index + 1));
        let note = h.app.session.doc.notes[0].clone();
        assert!(where_text(&h.app, &note).starts_with(&format!("face {} of \"Box\" at ", index + 1)), "{}", where_text(&h.app, &note));
        let copied = agent_text(&h.app);
        assert!(copied.contains(&format!("face {} (index {index}) of \"Box\" at (5.0, 10.0, 30.0) mm", index + 1)), "{copied}");
    }

    /// The same for an edge.
    #[test]
    fn an_edge_is_numbered_as_in_select_other_and_the_agent_gets_its_index_too() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "edge", "body": "Box", "point": [5.0, 0.0, 30.0]}]})).unwrap();
        h.app.run("note.add", json!({"text": "Break this edge"})).unwrap();
        let index = h.app.session.doc.notes[0].target.as_ref().unwrap().index.unwrap();
        assert_eq!(selection_target(&h.app).unwrap(), format!("edge {} of \"Box\"", index + 1));
        let note = h.app.session.doc.notes[0].clone();
        assert!(where_text(&h.app, &note).starts_with(&format!("edge {} of \"Box\" at ", index + 1)), "{}", where_text(&h.app, &note));
        let copied = agent_text(&h.app);
        assert!(copied.contains(&format!("edge {} (index {index}) of \"Box\" at ", index + 1)), "{copied}");
    }

    /// A plane gives the note its point but is no face, edge or body: the panel doesn't say that
    /// nothing is selected.
    #[test]
    fn a_note_on_a_plane_is_not_said_to_go_at_the_origin() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(goes_where(&h.app), "Nothing selected: the note goes at the origin.");
        h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 10, "name": "Shelf"})).unwrap();
        h.app.run("select.set", json!({"items": [{"type": "plane", "name": "Shelf"}]})).unwrap();
        assert_eq!(goes_where(&h.app), "The note goes where the selection is.");
        h.app.run("note.add", json!({"text": "Raise this"})).unwrap();
        let note = h.app.session.doc.notes[0].clone();
        assert!((note.anchor.z - 10.0).abs() < 1e-9 && note.target.is_none(), "{:?}", note.anchor);
        show_note(&mut h.app, &note);
        assert_eq!(h.app.status.as_ref().unwrap().0, "This note isn't tied to a face, edge or body.");
    }

    /// The header's copy button works while the panel is folded, when its content is not drawn.
    #[test]
    fn the_header_copies_without_the_panel_being_drawn() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Thicker"})).unwrap();
        copy_for_agent(&mut h.app);
        assert!(h.app.clipboard_text.as_deref().is_some_and(|text| text.contains("Thicker")));
    }

    /// The list reads in the design's unit; the copied text stays in millimetres, as commands read it.
    #[test]
    fn an_inch_design_lists_its_notes_in_inches() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("note.add", json!({"anchor": [25.4, 50.8, -12.7], "text": "Here"})).unwrap();
        h.app.session.doc_mut().units = "in".into();
        h.app.preferences.length_decimals = 3;
        let note = h.app.session.doc.notes[0].clone();
        assert_eq!(where_text(&h.app, &note), "at (1.000 in, 2.000 in, -0.500 in)");
        assert!(agent_text(&h.app).contains("at (25.4, 50.8, -12.7) mm"));
    }

    /// Of a long list only the rows in view are laid out, and scrolling reaches the last one.
    #[test]
    fn only_the_notes_in_view_are_drawn() {
        let mut h = crate::scenario::Harness::new();
        for k in 0..200 {
            h.app.run("note.add", json!({"anchor": [k, 0, 0], "text": format!("Note number {k}.")})).unwrap();
        }
        let ctx = egui::Context::default();
        solidcraft_theme::apply(&ctx);
        let drawn = |h: &mut crate::scenario::Harness, scroll: f32| {
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 600.0))), ..Default::default() };
            h.app.notes.row_heights.clear();
            let mut out = ctx.run_ui(input, |ui| {
                let notes = h.app.session.doc.clone();
                let shown: Vec<&Note> = notes.notes.iter().collect();
                let t = solidcraft_theme::Tokens::get();
                egui::ScrollArea::vertical().vertical_scroll_offset(scroll).show(ui, |ui| rows(&mut h.app, ui, &t, &shown));
            });
            out.textures_delta.clear();
            let mut seen: Vec<u64> =
                h.app.session.doc.notes.iter().filter(|n| h.app.notes.row_heights.contains_key(&n.id)).map(|n| n.anchor.x as u64).collect();
            seen.sort_unstable();
            seen
        };
        let first = drawn(&mut h, 0.0);
        assert!(first.first() == Some(&0) && first.len() < 30, "{first:?}");
        // Rows not drawn yet take the usual height, so the last ones are here.
        let last = drawn(&mut h, 200.0 * solidcraft_theme::Tokens::get().control_height * 3.0 - 300.0);
        assert!(last.last() == Some(&199) && last.len() < 30, "{last:?}");
    }

    /// Edit hands the keyboard to the note's text with the caret at its end, so what is typed next
    /// is added there instead of starting tools by their shortcuts.
    #[test]
    fn edit_takes_the_keyboard_and_keeps_the_text() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("note.add", json!({"anchor": [0, 0, 0], "text": "Thicker"})).unwrap();
        let id = h.app.session.doc.notes[0].id;
        let ctx = egui::Context::default();
        solidcraft_theme::apply(&ctx);
        crate::ui_kit::install_keyboard_focus(&ctx);
        let frame = |h: &mut crate::scenario::Harness, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 600.0))),
                focused: true,
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                let note = h.app.session.doc.notes[0].clone();
                note_row(&mut h.app, ui, &solidcraft_theme::Tokens::get(), &note);
            });
            out.textures_delta.clear();
        };
        frame(&mut h, Vec::new());
        // What a click on Edit sets.
        h.app.notes.editing = Some((id, "Thicker".into()));
        h.app.notes.edit_opened = true;
        for _ in 0..3 {
            frame(&mut h, Vec::new());
        }
        assert_eq!(ctx.memory(|m| m.focused()), Some(egui::Id::unique(("notes-panel-edit", id))));
        frame(&mut h, vec![egui::Event::Text(" by 2".into())]);
        assert_eq!(h.app.notes.editing, Some((id, "Thicker by 2".to_string())));
    }

    /// Typing the first letter leaves the field and Add note where they are.
    #[test]
    fn typing_a_note_moves_nothing() {
        let mut h = crate::scenario::Harness::new();
        let ctx = egui::Context::default();
        solidcraft_theme::apply(&ctx);
        let bottom = |h: &mut crate::scenario::Harness, draft: &str| {
            h.app.notes.draft = draft.into();
            let mut bottom = 0.0;
            let input =
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                new_note(&mut h.app, ui, &solidcraft_theme::Tokens::get());
                bottom = ui.cursor().top();
            });
            out.textures_delta.clear();
            bottom
        };
        let empty = bottom(&mut h, "");
        assert!(empty > 0.0);
        assert_eq!(bottom(&mut h, "M"), empty);
    }
}
