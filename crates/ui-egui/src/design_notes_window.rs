//! The Design Notes window (#33142): what each Assistant turn changed and why, and the notes written
//! by hand, newest first. A click on a feature's name selects it and brings it into view, as the
//! links in the conversation do. A note can be written, changed and deleted here; a new one is about
//! the features selected in the History. It opens from the Assistant panel's ⋯ menu, from `ui.start`
//! of `design_notes.list`, and with one feature's notes from **Show Notes** in the feature's menu.
//!
//! Every change goes through `design_notes.add`, `.update` and `.delete`, one undo step each.

use serde_json::json;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::design_notes::{DesignNote, MAX_REQUEST_CHARS, MAX_TEXT_CHARS, ParamChange};

use crate::SolveApp;
use crate::agent_chat::entity_links::{EntityKind, EntityRef, EntityTarget, navigate};
use crate::agent_chat::times;
use crate::ui_kit;

/// Notes shown at first, and how many more each Show More adds: a design keeps up to 1000.
const PAGE: usize = 30;

/// The open window.
#[derive(Debug, Default)]
pub struct DesignNotesWindow {
    /// Only the notes that name this feature.
    pub feature: Option<u64>,
    /// The note being written.
    pub draft: Option<Draft>,
    /// How many notes are shown.
    pages: usize,
    /// The design the window is on: another one brings its own notes, and no draft of this one's.
    design: u64,
}

/// A note as it is typed: a new one, or a change to the note `id`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub id: Option<u64>,
    pub text: String,
    /// What was asked; only a note a turn left has one to change.
    pub request: Option<String>,
    /// The features it is about.
    pub features: Vec<u64>,
}

/// What a click in the window asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    New,
    Edit(u64),
    Delete(u64),
    /// Keep the draft.
    Keep,
    Discard,
    Show(u64),
    All,
    More,
}

/// Open the window on every note, or on those of one feature.
pub fn open(app: &mut SolveApp, feature: Option<u64>) {
    let design = app.session.uid;
    let draft = app.design_notes_window.take().filter(|w| w.design == design).and_then(|w| w.draft);
    app.design_notes_window = Some(DesignNotesWindow { feature, draft, pages: 1, design });
}

/// Every feature a note names, changed or not.
fn features_of(note: &DesignNote) -> impl Iterator<Item = u64> + '_ {
    [&note.added, &note.edited, &note.deleted, &note.about].into_iter().flatten().copied()
}

/// How many of the design's notes name `feature`.
pub fn notes_about(doc: &Document, feature: u64) -> usize {
    doc.design_notes.entries.iter().filter(|n| features_of(n).any(|id| id == feature)).count()
}

/// A parameter's change in one line: "wall: 2 mm → 3 mm"; one added or removed has a dash on the
/// other side.
fn change_line(change: &ParamChange) -> String {
    let side = |value: &Option<String>, unit: &Option<String>| match (value, unit) {
        (None, _) => "–".to_owned(),
        // (an expression often names its unit itself, and a text has none to show)
        (Some(v), Some(u)) if u != "text" && !v.ends_with(u.as_str()) => format!("{v} {u}"),
        (Some(v), _) => v.clone(),
    };
    format!("{}: {} → {}", change.name, side(&change.from, &change.from_unit), side(&change.to, &change.to_unit))
}

