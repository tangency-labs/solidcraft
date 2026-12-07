//! The Revision Tag tool (#19033). Each click on the sheet places a tag for the drawing's newest
//! revision where it was clicked, until Esc or Finish, and the tag is drawn under the pointer as it
//! will be placed. A selected tag (a click on it, a double-click or its Browser row) shows the same
//! panel, to change its size or text. Every change is one `drawing.revision.tag.*` command; the
//! record checks what is typed.
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::ids;
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{
    SolveApp,
    drawing_sheet_page::{Marks, OnScreen},
    ui_kit::{self, Button},
};

/// The panel's fields as typed, for the tag they were filled from (none while placing).
#[derive(Default)]
pub(super) struct Draft {
    tag: Option<u64>,
    /// The tag's size and text as they were filled from: an undo that changes them refills the
    /// fields, so an untouched OK can't send back what the undo took away.
    filled_from: Option<(f64, Option<String>)>,
    size: String,
    text: String,
    /// The preview last worked out while placing. A pointer move only shifts it.
    shown: Option<Shown>,
}

/// A preview of the tag about to be placed, as the sheet will draw it, set at paper point `at`.
struct Shown {
    /// What it was worked out for: the row, the sheet, the size and text typed, and the design's
    /// revision (an undo or a change to the row's revision makes it out of date).
    key: (u64, u64, String, String, u64),
    at: Vec2,
    marks: Option<Marks>,
    /// Its text waited for a font to fall back to: drawn again each frame until the font is found,
    /// so the finished tag replaces the textless one.
    waiting: bool,
}

/// How finely a preview's letters are flattened, on paper, as the Note tool's are.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;

/// A typed size as the command takes it: a number when it reads as one, else the text, which the
/// record refuses with its own words.
fn size_value(typed: &str) -> Value {
    typed.parse::<f64>().ok().filter(|size| size.is_finite()).map_or_else(|| Value::String(typed.into()), Value::from)
}

/// What `drawing.revision.tag.add` takes for a tag bound to `row` at `point` on `sheet`, with the
/// size and text typed when there are any (else the record's size, and the row's revision).
fn add_params(draft: &Draft, row: u64, sheet: u64, point: Vec2) -> Value {
    let mut params = json!({"row": ids::encode(row), "sheet": ids::encode(sheet), "at": [point.x, point.y]});
    let size = draft.size.trim();
    if !size.is_empty() {
        params["size_mm"] = size_value(size);
    }
    if !draft.text.is_empty() {
        params["text"] = draft.text.clone().into();
    }
    params
}

fn field(ui: &mut egui::Ui, label: &str, name: &str, value: &mut String, hint: &str) {
    let response = ui_kit::row(ui, label, |ui| ui_kit::text_field_reserving(ui, value, hint, 0.0).1);
    crate::scenario::publish_rect(&format!("drawing:revision_tag:{name}"), response.rect);
}

/// What the panel says without a revision row to tag: where to add one. The ribbon's own entries
/// for it are still planned (#4894), so it names Add Revision in command search, each by the label
/// the app shows.
pub(crate) fn no_revision_note() -> String {
    let label = |id| solidcraft_ui_text::tr_label(solidcraft_engine::find_command(id).map_or("", |c| c.label)).to_string();
    let (search, command) = (label("ui.palette"), label("drawing.revision.add"));
    tr!("ui.drawing_revision_tag.no_revision", search = &search, command = &command)
}

