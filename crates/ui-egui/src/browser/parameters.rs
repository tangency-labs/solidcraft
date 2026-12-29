//! The Parameters folder of the Browser (#5298): the design's own parameters and the favourites
//! with their values, changed in the row by a double-click. The Parameters window stays the place
//! to add, rename and delete them.

use std::sync::Arc;

use egui::{Rect, pos2};
use serde_json::json;
use solidcraft_engine::cmd::has_parameters_folder;
use solidcraft_engine::doc::{Document, ModelState, ParamRow, expr};
use solidcraft_theme::Tokens;

use super::{Actions, Row, Rows, Spec, is_open, node_row, toggle};
use crate::SolveApp;
use crate::context_menu::{Target, act};
use crate::ui_kit::{Item, Status};

pub(super) const KEY: &str = "parameters";

/// Where a row's name ends and its value's field begins, as a share of the row.
const FIELD_AT: f32 = 0.4;

/// The rows read once per state of the design, and the value being typed.
#[derive(Default)]
pub(super) struct Folder {
    listed: Option<(Arc<Document>, Arc<ModelState>, Arc<Vec<Shown>>)>,
    edit: Option<Edit>,
    /// A value sent to a change that still computes or waits its turn, and that change's serial:
    /// its row shows what was typed, and its field opens again when the change is refused.
    sent: Option<(u64, Edit)>,
    /// What was typed for a change that was refused: its field opens with it once its row is shown.
    refused: Option<Edit>,
}

/// One parameter as its row shows it.
struct Shown {
    name: String,
    expression: String,
    value: String,
    tip: String,
    failed: bool,
    text: bool,
    read_only: bool,
}

struct Edit {
    /// The design it was begun in: the same name in another is another parameter.
    session: u64,
    name: String,
    expression: String,
    focused: bool,
}

impl Folder {
    pub(super) fn editing(&self) -> bool {
        self.edit.is_some()
    }

    /// The rows are out of sight, their field with them: the value being typed is given up.
    pub(super) fn hide(&mut self) {
        self.edit = None;
    }
}

/// Whether the folder lists parameter `name`.
pub(crate) fn lists(doc: &Document, name: &str) -> bool {
    doc.text_param(name).is_some() || doc.favorites.contains(name) || doc.param(name).is_some_and(|p| !p.model)
}

/// A number as a person writes it: at most four decimals, without the zeros at its end.
fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    if text == "-0" { "0".into() } else { text.into() }
}

fn shown(row: ParamRow) -> Shown {
    let value = match (row.display_value.or(row.value), &row.text) {
        (Some(value), _) if row.unit.is_empty() => number(value),
        (Some(value), _) => format!("{} {}", number(value), row.unit),
        (None, Some(text)) => text.clone(),
        (None, None) => "—".into(),
    };
    let text = row.text.is_some();
    // A text built from other parameters shows what it comes to, a plain one itself.
    let built = row.text.as_ref().is_some_and(|text| *text != row.expression);
    let mut tip: Vec<String> = Vec::new();
    if let Some(error) = &row.error {
        tip.push(error.clone());
    }
    if !row.read_only && if text { built } else { !expr::is_literal(&row.expression) } {
        tip.push(format!("{} = {}", row.name, row.expression));
    }
    if !row.comment.is_empty() {
        tip.push(row.comment);
    }
    Shown { failed: row.error.is_some(), tip: tip.join("\n"), value, text, read_only: row.read_only, name: row.name, expression: row.expression }
}

/// The favourites, then the design's own parameters, each in the order the Parameters window has.
fn list(app: &mut SolveApp) -> Arc<Vec<Shown>> {
    let state = app.session.model.state();
    if let Some((doc, read, rows)) = &app.tree.parameters.listed
        && Arc::ptr_eq(doc, &app.session.doc)
        && Arc::ptr_eq(read, &state)
    {
        return rows.clone();
    }
    let mut rows: Vec<ParamRow> = app.session.doc.param_completion_rows_with(Some(&state.driven_params()));
    rows.retain(|row| row.favorite || row.source == "user");
    rows.sort_by_key(|row| !row.favorite);
    let rows = Arc::new(rows.into_iter().map(shown).collect::<Vec<_>>());
    app.tree.parameters.listed = Some((app.session.doc.clone(), state, rows.clone()));
    rows
}