/// Do what a click asked for.
pub fn act(app: &mut SolveApp, ctx: &egui::Context, act: Act) {
    match act {
        Act::New => {
            let features = crate::timeline::selected_feature_ids(app);
            if let Some(w) = app.design_notes_window.as_mut() {
                // One feature's notes: a new one is about that feature.
                let features = w.feature.map_or(features, |id| vec![id]);
                w.draft = Some(Draft { features, ..Draft::default() });
            }
        }
        Act::Edit(id) => {
            let Some(note) = app.session.doc.design_notes.entries.iter().find(|n| n.id == id) else { return };
            let request = (!note.request.is_empty()).then(|| note.request.clone());
            let draft = Draft { id: Some(id), text: note.text.clone(), request, features: note.about.clone() };
            if let Some(w) = app.design_notes_window.as_mut() {
                w.draft = Some(draft);
            }
        }
        Act::Delete(id) => {
            if let Err(e) = app.run("design_notes.delete", json!({"ids": [id]})) {
                app.set_status(e, true);
            } else if let Some(w) = app.design_notes_window.as_mut()
                && w.draft.as_ref().is_some_and(|d| d.id == Some(id))
            {
                w.draft = None;
            }
        }
        Act::Keep => {
            let Some(draft) = app.design_notes_window.as_ref().and_then(|w| w.draft.clone()) else { return };
            let kept = match draft.id {
                None => app.run("design_notes.add", json!({"text": draft.text, "features": draft.features})),
                Some(id) => {
                    let mut p = json!({"id": id, "features": draft.features});
                    // A turn's note may have no reason yet: an empty one is left as it is.
                    if !draft.text.trim().is_empty() {
                        p["text"] = json!(draft.text);
                    }
                    if let Some(request) = &draft.request {
                        p["request"] = json!(request);
                    }
                    app.run("design_notes.update", p)
                }
            };
            match kept {
                Ok(_) => {
                    if let Some(w) = app.design_notes_window.as_mut() {
                        w.draft = None;
                    }
                }
                // What was typed stays.
                Err(e) => app.set_status(e, true),
            }
        }
        Act::Discard => {
            if let Some(w) = app.design_notes_window.as_mut() {
                w.draft = None;
            }
        }
        Act::Show(id) => {
            let name = app.session.doc.feature(id).map(|f| f.name.clone());
            if let Some(name) = name {
                navigate(app, ctx, &EntityRef { kind: EntityKind::Feature, name, target: EntityTarget::Feature { id } });
            }
        }
        Act::All => {
            if let Some(w) = app.design_notes_window.as_mut() {
                (w.feature, w.pages) = (None, 1);
            }
        }
        Act::More => {
            if let Some(w) = app.design_notes_window.as_mut() {
                w.pages = w.pages.saturating_add(1);
            }
        }
    }
}

/// The features a note names, each a button that selects it; one that is gone is only named.
fn feature_row(ui: &mut egui::Ui, doc: &Document, label: &str, ids: &[u64], clicked: &mut Option<Act>) {
    if ids.is_empty() {
        return;
    }
    ui_kit::text(ui, label, ui_kit::Text::Note("design_note_features"));
    ui.horizontal_wrapped(|ui| {
        for id in ids {
            match doc.feature(*id) {
                Some(f) => {
                    if ui_kit::icon_label_button(ui, &crate::i18n::tr_name(&f.name), "select", true, false).clicked() {
                        *clicked = Some(Act::Show(*id));
                    }
                }
                None => {
                    ui_kit::text(ui, tr!("ui.design_notes_gone"), ui_kit::Text::Inline);
                }
            }
        }
    });
}

/// The note being written.
fn draft_fields(ui: &mut egui::Ui, doc: &Document, draft: &mut Draft, clicked: &mut Option<Act>) {
    if let Some(request) = &mut draft.request {
        let label = tr!("ui.design_notes_request");
        ui_kit::text(ui, label, ui_kit::Text::Note("design_note_request"));
        ui_kit::text_area(ui, label, egui::Id::unique("sc_design_note_request"), request, 2, MAX_REQUEST_CHARS);
    }
    let label = tr!("ui.design_notes_reason");
    ui_kit::text(ui, label, ui_kit::Text::Note("design_note_reason"));
    ui_kit::text_area(ui, label, egui::Id::unique("sc_design_note_text"), &mut draft.text, 4, MAX_TEXT_CHARS);
    feature_row(ui, doc, tr!("ui.design_notes_about"), &draft.features, clicked);
    let ready = draft.id.is_some() || !draft.text.trim().is_empty();
    ui.horizontal(|ui| {
        if ui_kit::icon_label_button(ui, tr!("ui.design_notes_keep"), "save", ready, false).clicked() {
            *clicked = Some(Act::Keep);
        }
        if ui_kit::icon_label_button(ui, tr!("ui.cancel"), "close", true, false).clicked() {
            *clicked = Some(Act::Discard);
        }
    });
}

