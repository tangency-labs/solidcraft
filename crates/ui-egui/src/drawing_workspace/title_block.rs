//! The Title Block window (#19010): every text cell of a sheet's title block, the value it reads
//! and where that value comes from, and the drawing properties the cells read, in one kit window.
//! A double-click on the block where no text can be typed in place (the projection symbol, a logo,
//! a value on several lines, the lines between cells) opens it, and so does the block's row in the
//! Drawing Browser. A single-line text cell is still typed over where it is
//! ([`super::edit_title_cell`]), by the same rule ([`typed_over`]).
//!
//! OK and Apply run `drawing.properties.set` and `drawing.sheet.set` for the fields edited, in one
//! undo step; Cancel, the close button and Esc change nothing. The cells' values are read when the
//! window opens, after Apply and when the drawing changes under it (an undo): reading them can weigh
//! the model (a cell that shows its mass). A field not edited then shows the drawing as it now is.

use std::sync::Arc;

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::drawing::Drawing;
use solidcraft_engine::doc::ids::encode;
use solidcraft_engine::doc::metadata::{Owner, keys};
use solidcraft_engine::geom::cell::{Content, Part, Source};
use solidcraft_engine::geom::title_block::{CellKind, TitleBlock};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_ui_text::Msg;

use crate::{SolveApp, ui_kit};

/// A text cell as the window edits it.
struct Cell {
    name: String,
    /// What the block calls it (its label, else its name), as the in-place box is headed.
    label: String,
    /// The value it reads with no text typed over it: its field's hint.
    own: String,
    /// The text typed over it, as edited; empty for none.
    typed: String,
    /// The text typed over it as the window read it: `typed` differs once it is edited.
    read: String,
    /// Where its value comes from ([`sources`]).
    sources: Vec<Msg>,
}

/// A drawing property the block's cells read, as the window edits it.
struct Property {
    key: &'static str,
    label: &'static str,
    value: String,
    /// Its value as the window read it: `value` differs once it is edited.
    read: String,
}

/// The open window: its sheet, what it edits, and where it opened. Every app window draws the
/// drawing's cards, so like the Add Sheet card it paints only in the one it opened in.
pub(crate) struct Draft {
    document: u64,
    drawing: u64,
    sheet: u64,
    window: solidcraft_views::WindowId,
    properties: Vec<Property>,
    cells: Vec<Cell>,
    /// The design the fields were read from: another one (an undo, a redo) reads them again.
    doc: Arc<Document>,
    /// Why the last OK or Apply was refused.
    error: Option<String>,
}

/// What text typed over a cell that reads `own` leaves on it: none for no text, or for the cell's
/// own value typed back (the cell then shows that value again), else the text, trimmed. One rule
/// for this window and the in-place box.
pub(crate) fn typed_over<'t>(own: &str, typed: &'t str) -> Option<&'t str> {
    let typed = typed.trim();
    (!typed.is_empty() && typed != own).then_some(typed)
}

/// The text cells of sheet `sheet` of the open drawing as `drawing.inspect` lists them:
/// `{name, text, value?}`, `value` being the cell's own value when text is typed over it. One reader
/// for this window and the in-place box.
pub(crate) fn shown_cells(app: &mut SolveApp, sheet: u64) -> Result<Vec<Value>, String> {
    let read = app.run("drawing.inspect", json!({}))?;
    let id = encode(sheet);
    let listed = read["sheets"].as_array().and_then(|sheets| sheets.iter().find(|s| s["id"].as_str() == Some(id.as_str())));
    Ok(listed.and_then(|sheet| sheet["title_block_cells"].as_array().cloned()).unwrap_or_default())
}