pub(super) fn rows(app: &mut SolveApp, rows: &mut Rows<'_>, depth: usize, acts: &mut Actions) {
    if !has_parameters_folder(&app.session.doc) {
        app.tree.parameters = Folder::default();
        return;
    }
    let open = is_open(app, KEY, false);
    let r = node_row(
        rows,
        Spec { key: KEY, ..Default::default() },
        Row { depth, fold: Some(open), icon: "params", label: tr!("ui.parameters"), handle: Some(KEY), ..Default::default() },
    );
    if r.fold || r.clicked {
        toggle(app, KEY, false);
    }
    if let Some(at) = r.secondary {
        acts.menu = Some((at, Target::Parameters));
    }
    if !open {
        app.tree.parameters.hide();
        return;
    }
    let uid = app.session.uid;
    let listed = list(app);
    // A change given up while it waited (Cancel in the operations panel) has no outcome to wait for.
    if app.tree.parameters.sent.as_ref().is_some_and(|(serial, e)| e.session != uid || !app.heavy_waiting(*serial)) {
        app.tree.parameters.sent = None;
    }
    // Unless another value is typed by now.
    if let Some(refused) = app.tree.parameters.refused.take()
        && app.tree.parameters.edit.is_none()
    {
        app.tree.parameters.edit = Some(refused);
    }
    let mut edited = false;
    for parameter in listed.iter() {
        let key = format!("parameter:{}", parameter.name);
        let editing = app.tree.parameters.edit.as_ref().is_some_and(|e| e.session == uid && e.name == parameter.name);
        let sent = app.tree.parameters.sent.as_ref().filter(|(_, e)| e.name == parameter.name).map(|(_, e)| e.expression.clone());
        let r = node_row(
            rows,
            Spec { key: &key, ..Default::default() },
            Row {
                depth: depth + 1,
                icon: "params",
                label: &parameter.name,
                name: true,
                handle: Some(&key),
                secondary: if editing { "" } else { sent.as_deref().unwrap_or(&parameter.value) },
                tip: (!parameter.tip.is_empty()).then_some(parameter.tip.as_str()),
                status: parameter.failed.then_some(Status::Error),
                ..Default::default()
            },
        );
        if r.double {
            edit(app, &parameter.name);
        }
        if let Some(at) = r.secondary {
            acts.menu = Some((at, Target::Parameter { name: parameter.name.clone() }));
        }
        if editing {
            edited = true;
            if let Some(label) = r.label_rect {
                field(app, rows.ui(), label, parameter);
            }
        }
    }
    // A parameter deleted or renamed, or another design shown, while its value was typed.
    if !edited && app.tree.parameters.edit.as_ref().is_some_and(|e| e.session != uid || !listed.iter().any(|p| p.name == e.name)) {
        app.tree.parameters.edit = None;
    }
}

/// Type a new value for parameter `name` in its row. A driven dimension has none to type, and
/// while a command's window is open the value waits for it, as a rename does.
pub(crate) fn edit(app: &mut SolveApp, name: &str) {
    if app.dialog.is_some() {
        return;
    }
    let Some(expression) = list(app).iter().find(|p| p.name == name && !p.read_only).map(|p| p.expression.clone()) else { return };
    app.tree.parameters.edit = Some(Edit { session: app.session.uid, name: name.to_owned(), expression, focused: false });
}

/// The value's field over the end of the row: Enter or a click elsewhere keeps what was typed,
/// Escape gives it up. A value the design refuses stays open, and the status line says why.
fn field(app: &mut SolveApp, ui: &mut egui::Ui, label: Rect, parameter: &Shown) {
    let Some(mut edit) = app.tree.parameters.edit.take() else { return };
    let t = Tokens::get();
    let at = Rect::from_min_max(pos2(label.left() + label.width() * FIELD_AT, label.top()), label.max);
    ui.painter().rect_filled(Rect::from_min_max(pos2(at.left() - t.space_3, at.top()), at.max), t.radius_sm, t.field);
    let id = ui.scope_id().with(("browser_parameter", &edit.name));
    // In a place of its own, so the rows below keep theirs.
    let mut place = ui.new_child(egui::UiBuilder::new().max_rect(at));
    let response = crate::ui_kit::inline_name(&mut place, at, id, &mut edit.expression);
    crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    crate::scenario::publish_handle(&format!("parameter_value:{}", edit.name), at.center());
    let was_focused = edit.focused;
    if !edit.focused {
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let end = egui::text::CCursor::new(edit.expression.chars().count());
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
        state.store(ui.ctx(), id);
        response.request_focus();
        ui.ctx().request_repaint();
        edit.focused = true;
    }
    // A text is typed as it is; anywhere else names and units are offered.
    let completed = !parameter.text && crate::params_dialog::complete(ui, &response, &mut edit.expression);
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return;
    }
    let left = was_focused && response.lost_focus() && !ui.memory(|m| m.has_focus(id));
    if completed || !(left || ui.input(|i| i.key_pressed(egui::Key::Enter))) {
        app.tree.parameters.edit = Some(edit);
        return;
    }
    // A text goes to the design as it is typed, and may be empty.
    let expression = if parameter.text { edit.expression.as_str() } else { edit.expression.trim() };
    if expression == parameter.expression || (expression.is_empty() && !parameter.text) {
        return;
    }
    let serial = crate::operations::serial();
    let result = app.run_heavy_as("parameters.change", json!({ "name": edit.name, "expression": expression }), serial);
    if result.is_err() {
        edit.focused = false;
        app.tree.parameters.edit = Some(edit);
    } else if app.heavy_waiting(serial) {
        app.tree.parameters.sent = Some((serial, edit));
    }
}

/// The change `serial` has run: one refused opens its value's field again with what was typed, at
/// once or when its row is shown again.
pub(crate) fn heavy_finished(app: &mut SolveApp, serial: u64, refused: bool) {
    let folder = &mut app.tree.parameters;
    let Some((_, mut edit)) = folder.sent.take_if(|(sent, _)| *sent == serial) else { return };
    if refused {
        edit.focused = false;
        folder.refused = Some(edit);
    }
}

/// The menu of a parameter's row.
pub(crate) fn items(app: &SolveApp, name: &str) -> Vec<Item> {
    let driven = app.session.doc.is_driven_param(name);
    let mut items =
        vec![Item::action("ui.editParameterValue", tr!("browser.edit_parameter_value"), "edit").with(json!({ "name": name })).on_if(!driven)];
    items.extend(folder_items());
    items
}

/// The menu of the folder.
pub(crate) fn folder_items() -> Vec<Item> {
    vec![act("parameters.change", "Change Parameters", "params")]
}

/// The rows' tooltips as last listed.
#[cfg(test)]
pub(crate) fn tips(app: &SolveApp) -> Vec<String> {
    app.tree.parameters.listed.iter().flat_map(|(_, _, rows)| rows.iter().map(|row| row.tip.clone())).collect()
}