/// One note.
fn note_fields(ui: &mut egui::Ui, doc: &Document, note: &DesignNote, clicked: &mut Option<Act>) {
    if !note.request.is_empty() {
        ui_kit::text(ui, &format!("“{}”", note.request), ui_kit::Text::Note("design_note_request"));
    }
    if !note.text.is_empty() {
        // (a hint would show the same words again in a tooltip, over the features under it)
        ui_kit::text(ui, &note.text, ui_kit::Text::Report("design_note_text", false));
    }
    for (label, ids) in
        [(tr!("ui.design_notes_added"), &note.added), (tr!("ui.design_notes_edited"), &note.edited), (tr!("ui.design_notes_about"), &note.about)]
    {
        feature_row(ui, doc, label, ids, clicked);
    }
    if !note.deleted.is_empty() {
        ui_kit::text(ui, &tr!("ui.design_notes_deleted", count = &note.deleted.len().to_string()), ui_kit::Text::Note("design_note_deleted"));
    }
    for change in &note.parameters {
        ui_kit::text(ui, &change_line(change), ui_kit::Text::Note("design_note_parameter"));
    }
    ui.horizontal(|ui| {
        if ui_kit::icon_label_button(ui, tr!("ui.design_notes_edit"), "edit", true, false).clicked() {
            *clicked = Some(Act::Edit(note.id));
        }
        if ui_kit::icon_label_button(ui, tr!("ui.design_notes_delete"), "delete", true, true).clicked() {
            *clicked = Some(Act::Delete(note.id));
        }
    });
}