/// Where `content`'s value comes from, as the window says it: each source once, in the order its
/// fields come; text with no field is typed text only.
pub(crate) fn sources(content: &Content) -> Vec<Msg> {
    let mut out = Vec::new();
    for part in &content.0 {
        let Part::Field { source, key, .. } = part else { continue };
        let id = match source {
            Source::Component => msg!("ui.drawing_title_block.from_model"),
            Source::Drawing if property(key).is_some() => msg!("ui.drawing_title_block.from_properties"),
            Source::Drawing => msg!("ui.drawing_title_block.from_drawing"),
            Source::Sheet => msg!("ui.drawing_title_block.from_sheet"),
            Source::Revision => msg!("ui.drawing_title_block.from_revision"),
            Source::Prompt => msg!("ui.drawing_title_block.from_prompt"),
            Source::Row => continue,
        };
        if !out.contains(&id) {
            out.push(id);
        }
    }
    if out.is_empty() {
        out.push(msg!("ui.drawing_title_block.typed_only"));
    }
    out
}

/// The drawing property a `drawing` field reads, by its key: its number is its part number, and
/// `properties.<key>` the property itself. None for its name and language, which aren't properties.
fn property(field: &str) -> Option<&str> {
    match field {
        "number" => Some("part_number"),
        "organization" | "author" | "project" => Some(field),
        _ => field.strip_prefix("properties."),
    }
}

/// The design properties `block`'s cells read from the drawing, in the design properties' order.
pub(crate) fn properties(block: &TitleBlock) -> Vec<&'static str> {
    let read: Vec<&str> = block
        .cells
        .iter()
        .filter_map(|cell| if let CellKind::Text(text) = &cell.kind { Some(&text.content.0) } else { None })
        .flatten()
        .filter_map(|part| match part {
            Part::Field { source: Source::Drawing, key, .. } => property(key),
            _ => None,
        })
        .collect();
    keys(Owner::Design).map(|key| key.name).filter(|name| read.contains(name)).collect()
}

impl Draft {
    /// The window's fields for sheet `sheet` of the open drawing, as it is now: none without the
    /// sheet or its title block.
    fn read(app: &mut SolveApp, sheet: u64) -> Option<Draft> {
        let drawing = app.session.drawing("drawing.inspect").ok()?.clone();
        let block = drawing.sheets.iter().find(|record| record.id == sheet)?.title_block.clone()?;
        let shown = shown_cells(app, sheet).ok()?;
        // A cell that shows a logo has no text, and `drawing.inspect` leaves it out.
        let cells = block
            .cells
            .iter()
            .filter_map(|cell| {
                let CellKind::Text(text) = &cell.kind else { return None };
                let listed = shown.iter().find(|listed| listed["name"].as_str() == Some(cell.name.as_str()))?;
                let typed = listed["value"].is_string().then(|| listed["text"].as_str()).flatten().unwrap_or_default();
                Some(Cell {
                    name: cell.name.clone(),
                    label: cell.label.as_ref().map_or_else(|| cell.name.clone(), |label| label.text.clone()),
                    own: listed["value"].as_str().or(listed["text"].as_str()).unwrap_or_default().to_owned(),
                    typed: typed.to_owned(),
                    read: typed.to_owned(),
                    sources: sources(&text.content),
                })
            })
            .collect();
        let labels: Vec<_> = keys(Owner::Design).map(|key| (key.name, key.label)).collect();
        let properties = properties(&block)
            .into_iter()
            .filter_map(|key| {
                let label = labels.iter().find(|(name, _)| *name == key)?.1;
                let value = drawing.properties.text(key).unwrap_or_default().to_owned();
                Some(Property { key, label, read: value.clone(), value })
            })
            .collect();
        Some(Draft {
            document: app.session.uid,
            drawing: drawing.id,
            sheet,
            window: app.view_windows.current_window(),
            properties,
            cells,
            // Read after the cells: reading them must not count as a change of the design.
            doc: app.session.doc.clone(),
            error: None,
        })
    }

