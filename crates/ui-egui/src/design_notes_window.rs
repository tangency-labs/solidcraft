//! The Design Notes window (#33142): what each Assistant turn changed and why, and the notes written
//! by hand, newest first. A click on a feature's name selects it and brings it into view, as the
//! links in the conversation do. A note can be written, changed and deleted here; a new one is about
//! the features selected in the History. It opens from the Assistant panel's ⋯ menu, from `ui.start`
//! of `design_notes.list`, and with one feature's notes from **Show Notes** in the feature's menu.
//!
//! Every change goes through `design_notes.add`, `.update` and `.delete`, one undo step each.
//!
//! What a person typed is never lost or put in the wrong place without a word: each design has its
//! own draft ([`Drafts`]), which outlives the window until it is kept or cancelled, or the design's
//! tab closes.

use std::collections::HashMap;

use serde_json::json;
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::design_notes::{DesignNote, MAX_REQUEST_CHARS, MAX_TEXT_CHARS, ParamChange};

use crate::SolveApp;
use crate::agent_chat::entity_links::{EntityKind, EntityRef, EntityTarget, navigate};
use crate::agent_chat::times;
use crate::ui_kit::{self, BackingTooltipExt};

/// Notes shown at first, and how many more each Show More adds: a design keeps up to 1000.
const PAGE: usize = 30;
/// Feature links and parameter lines one row of a note shows; the rest are counted.
const ROW: usize = 12;

/// The open window.
#[derive(Debug, Default)]
pub struct DesignNotesWindow {
    /// Only the notes that name this feature.
    pub feature: Option<u64>,
    /// How many notes are shown.
    pages: usize,
    /// The design the window is on: another one brings its own notes and its own draft.
    design: u64,
}

/// The notes being written: one for each design, by its session's `uid`.
#[derive(Debug, Default)]
pub struct Drafts {
    by_design: HashMap<u64, Draft>,
    /// How many were started: each has text boxes of its own, so Ctrl+Z in one never brings
    /// back the text of another.
    started: u64,
}

impl Drafts {
    /// The note being written in `design`.
    pub fn of(&self, design: u64) -> Option<&Draft> {
        self.by_design.get(&design)
    }

    fn start(&mut self, design: u64, draft: Draft) {
        self.started = self.started.wrapping_add(1);
        self.by_design.insert(design, Draft { serial: self.started, ..draft });
    }

    /// The design `from` is shown as `to` now (rebuilt after it was opened): its draft goes along.
    pub(crate) fn follow(&mut self, from: u64, to: u64) {
        if let Some(draft) = self.by_design.remove(&from) {
            self.by_design.insert(to, draft);
        }
    }

    /// Whether something typed waits in `design`.
    pub(crate) fn waits(&self, design: u64) -> bool {
        self.of(design).is_some_and(Draft::typed)
    }

    /// Drop the note being written in `design`: it was kept or cancelled, or its tab closed.
    pub fn forget(&mut self, design: u64) {
        self.by_design.remove(&design);
    }
}

/// A note as it is typed: a new one, or a change to a note the design keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    serial: u64,
    /// The note as it was when its edit began.
    pub note: Option<DesignNote>,
    pub text: String,
    /// What was asked; only a note a turn left has one to change.
    pub request: Option<String>,
    /// The features it is about.
    pub features: Vec<u64>,
}

impl Draft {
    /// Whether it holds something typed.
    fn typed(&self) -> bool {
        match &self.note {
            None => !self.text.trim().is_empty(),
            Some(was) => self.text != was.text || self.request.as_ref().is_some_and(|r| *r != was.request),
        }
    }

    /// Whether the note it changes is gone, or reads differently now. Ids are given out again, so
    /// the id alone does not tell.
    fn lost(&self, doc: &Document) -> bool {
        let same = |n: &DesignNote, was: &DesignNote| (n.id, n.at, &n.text, &n.request) == (was.id, was.at, &was.text, &was.request);
        self.note.as_ref().is_some_and(|was| !doc.design_notes.entries.iter().any(|n| same(n, was)))
    }