/// A note's heading: when, and who; one written by hand names nobody.
fn heading(note: &DesignNote) -> String {
    let when = times::exact(&times::Stamp { at: note.at as f64, took: None }).unwrap_or_default();
    match (when.is_empty(), note.agent.is_empty()) {
        (_, true) => when,
        (true, false) => note.agent.clone(),
        (false, false) => format!("{when} · {}", note.agent),
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.design_notes_window.take() else { return };
    if w.design != app.session.uid {
        w = DesignNotesWindow { pages: 1, design: app.session.uid, ..DesignNotesWindow::default() };
    }
    let doc = app.session.doc.clone();
    // A feature that is gone has no name to head the window with: all notes, its own among them.
    let feature = w.feature.and_then(|id| doc.feature(id));
    if feature.is_none() {
        w.feature = None;
    }
    let title = match feature {
        Some(f) => tr!("ui.design_notes_of", name = &crate::i18n::tr_name(&f.name)),
        None => tr!("ui.design_notes_title").to_owned(),
    };
    let entries = &doc.design_notes.entries;
    let listed: Vec<&DesignNote> = entries.iter().rev().filter(|n| w.feature.is_none_or(|id| features_of(n).any(|f| f == id))).collect();
    let shown = PAGE.saturating_mul(w.pages.max(1));
    let mut clicked = None;
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_design_notes"), "drawing_note", &title)
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            ui.horizontal(|ui| {
                if ui_kit::icon_label_button(ui, tr!("ui.design_notes_add"), "plus", w.draft.is_none(), false).clicked() {
                    clicked = Some(Act::New);
                }
                if w.feature.is_some() && ui_kit::icon_label_button(ui, tr!("ui.design_notes_all"), "list", true, false).clicked() {
                    clicked = Some(Act::All);
                }
            });
            if let Some(draft) = w.draft.as_mut().filter(|d| d.id.is_none()) {
                draft_fields(ui, &doc, draft, &mut clicked);
            }
            if listed.is_empty() {
                ui_kit::text(ui, tr!("ui.design_notes_none"), ui_kit::Text::Note("design_notes_none"));
            }
            for note in listed.iter().take(shown) {
                ui_kit::section(ui, ("sc_design_note", note.id), &heading(note), true, |ui| {
                    match w.draft.as_mut().filter(|d| d.id == Some(note.id)) {
                        Some(draft) => draft_fields(ui, &doc, draft, &mut clicked),
                        None => note_fields(ui, &doc, note, &mut clicked),
                    }
                });
            }
            if listed.len() > shown && ui_kit::icon_label_button(ui, tr!("ui.design_notes_more"), "list", true, false).clicked() {
                clicked = Some(Act::More);
            }
        });
    if closed || action != ui_kit::Action::None {
        return;
    }
    app.design_notes_window = Some(w);
    if let Some(clicked) = clicked {
        act(app, ctx, clicked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn window(h: &Harness) -> &DesignNotesWindow {
        h.app.design_notes_window.as_ref().expect("the Design Notes window")
    }

    /// #33142: a note is written about the selected feature, changed and deleted in the window; a
    /// click on the feature's name selects it, and the feature's own menu lists its notes.
    #[test]
    fn a_note_is_written_followed_changed_and_deleted_in_the_window() {
        let mut h = Harness::new();
        h.app.home.open = false;
        for x in [0.0, 20.0] {
            h.app.run("solid.box", json!({"corner": [x, 0.0, 0.0], "length": 10, "width": 10, "height": 10})).unwrap();
        }
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        let (first, last) = (ids[ids.len() - 2], ids[ids.len() - 1]);
        let ctx = crate::fonts::test_context();
        let menu = |h: &Harness| crate::timeline::feature_items(&h.app, last).into_iter().find(|i| i.id == "ui.showNotes");
        assert!(menu(&h).is_none(), "a feature without notes has none to show");

        h.app.start("design_notes.list");
        h.frames(2);
        assert_eq!(window(&h).feature, None);
        h.app.run("select.set", json!({"items": [{"type": "feature", "id": last}]})).unwrap();
        act(&mut h.app, &ctx, Act::New);
        assert_eq!(window(&h).draft, Some(Draft { features: vec![last], ..Draft::default() }));
        act(&mut h.app, &ctx, Act::Keep);
        assert!(window(&h).draft.is_some() && h.app.session.doc.design_notes.entries.is_empty(), "an empty note is not kept");
        h.app.design_notes_window.as_mut().unwrap().draft.as_mut().unwrap().text = "10 mm fits the rail.".into();
        h.frames(2);
        act(&mut h.app, &ctx, Act::Keep);
        let note = h.app.session.doc.design_notes.entries[0].clone();
        assert_eq!((note.text.as_str(), &note.about), ("10 mm fits the rail.", &vec![last]));
        assert!(window(&h).draft.is_none());

        h.app.run("select.set", json!({"items": []})).unwrap();
        act(&mut h.app, &ctx, Act::Show(last));
        assert_eq!(crate::timeline::selected_feature_ids(&h.app), vec![last], "the click selects the feature");

        let item = menu(&h).expect("Show Notes in the feature's menu");
        h.app.design_notes_window = None;
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        assert_eq!(window(&h).feature, Some(last));
        assert_eq!((notes_about(&h.app.session.doc, last), notes_about(&h.app.session.doc, first)), (1, 0));
        h.frames(2);

        act(&mut h.app, &ctx, Act::Edit(note.id));
        h.app.design_notes_window.as_mut().unwrap().draft.as_mut().unwrap().text = "9 mm was loose.".into();
        h.frames(2);
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!(h.app.session.doc.design_notes.entries[0].text, "9 mm was loose.");
        act(&mut h.app, &ctx, Act::Delete(note.id));
        assert!(h.app.session.doc.design_notes.entries.is_empty());
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.design_notes.entries.len(), 1, "one undo brings it back");
        // A feature that is gone since leaves its note readable, among all of them.
        h.app.run("timeline.delete", json!({"feature": last.to_string()})).unwrap();
        h.frames(2);
        assert_eq!(window(&h).feature, None);
    }

    #[test]
    fn a_parameter_change_reads_in_one_line() {
        let some = |s: &str| Some(s.to_owned());
        let change = |from: Option<String>, to: Option<String>, unit: &str| ParamChange {
            name: "wall".into(),
            from_unit: from.as_ref().and(some(unit)),
            to_unit: to.as_ref().and(some(unit)),
            from,
            to,
        };
        assert_eq!(change_line(&change(some("2"), some("3 mm"), "mm")), "wall: 2 mm → 3 mm");
        assert_eq!(change_line(&change(None, some("A"), "text")), "wall: – → A");
        assert_eq!(change_line(&change(some("2"), None, "mm")), "wall: 2 mm → –");
    }
}