    /// The window's fields read again from the drawing as it now is, the edited ones kept as they
    /// were edited: None without the sheet or its title block.
    fn reread(self, app: &mut SolveApp) -> Option<Draft> {
        let mut fresh = Draft::read(app, self.sheet)?;
        for edited in self.properties.into_iter().filter(|property| property.value != property.read) {
            if let Some(property) = fresh.properties.iter_mut().find(|property| property.key == edited.key) {
                property.value = edited.value;
            }
        }
        for edited in self.cells.into_iter().filter(|cell| cell.typed != cell.read) {
            if let Some(cell) = fresh.cells.iter_mut().find(|cell| cell.name == edited.name) {
                cell.typed = edited.typed;
            }
        }
        fresh.window = self.window;
        fresh.error = self.error;
        Some(fresh)
    }

    /// The commands that make the drawing what the edited fields say, set against the drawing as it
    /// is now: its changed properties, then the changed text over its cells. A field not edited
    /// sends nothing, so a value the window read stays as it is stored: a property not edited holds
    /// the drawing's value, as the window reads its fields again whenever the design changes under
    /// it. None when nothing changed.
    fn steps(&self, drawing: &Drawing) -> Vec<(&'static str, Value)> {
        let mut steps = Vec::new();
        let values: Map<String, Value> = self
            .properties
            .iter()
            .filter(|property| property.value != drawing.properties.text(property.key).unwrap_or_default())
            .map(|property| (property.key.to_owned(), json!(property.value)))
            .collect();
        if !values.is_empty() {
            steps.push(("drawing.properties.set", json!({"values": values})));
        }
        let Some(sheet) = drawing.sheets.iter().find(|record| record.id == self.sheet) else { return steps };
        let texts: Map<String, Value> = self
            .cells
            .iter()
            .filter(|cell| cell.typed != cell.read)
            .filter_map(|cell| {
                let wanted = typed_over(&cell.own, &cell.typed);
                (wanted != sheet.title_block_overrides.get(&cell.name).map(String::as_str))
                    .then(|| (cell.name.clone(), wanted.map_or(Value::Null, |text| json!(text))))
            })
            .collect();
        if !texts.is_empty() {
            steps.push(("drawing.sheet.set", json!({"sheet": encode(self.sheet), "title_block_overrides": texts})));
        }
        steps
    }
}

/// Open the window on sheet `sheet` of the open drawing, when it has a title block (true: opened).
/// As every editor of the sheet's objects does, an open sketch finishes first and the right panel
/// closes.
pub(crate) fn open(app: &mut SolveApp, sheet: u64) -> bool {
    let has_block = app.session.drawing("drawing.inspect").is_ok_and(|d| d.sheets.iter().any(|s| s.id == sheet && s.title_block.is_some()));
    let entry = json!({"sheet": encode(sheet), "title_block_overrides": {}});
    if !has_block || !super::prepare_editor_with(app, "drawing.sheet.set", &entry) {
        return false;
    }
    let Some(draft) = Draft::read(app, sheet) else { return false };
    super::close_panel(app);
    app.drawing_workspace.title_block = Some(draft);
    true
}

/// A double-click at `point` on the paper of sheet `sheet` that the in-place box didn't take: the
/// window opens when `point` is on the sheet's title block.
pub(crate) fn open_on(app: &mut SolveApp, sheet: u64, point: Vec2) -> bool {
    let on_block = app.session.drawing("drawing.inspect").is_ok_and(|d| {
        d.sheets.iter().find(|s| s.id == sheet).and_then(|s| s.title_block_outline().ok().flatten()).is_some_and(|outline| outline.contains(point))
    });
    on_block && open(app, sheet)
}

impl Cell {
    /// Whether the window says the cell is overridden: text typed over it that it keeps, even when
    /// the value it reads without that text is empty.
    fn overridden(&self) -> bool {
        typed_over(&self.own, &self.typed).is_some()
    }
}