    /// The id of one of its text boxes.
    fn box_id(&self, design: u64, field: &str) -> egui::Id {
        egui::Id::unique(("sc_design_note", field, design, self.note.as_ref().map(|n| n.id), self.serial))
    }
}

/// What a click in the window asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    New,
    Edit(u64),
    Delete(u64),
    /// Keep the draft.
    Keep,
    /// Keep the draft of a note that is gone as a new one.
    KeepAsNew,
    Discard,
    Show(u64),
    All,
    More,
}

/// Open the window on every note, or on those of one feature.
pub fn open(app: &mut SolveApp, feature: Option<u64>) {
    app.design_notes_window = Some(DesignNotesWindow { feature, pages: 1, design: app.session.uid });
}

/// Close the window. What was typed waits for the next time it opens, and the status says so.
pub fn close(app: &mut SolveApp) {
    let Some(w) = app.design_notes_window.take() else { return };
    match app.design_note_drafts.of(w.design) {
        Some(draft) if draft.typed() => app.set_localized_status(tr!("ui.design_notes_waits").to_owned(), false),
        _ => app.design_note_drafts.forget(w.design),
    }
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
    let (from, to) = (side(&change.from, &change.from_unit), side(&change.to, &change.to_unit));
    tr!("ui.design_notes_change", name = &change.name, from = &from, to = &to)
}

/// Keep what is typed: a note of its own, or a change to the note it began from.
fn keep(app: &mut SolveApp, as_new: bool) {
    let design = app.session.uid;
    let Some(draft) = app.design_note_drafts.of(design).cloned() else { return };
    // The command would only wait for the rebuild, and its answer with it: a refusal then would
    // have no draft to go back to.
    if app.session.provisional {
        app.set_localized_status(tr!("ui.design_notes_rebuilding").to_owned(), true);
        return;
    }
    let kept = match &draft.note {
        Some(_) if !as_new && draft.lost(&app.session.doc) => {
            app.set_localized_status(tr!("ui.design_notes_lost").to_owned(), true);
            return;
        }
        Some(was) if !as_new => {
            // Only what was changed here: the rest may have changed elsewhere since.
            let mut p = json!({"id": was.id});
            if draft.text != was.text {
                p["text"] = json!(draft.text);
            }
            if let Some(request) = draft.request.as_ref().filter(|r| **r != was.request) {
                p["request"] = json!(request);
            }
            if draft.typed() { app.run("design_notes.update", p) } else { Ok(json!(null)) }
        }
        _ => {
            let features: Vec<u64> = draft.features.iter().copied().filter(|id| app.session.doc.feature(*id).is_some()).collect();
            app.run("design_notes.add", json!({"text": draft.text, "request": draft.request.unwrap_or_default(), "features": features}))
        }
    };
    match kept {
        Ok(_) => app.design_note_drafts.forget(design),
        // What was typed stays.
        Err(e) => app.set_status(e, true),
    }
}