pub(super) fn panel(app: &mut SolveApp, ui: &mut egui::Ui, selected: Option<u64>) {
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    let tag = selected.and_then(|id| drawing.revision_tag(id).cloned());
    if selected.is_some() && tag.is_none() {
        close_panel(app);
        return;
    }
    let stored = tag.as_ref().map(|tag| (tag.size_mm, tag.text.clone()));
    if app.drawing_workspace.revision_tag.as_ref().is_none_or(|draft| draft.tag != selected || draft.filled_from != stored) {
        let draft = tag.as_ref().map(|tag| Draft {
            tag: selected,
            filled_from: stored.clone(),
            size: tag.size_mm.to_string(),
            text: tag.text.clone().unwrap_or_default(),
            ..Draft::default()
        });
        app.drawing_workspace.revision_tag = Some(draft.unwrap_or_default());
    }
    let revision = |row: u64| drawing.revisions.rows().iter().find(|r| r.id == row).map_or("", |r| r.revision.as_str());
    let newest = drawing.revisions.newest(None);
    let note = match (&tag, newest) {
        (Some(tag), _) => match &tag.lost {
            Some(lost) => tr!("ui.drawing_revision_tag.lost", revision = lost.as_str()),
            None => tr!("ui.drawing_revision_tag.shows", revision = revision(tag.row)),
        },
        (None, Some(row)) => tr!("ui.drawing_revision_tag.place", revision = row.revision.as_str()),
        (None, None) => no_revision_note(),
    };
    let fields = tag.is_some() || newest.is_some();
    let (close, save) = super::inset(ui, |ui| {
        ui_kit::text(ui, &note, ui_kit::Text::Note("drawing_revision_tag_note"));
        if fields && let Some(draft) = app.drawing_workspace.revision_tag.as_mut() {
            field(ui, tr!("ui.drawing_panel.size"), "size", &mut draft.size, tr!("ui.drawing_panel.default"));
            // A lost tag shows its lost revision whatever its text says (`RevisionRecord::tag_text`).
            let lost = tag.as_ref().is_some_and(|tag| tag.lost.is_some());
            ui.add_enabled_ui(!lost, |ui| field(ui, tr!("ui.drawing_panel.text"), "text", &mut draft.text, ""));
            if !lost {
                ui_kit::text(ui, tr!("ui.drawing_revision_tag.text_hint"), ui_kit::Text::Note("drawing_revision_tag_text_hint"));
            }
        }
        // A placing tool ends with Finish (D08); a placed tag's options with Cancel and OK, as a note's do.
        if tag.is_none() {
            return (super::panels::finish_placement(ui), false);
        }
        ui.separator();
        ui.horizontal(|ui| {
            (ui_kit::button(ui, tr!("ui.cancel"), Button::Normal).clicked(), ui_kit::button(ui, tr!("ui.heading_ok"), Button::Normal).clicked())
        })
        .inner
    });
    if close {
        close_panel(app);
        return;
    }
    let (Some(tag), Some(draft), true) = (tag, app.drawing_workspace.revision_tag.as_ref(), save) else { return };
    // Only what changed: an empty size keeps the tag's; an empty text shows the revision again.
    let mut set = Map::new();
    let size = draft.size.trim();
    if !size.is_empty() && size != tag.size_mm.to_string() {
        set.insert("size_mm".into(), size_value(size));
    }
    let text = Some(draft.text.clone()).filter(|text| !text.is_empty());
    if text != tag.text {
        set.insert("text".into(), text.map_or(Value::Null, Value::String));
    }
    if set.is_empty() {
        close_panel(app);
        return;
    }
    match app.run("drawing.revision.tag.edit", json!({"tag": ids::encode(tag.id), "set": set})) {
        Ok(_) => {
            close_panel(app);
        }
        Err(error) => app.set_status(error, true),
    }
}

/// While placing: the tag at the pointer as the sheet will draw it, in the accent colour as every
/// preview on the sheet is, and a click places it. Nothing is placed without a revision row.
pub(crate) fn on_sheet(app: &mut SolveApp, painter: &egui::Painter, at: OnScreen, point: Vec2, sheet: u64, clicked: bool) {
    let Some(row) = app.session.drawing("drawing.inspect").ok().and_then(|drawing| drawing.revisions.newest(None).map(|row| row.id)) else {
        return;
    };
    let mut draft = app.drawing_workspace.revision_tag.take().unwrap_or_default();
    let params = add_params(&draft, row, sheet, point);
    // Worked out once for what is typed, on a copy of the session, and then only moved with the
    // pointer: a tag's drawing doesn't depend on where it sits.
    let key = (row, sheet, draft.size.trim().to_owned(), draft.text.clone(), app.session.revision);
    if draft.shown.as_ref().is_none_or(|shown| shown.key != key || shown.waiting) {
        let (marks, waiting) = match solidcraft_engine::drawing_scene::revision_tag_preview_scene(&app.session, &params) {
            Ok((scene, waiting)) => (Some(Marks::of(&scene, 0, PREVIEW_TOLERANCE_MM)), waiting),
            Err(_) => (None, false),
        };
        if waiting {
            painter.ctx().request_repaint();
        }
        draft.shown = Some(Shown { key, at: point, marks, waiting });
    }
    if let Some(Shown { at: drawn_at, marks: Some(marks), .. }) = &draft.shown {
        at.paint_preview(painter, marks, point - *drawn_at, Tokens::get().accent);
    }
    app.drawing_workspace.revision_tag = Some(draft);
    if clicked && let Err(error) = app.run("drawing.revision.tag.add", params) {
        app.set_status(error, true);
    }
}