/// The open window's field labelled `label` as it reads now, and whether it says its cell is
/// overridden (for the tests).
#[cfg(test)]
pub(crate) fn field(app: &SolveApp, label: &str) -> Option<(String, bool)> {
    let draft = app.drawing_workspace.title_block.as_ref()?;
    let property = draft.properties.iter().find(|property| solidcraft_ui_text::tr_by_id(property.label) == label);
    property
        .map(|property| (property.value.clone(), false))
        .or_else(|| draft.cells.iter().find(|cell| cell.label == label).map(|cell| (cell.typed.clone(), cell.overridden())))
}

/// Whether the window is open.
#[cfg(test)]
pub(crate) fn is_open(app: &SolveApp) -> bool {
    app.drawing_workspace.title_block.is_some()
}

/// The open window, if any. Its design switched away, its drawing closed, or its sheet or title
/// block gone (an undo) closes it.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut draft) = app.drawing_workspace.title_block.take() else { return };
    if draft.window != app.view_windows.current_window() {
        app.drawing_workspace.title_block = Some(draft);
        return;
    }
    let drawing = app.session.doc.drawing(draft.drawing).cloned();
    let here = draft.document == app.session.uid
        && super::active(app)
        && app.session.open_drawing == Some(draft.drawing)
        && drawing.as_ref().is_some_and(|d| d.sheets.iter().any(|s| s.id == draft.sheet && s.title_block.is_some()));
    let Some(mut drawing) = drawing.filter(|_| here) else { return };
    if !Arc::ptr_eq(&draft.doc, &app.session.doc) {
        // The design changed under the window (an undo, a redo, a box typed in place).
        let Some(fresh) = draft.reread(app) else { return };
        draft = fresh;
        let Some(now) = app.session.doc.drawing(draft.drawing).cloned() else { return };
        drawing = now;
    }
    let changed = !draft.steps(&drawing).is_empty();
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique(("sc_drawing_title_block", draft.sheet)), "drawing_edit_table", tr!("ui.drawing_title_block.title"))
            .fields()
            .actions(tr!("ui.heading_ok"), tr!("ui.cancel"), Some(tr!("ui.apply")))
            .apply_enabled(changed)
            .show(ctx, true, |ui| body(ui, &mut draft));
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if matches!(action, ui_kit::Action::Ok | ui_kit::Action::Apply) {
        match app.run_as_one(&draft.steps(&drawing)) {
            Ok(()) if action == ui_kit::Action::Ok => return,
            // Apply keeps the window, its fields read again from the drawing as it now is.
            Ok(()) => draft = Draft::read(app, draft.sheet).unwrap_or(draft),
            Err(error) => draft.error = Some(error),
        }
    }
    app.drawing_workspace.title_block = Some(draft);
}

/// The window's fields: the drawing properties the block reads, then each text cell with where its
/// value comes from.
fn body(ui: &mut egui::Ui, draft: &mut Draft) {
    if !draft.properties.is_empty() {
        ui_kit::section_heading(ui, tr!("ui.drawing_title_block.properties"));
        for property in &mut draft.properties {
            ui.push_id(property.key, |ui| {
                ui_kit::text_row(ui, solidcraft_ui_text::tr_by_id(property.label), &mut property.value, "");
            });
        }
        ui_kit::text(ui, tr!("ui.drawing_title_block.properties_note"), ui_kit::Text::Note("drawing_title_block_properties"));
    }
    ui_kit::section_heading(ui, tr!("ui.drawing_title_block.cells"));
    for cell in &mut draft.cells {
        ui.push_id(cell.name.clone(), |ui| {
            ui_kit::text_row(ui, &cell.label, &mut cell.typed, &cell.own);
            let from: Vec<&str> = cell.sources.iter().copied().map(solidcraft_ui_text::tr).collect();
            ui_kit::caption(ui, &cell.label, &from.join(" · "));
            // D26's state word, with what clearing the text brings back.
            if cell.overridden() {
                ui_kit::caption(ui, &cell.label, &tr!("ui.drawing_title_block.overridden", value = &cell.own));
            }
        });
    }
    if let Some(error) = &draft.error {
        ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
    }
}