/// Do what a click asked for.
pub fn act(app: &mut SolveApp, ctx: &egui::Context, act: Act) {
    let design = app.session.uid;
    match act {
        // One note is written at a time: another would take its place.
        Act::New | Act::Edit(_) if app.design_note_drafts.of(design).is_some() => {
            app.set_localized_status(tr!("ui.design_notes_busy").to_owned(), true);
        }
        Act::New => {
            // One feature's notes: a new one is about that feature.
            let one = app.design_notes_window.as_ref().and_then(|w| w.feature);
            let features = one.map_or_else(|| crate::timeline::selected_feature_ids(app), |id| vec![id]);
            app.design_note_drafts.start(design, Draft { features, ..Draft::default() });
        }
        Act::Edit(id) => {
            let Some(note) = app.session.doc.design_notes.entries.iter().find(|n| n.id == id).cloned() else { return };
            let request = (!note.request.is_empty()).then(|| note.request.clone());
            let mut features: Vec<u64> = features_of(&note).collect();
            let mut seen = std::collections::HashSet::new();
            features.retain(|id| seen.insert(*id));
            app.design_note_drafts.start(design, Draft { text: note.text.clone(), request, features, note: Some(note), ..Draft::default() });
        }
        Act::Delete(id) => {
            if let Err(e) = app.run("design_notes.delete", json!({"ids": [id]})) {
                app.set_status(e, true);
            }
        }
        Act::Keep => keep(app, false),
        Act::KeepAsNew => keep(app, true),
        Act::Discard => app.design_note_drafts.forget(design),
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

/// What the window's rows read, gathered once a frame.
struct Frame<'a> {
    /// The features' names by id.
    names: HashMap<u64, &'a str>,
    design: u64,
    /// A note is being written: no other one can be started.
    writing: bool,
}

/// Says that a row has more than it shows.
fn and_more(ui: &mut egui::Ui, count: usize) {
    if count > ROW {
        ui_kit::text(ui, &tr!("delete.and_more", count = &(count - ROW).to_string()), ui_kit::Text::Note("design_note_more"));
    }
}

/// The features a note names, each a button that selects it; one that is gone is only named.
fn feature_row(ui: &mut egui::Ui, frame: &Frame<'_>, label: &str, ids: &[u64], clicked: &mut Option<Act>) {
    if ids.is_empty() {
        return;
    }
    ui_kit::text(ui, label, ui_kit::Text::Note("design_note_features"));
    ui.horizontal_wrapped(|ui| {
        for id in ids.iter().take(ROW) {
            match frame.names.get(id) {
                Some(name) => {
                    // A name someone gave is not a label: "Fillet" stays as typed.
                    let _names = solidcraft_ui_text::resolved_labels();
                    if ui_kit::icon_label_button(ui, &crate::i18n::tr_name(name), "select", true, false).clicked() {
                        *clicked = Some(Act::Show(*id));
                    }
                }
                None => {
                    ui_kit::text(ui, tr!("ui.design_notes_gone"), ui_kit::Text::Inline);
                }
            }
        }
    });
    and_more(ui, ids.len());
}

/// The note being written; `lost`: the note it changes is not there any more as it was.
fn draft_fields(ui: &mut egui::Ui, frame: &Frame<'_>, draft: &mut Draft, lost: bool, clicked: &mut Option<Act>) {
    if lost {
        ui_kit::text(ui, tr!("ui.design_notes_lost"), ui_kit::Text::Error("design_note_lost"));
    }
    let (request_id, text_id) = (draft.box_id(frame.design, "request"), draft.box_id(frame.design, "text"));
    if let Some(request) = &mut draft.request {
        let label = tr!("ui.design_notes_request");
        ui_kit::text(ui, label, ui_kit::Text::Note("design_note_request"));
        ui_kit::text_area(ui, label, request_id, request, 2, MAX_REQUEST_CHARS);
    }
    let label = tr!("ui.design_notes_reason");
    ui_kit::text(ui, label, ui_kit::Text::Note("design_note_reason"));
    ui_kit::text_area(ui, label, text_id, &mut draft.text, 4, MAX_TEXT_CHARS);
    feature_row(ui, frame, tr!("ui.design_notes_about"), &draft.features, clicked);
    let new = lost || draft.note.is_none();
    if new && draft.features.iter().any(|id| !frame.names.contains_key(id)) {
        ui_kit::text(ui, tr!("ui.design_notes_left_out"), ui_kit::Text::Note("design_note_left_out"));
    }
    let ready = draft.note.is_some() || draft.typed();
    ui.horizontal(|ui| {
        let (label, act) = if lost { (tr!("ui.design_notes_keep_new"), Act::KeepAsNew) } else { (tr!("ui.design_notes_keep"), Act::Keep) };
        if ui_kit::icon_label_button(ui, label, "save", ready, false).clicked() {
            *clicked = Some(act);
        }
        if ui_kit::icon_label_button(ui, tr!("ui.cancel"), "close", true, false).clicked() {
            *clicked = Some(Act::Discard);
        }
    });
}

/// One note.
fn note_fields(ui: &mut egui::Ui, frame: &Frame<'_>, note: &DesignNote, clicked: &mut Option<Act>) {
    if !note.request.is_empty() {
        ui_kit::text(ui, &tr!("ui.design_notes_quote", request = &note.request), ui_kit::Text::Note("design_note_request"));
    }
    if !note.text.is_empty() {
        // (a hint would show the same words again in a tooltip, over the features under it)
        ui_kit::text(ui, &note.text, ui_kit::Text::Report("design_note_text", false));
    }
    for (label, ids) in
        [(tr!("ui.design_notes_added"), &note.added), (tr!("ui.design_notes_edited"), &note.edited), (tr!("ui.design_notes_about"), &note.about)]
    {
        feature_row(ui, frame, label, ids, clicked);
    }
    if !note.deleted.is_empty() {
        ui_kit::text(ui, &tr!("ui.design_notes_deleted", count = &note.deleted.len().to_string()), ui_kit::Text::Note("design_note_deleted"));
    }
    for change in note.parameters.iter().take(ROW) {
        ui_kit::text(ui, &change_line(change), ui_kit::Text::Note("design_note_parameter"));
    }
    and_more(ui, note.parameters.len());
    ui.horizontal(|ui| {
        let edit = ui_kit::icon_label_button(ui, tr!("ui.design_notes_edit"), "edit", !frame.writing, false);
        if edit.clicked() {
            *clicked = Some(Act::Edit(note.id));
        }
        edit.backing_on_disabled_hover_text(tr!("ui.design_notes_busy"));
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
        (false, false) => tr!("ui.design_notes_when", time = &when, agent = &note.agent),
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut w) = app.design_notes_window.take() else { return };
    let design = app.session.uid;
    if w.design != design {
        w = DesignNotesWindow { pages: 1, design, ..DesignNotesWindow::default() };
    }
    let doc = app.session.doc.clone();
    // (an edit without a change has nothing to keep once its note is gone)
    let mut draft = app.design_note_drafts.by_design.remove(&design).filter(|d| d.typed() || !d.lost(&doc));
    let lost = draft.as_ref().is_some_and(|d| d.lost(&doc));
    let frame = Frame { names: doc.features.iter().map(|f| (f.id, f.name.as_str())).collect(), design, writing: draft.is_some() };
    // A feature that is gone has no name to head the window with: all notes, its own among them.
    let feature = w.feature.and_then(|id| frame.names.get(&id));
    if feature.is_none() {
        w.feature = None;
    }
    let title = match feature {
        Some(name) => tr!("ui.design_notes_of", name = &crate::i18n::tr_name(name)),
        None => tr!("ui.design_notes_title").to_owned(),
    };
    let entries = &doc.design_notes.entries;
    let listed: Vec<&DesignNote> = entries.iter().rev().filter(|n| w.feature.is_none_or(|id| features_of(n).any(|f| f == id))).collect();
    let shown = PAGE.saturating_mul(w.pages.max(1));
    // The listed note whose fields hold the draft; without one the draft is at the top.
    let inline = draft.as_ref().filter(|_| !lost).and_then(|d| d.note.as_ref()).map(|n| n.id);
    let inline = inline.filter(|id| listed.iter().take(shown).any(|n| n.id == *id));
    let mut clicked = None;
    let escape = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_design_notes"), "drawing_note", &title)
        .fields()
        .actions("", tr!("ui.close"), None)
        .show(ctx, true, |ui| {
            ui.horizontal(|ui| {
                let add = ui_kit::icon_label_button(ui, tr!("ui.design_notes_add"), "plus", !frame.writing, false);
                if add.clicked() {
                    clicked = Some(Act::New);
                }
                add.backing_on_disabled_hover_text(tr!("ui.design_notes_busy"));
                if w.feature.is_some() && ui_kit::icon_label_button(ui, tr!("ui.design_notes_all"), "list", true, false).clicked() {
                    clicked = Some(Act::All);
                }
            });
            if let Some(draft) = draft.as_mut().filter(|_| inline.is_none()) {
                if let Some(note) = &draft.note {
                    ui_kit::text(ui, &heading(note), ui_kit::Text::Note("design_note_edited"));
                }
                draft_fields(ui, &frame, draft, lost, &mut clicked);
            }
            if listed.is_empty() {
                ui_kit::text(ui, tr!("ui.design_notes_none"), ui_kit::Text::Note("design_notes_none"));
            }
            for note in listed.iter().take(shown) {
                let editing = inline == Some(note.id);
                ui_kit::section(ui, ("sc_design_note", design, note.id, editing), &heading(note), true, |ui| match draft.as_mut() {
                    Some(draft) if editing => draft_fields(ui, &frame, draft, false, &mut clicked),
                    _ => note_fields(ui, &frame, note, &mut clicked),
                });
            }
            if listed.len() > shown && ui_kit::icon_label_button(ui, tr!("ui.design_notes_more"), "list", true, false).clicked() {
                clicked = Some(Act::More);
            }
        });
    // Esc belongs to the tool in the view, or leaves a text box: it closes the window as it does
    // any other, but not over something typed. (The key itself stays for whoever else reads it.)
    let typed = draft.as_ref().is_some_and(Draft::typed);
    let leaves = closed || (action != ui_kit::Action::None && !(escape && typed));
    app.design_notes_window = Some(w);
    if let Some(draft) = draft {
        app.design_note_drafts.by_design.insert(design, draft);
    }
    if leaves {
        close(app);
    } else if let Some(clicked) = clicked {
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

    fn draft(h: &Harness) -> Option<&Draft> {
        h.app.design_note_drafts.of(h.app.session.uid)
    }

    /// Type `text` as the reason of the note being written.
    fn write(h: &mut Harness, text: &str) {
        let design = h.app.session.uid;
        h.app.design_note_drafts.by_design.get_mut(&design).expect("a note being written").text = text.into();
    }

    /// A design with a box and one note about it, the window open: (harness, context, box, note).
    fn one_note() -> (Harness, egui::Context, u64, u64) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let block = h.app.session.doc.features.last().unwrap().id;
        let note = add(&mut h, "10 mm fits the rail.", &[block]);
        open(&mut h.app, None);
        h.frames(2);
        (h, crate::fonts::test_context(), block, note)
    }

    fn add(h: &mut Harness, text: &str, features: &[u64]) -> u64 {
        h.app.run("design_notes.add", json!({"text": text, "features": features})).unwrap()["entry"]["id"].as_u64().unwrap()
    }

    fn texts(h: &Harness) -> Vec<&str> {
        h.app.session.doc.design_notes.entries.iter().map(|n| n.text.as_str()).collect()
    }

    fn escape(h: &mut Harness) {
        let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![key(true)]);
        h.frame_with(vec![key(false)]);
        h.frames(2);
    }

    /// Whether the text boxes of the note being written are drawn, and the ones of a lost note.
    fn drawn(what: &str) -> bool {
        solidcraft_ui_registry::rect_of(&format!("dialog:{what}")).is_some()
    }

    /// Esc cancels the tool in the view and leaves what was typed on screen; Close keeps it for the
    /// next time, and says so. With nothing typed Esc closes the window as it does any other.
    #[test]
    fn escape_and_close_keep_what_was_typed() {
        let (mut h, ctx, _, _) = one_note();
        act(&mut h.app, &ctx, Act::New);
        write(&mut h, "Half a thought");
        h.app.start("solid.box");
        h.frames(2);
        assert!(h.app.dialog.is_some(), "the tool is open");
        escape(&mut h);
        assert!(h.app.dialog.is_none(), "Esc cancels the tool");
        assert!(h.app.design_notes_window.is_some(), "and the window stays");
        assert_eq!(draft(&h).map(|d| d.text.as_str()), Some("Half a thought"));

        let (x, y) = h.widget(tr!("ui.close")).map(|[x, y]| (x as f32, y as f32)).expect("Close");
        for pressed in [true, false] {
            let pos = egui::pos2(x, y);
            let button = egui::PointerButton::Primary;
            h.frame_with(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }]);
        }
        h.frames(2);
        assert!(h.app.design_notes_window.is_none(), "Close closes");
        assert_eq!(h.app.status.as_ref().map(|(text, _, _)| text.as_str()), Some(tr!("ui.design_notes_waits")));
        open(&mut h.app, None);
        h.frames(2);
        assert_eq!(draft(&h).map(|d| d.text.as_str()), Some("Half a thought"), "it waited");

        act(&mut h.app, &ctx, Act::Discard);
        act(&mut h.app, &ctx, Act::New);
        h.frames(2);
        escape(&mut h);
        assert!(h.app.design_notes_window.is_none() && draft(&h).is_none(), "nothing typed, nothing to wait");
    }

    /// Each design's tab has its own note being written, until the tab closes.
    #[test]
    fn each_tab_keeps_its_own_draft_until_it_closes() {
        let (mut h, ctx, _, _) = one_note();
        let first = h.app.session.uid;
        act(&mut h.app, &ctx, Act::New);
        write(&mut h, "For the first design");
        crate::documents::new_tab(&mut h.app);
        h.app.home.open = false;
        h.frames(2);
        assert_ne!(h.app.session.uid, first);
        assert!(draft(&h).is_none(), "another design has none");
        act(&mut h.app, &ctx, Act::New);
        assert!(crate::documents::active_is_blank(&h.app));
        write(&mut h, "For the second");
        assert!(!crate::documents::active_is_blank(&h.app), "opening a design does not take its tab");
        h.frames(2);
        crate::documents::switch(&mut h.app, 0);
        h.frames(2);
        assert_eq!((h.app.session.uid, draft(&h).map(|d| d.text.as_str())), (first, Some("For the first design")));
        crate::documents::close(&mut h.app, 0, true);
        h.frames(2);
        assert!(h.app.design_note_drafts.of(first).is_none(), "gone with its tab");
        assert_eq!(draft(&h).map(|d| d.text.as_str()), Some("For the second"));
    }

    /// A changed note that is not listed, or is gone, is still on screen: here Show Notes of another
    /// feature and Undo of the note. The text of a note that is gone can be kept as a new one.
    #[test]
    fn a_draft_without_its_note_in_the_list_is_drawn_at_the_top() {
        let (mut h, ctx, block, note) = one_note();
        h.app.run("solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let other = h.app.session.doc.features.last().unwrap().id;
        // (the features' notes: the newest step is this one)
        add(&mut h, "Beside it.", &[other]);
        let gone = add(&mut h, "Written last.", &[block]);
        act(&mut h.app, &ctx, Act::Edit(note));
        write(&mut h, "10 mm fits the new rail.");
        open(&mut h.app, Some(other));
        h.frames(2);
        assert!(drawn("note:design_note_reason") && !drawn("report:design_note_lost"), "the fields are at the top");
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!(texts(&h), ["10 mm fits the new rail.", "Beside it.", "Written last."]);

        open(&mut h.app, None);
        act(&mut h.app, &ctx, Act::Edit(gone));
        write(&mut h, "Written last, and changed.");
        h.app.run("design_notes.delete", json!({"ids": [gone]})).unwrap();
        h.frames(2);
        assert!(drawn("note:design_note_reason") && drawn("report:design_note_lost"), "it says that the note is gone");
        act(&mut h.app, &ctx, Act::KeepAsNew);
        assert_eq!(texts(&h).last(), Some(&"Written last, and changed."));
        assert_eq!(h.app.session.doc.design_notes.entries.last().unwrap().about, [block], "about the same feature");
        assert!(draft(&h).is_none());
    }

    /// Keep never writes over another note that was given the same id, nor over a newer text, and
    /// sends only what was changed.
    #[test]
    fn keep_refuses_another_note_with_the_same_id_and_a_newer_text() {
        let (mut h, ctx, block, note) = one_note();
        act(&mut h.app, &ctx, Act::Edit(note));
        write(&mut h, "Mine");
        h.app.run("design_notes.delete", json!({"ids": [note]})).unwrap();
        // The next note is given the id of the last one.
        let other = DesignNote { at: 1_766_016_000_000, text: "10 mm fits the rail.".into(), ..DesignNote::default() };
        assert_eq!(h.app.session.doc_mut().design_notes.push(other), note);
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!((texts(&h), draft(&h).map(|d| d.text.as_str())), (vec!["10 mm fits the rail."], Some("Mine")));
        act(&mut h.app, &ctx, Act::Discard);

        act(&mut h.app, &ctx, Act::Edit(note));
        write(&mut h, "Mine");
        h.app.run("design_notes.update", json!({"id": note, "text": "Newer"})).unwrap();
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!((texts(&h), draft(&h).map(|d| d.text.as_str())), (vec!["Newer"], Some("Mine")));
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((tr!("ui.design_notes_lost"), true)));
        act(&mut h.app, &ctx, Act::Discard);

        act(&mut h.app, &ctx, Act::Edit(note));
        write(&mut h, "Mine");
        h.app.run("design_notes.update", json!({"id": note, "features": [block]})).unwrap();
        act(&mut h.app, &ctx, Act::Keep);
        let entry = &h.app.session.doc.design_notes.entries[0];
        assert_eq!((entry.text.as_str(), entry.about.as_slice()), ("Mine", [block].as_slice()), "the link added meanwhile stays");
    }

    /// While a note is written, another one cannot be started: it would take its place.
    #[test]
    fn a_second_note_does_not_replace_the_one_being_written() {
        let (mut h, ctx, block, note) = one_note();
        let second = add(&mut h, "Another", &[block]);
        act(&mut h.app, &ctx, Act::Edit(note));
        write(&mut h, "Mine");
        for start in [Act::Edit(second), Act::New] {
            act(&mut h.app, &ctx, start);
            assert_eq!(draft(&h).map(|d| (d.note.as_ref().map(|n| n.id), d.text.as_str())), Some((Some(note), "Mine")));
        }
    }

    /// A new note about a feature that was deleted meanwhile is kept without it, and says so first.
    #[test]
    fn a_new_note_is_kept_without_a_feature_deleted_meanwhile() {
        let (mut h, ctx, block, _) = one_note();
        h.app.run("solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let other = h.app.session.doc.features.last().unwrap().id;
        h.app.run("select.set", json!({"items": [{"type": "feature", "id": block}, {"type": "feature", "id": other}]})).unwrap();
        act(&mut h.app, &ctx, Act::New);
        assert_eq!(draft(&h).map(|d| d.features.clone()), Some(vec![block, other]));
        write(&mut h, "Both stand on the rail.");
        h.frames(2);
        assert!(!drawn("note:design_note_left_out"));
        h.app.run("timeline.delete", json!({"feature": other.to_string()})).unwrap();
        h.frames(2);
        assert!(drawn("note:design_note_left_out"));
        act(&mut h.app, &ctx, Act::Keep);
        let entry = h.app.session.doc.design_notes.entries.last().unwrap();
        assert_eq!((entry.text.as_str(), entry.about.as_slice()), ("Both stand on the rail.", [block].as_slice()));
    }

    /// The text boxes of two notes are different widgets, also of two new ones: Ctrl+Z in one does
    /// not bring back the text of the other.
    #[test]
    fn each_draft_has_text_boxes_of_its_own() {
        let (mut h, ctx, block, note) = one_note();
        let second = add(&mut h, "Another", &[block]);
        let mut ids = std::collections::HashSet::new();
        for start in [Act::New, Act::New, Act::Edit(note), Act::Edit(second)] {
            act(&mut h.app, &ctx, start);
            let (draft, design) = (draft(&h).unwrap(), h.app.session.uid);
            assert!(ids.insert(draft.box_id(design, "text")) && ids.insert(draft.box_id(design, "request")));
            assert_ne!(draft.box_id(design, "text"), draft.box_id(design + 1, "text"));
            act(&mut h.app, &ctx, Act::Discard);
        }
    }

    /// A design still being rebuilt after it was opened takes no note yet: the draft stays, also when
    /// the rebuilt design takes its place, and is kept then. Delete Note waits for the rebuild.
    #[test]
    fn a_note_waits_in_the_window_while_the_design_is_rebuilt() {
        let (mut h, ctx, _, note) = one_note();
        for start in [Act::New, Act::Edit(note)] {
            act(&mut h.app, &ctx, start.clone());
            write(&mut h, "Mine");
            h.app.session.provisional = true;
            act(&mut h.app, &ctx, Act::Keep);
            assert_eq!(draft(&h).map(|d| d.text.as_str()), Some("Mine"), "{start:?}");
            assert!(h.app.rebuild_queue.is_empty(), "{start:?}: nothing waits without its draft");
            assert_eq!(h.app.status.as_ref().map(|(text, _, _)| text.as_str()), Some(tr!("ui.design_notes_rebuilding")));

            let mut rebuilt = solidcraft_engine::Session::default();
            *rebuilt.doc_mut() = (*h.app.session.doc).clone();
            let was = h.app.session.uid;
            assert!(crate::documents::replace_provisional(&mut h.app, rebuilt));
            assert!(!h.app.session.provisional && h.app.session.uid != was);
            act(&mut h.app, &ctx, Act::Keep);
            assert!(draft(&h).is_none() && texts(&h).contains(&"Mine"), "{start:?}: {:?}", texts(&h));
        }
        h.app.session.provisional = true;
        let count = texts(&h).len();
        act(&mut h.app, &ctx, Act::Delete(note));
        assert_eq!(texts(&h).len(), count, "not yet");
        h.app.session.provisional = false;
        crate::file_load::run_after_rebuild(&mut h.app);
        assert!(texts(&h).len() == count - 1 && !h.app.session.doc.design_notes.entries.iter().any(|n| n.id == note));
    }

    /// The reason of a turn's note can be taken out; a note is not emptied altogether.
    #[test]
    fn an_emptied_reason_is_taken_out() {
        let (mut h, ctx, _, _) = one_note();
        let turn = DesignNote { request: "Make a box".into(), text: "Wrong".into(), ..DesignNote::default() };
        let id = h.app.session.doc_mut().design_notes.push(turn);
        act(&mut h.app, &ctx, Act::Edit(id));
        write(&mut h, "");
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!(texts(&h), ["10 mm fits the rail.", ""]);
        assert!(draft(&h).is_none());
        let bare = add(&mut h, "Only this", &[]);
        act(&mut h.app, &ctx, Act::Edit(bare));
        write(&mut h, " ");
        act(&mut h.app, &ctx, Act::Keep);
        assert_eq!(texts(&h).last(), Some(&"Only this"));
        assert!(draft(&h).is_some(), "refused, and still there");
    }

    /// A feature someone named after a command keeps its name in every language, and a long row of
    /// links is cut.
    #[test]
    fn names_are_shown_as_typed_and_long_rows_are_cut() {
        let (mut h, _, block, _) = one_note();
        h.app.run("timeline.rename", json!({"feature": block.to_string(), "name": "Fillet"})).unwrap();
        let gone = (1000..1100).collect();
        h.app.session.doc_mut().design_notes.push(DesignNote { text: "Many".into(), about: gone, ..DesignNote::default() });
        h.app.preferences.language = "de".into();
        h.frames(3);
        let links = solidcraft_ui_registry::handles("dialog:button:");
        assert!(links.iter().any(|(name, _)| name.ends_with(":Fillet")), "not the German word for the command: {links:?}");
        let german = solidcraft_ui_text::scope("de");
        let more = tr!("delete.and_more", count = "88");
        drop(german);
        assert!(h.widget(&more).is_some(), "{more}");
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
        assert_eq!(draft(&h).map(|d| (d.note.clone(), d.features.clone())), Some((None, vec![last])));
        act(&mut h.app, &ctx, Act::Keep);
        assert!(draft(&h).is_some() && h.app.session.doc.design_notes.entries.is_empty(), "an empty note is not kept");
        write(&mut h, "10 mm fits the rail.");
        h.frames(2);
        act(&mut h.app, &ctx, Act::Keep);
        let note = h.app.session.doc.design_notes.entries[0].clone();
        assert_eq!((note.text.as_str(), &note.about), ("10 mm fits the rail.", &vec![last]));
        assert!(draft(&h).is_none());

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
        write(&mut h, "9 mm was loose.");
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
        crate::i18n::install();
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
