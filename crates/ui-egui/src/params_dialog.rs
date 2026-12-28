//! The Change Parameters dialog and parameter-name autocomplete for expression boxes.
//!
//! A window over the engine's `parameters.*` commands: Named contains key parameters once,
//! followed by other named parameters. Dimensions indexes automatic labels by their owner.
//! The Name heading sorts each band by name
//! in natural order (#8563). Expressions validate as you type
//! (`expr.evaluate`) with a live model preview; Enter or leaving the field applies them.
//! With "Apply each change as you leave its field" off (a remembered preference, #9279), they
//! wait instead, without a preview, until Apply or OK sets them in one `parameters.change`.
//! Escape closes the window and discards pending edits and their preview (a larger text field
//! open over the rows closes first, and the window stays open, #28413); Cancel and Escape also
//! put back the expressions applied live since the dialog opened, in one undo step (#15377).
//! Import and export go through `parameters.import` / `parameters.export`.
//!
//! [`complete`] adds suggestions (parameters, functions, units) under any expression box: the
//! names come from `parameters.complete`, cached per document revision by [`publish`].

use crate::ui_kit::BackingTooltipExt as _;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::doc::expr;

use crate::SolveApp;
use crate::ui_kit;

#[path = "params/mod.rs"]
mod params;
#[path = "params_named.rs"]
mod redesign;

/// What Import reads. The picker must list them: on macOS, files of a type no filter names
/// can't be picked (#3216).
pub(crate) const IMPORT_TYPES: &[&str] = &["csv", "json"];

/// The units a user parameter's Unit cell offers and reads back: every unit expressions know, in
/// their table's order (lengths, angles, masses, volumes, areas: `expr::UNITS`, so the first is
/// mm), then none and text. The cell still shows a row's own unit when it is a spelling the table
/// doesn't have (`degrees`, set by a command).
const UNITS: [&str; expr::UNITS.len() + 2] = {
    let mut names = [""; expr::UNITS.len() + 2];
    let mut i = 0;
    while i < expr::UNITS.len() {
        names[i] = expr::UNITS[i].0;
        i += 1;
    }
    names[i + 1] = "text";
    names
};

/// Dialog state (what is being typed; the parameters themselves live in the document).
#[derive(Default)]
pub struct ParamsDialog {
    redesign: redesign::State,
    workbench: params::State,
    pub filter: String,
    /// The order by name inside each band (#8563), remembered across openings.
    pub(crate) sort: ui_kit::Sort,
    reset_scroll: bool,
    /// Expressions being edited, by parameter name.
    pub editing: std::collections::BTreeMap<String, String>,
    /// Expressions applied live since the dialog opened (#15377), by parameter name: the one the
    /// parameter had before the first, and the one the design listed right after the last, read
    /// before anything else can change it. Cancel and Escape put the first back.
    applied: std::collections::BTreeMap<String, (String, String)>,
    /// Expressions applied and still computing off the window thread, by parameter name: their
    /// rows show them until the change is in.
    pub(crate) applying: std::collections::BTreeMap<String, String>,
    /// OK was pressed while a deferred `parameters.change` is still computing: keep the dialog
    /// open until it finishes so any refusal stays visible here, and close once it succeeds.
    pub(crate) close_after_apply: bool,
    /// Comments being edited, by parameter name.
    pub comments: std::collections::BTreeMap<String, String>,
    /// A parameter being renamed: (old name, new name).
    pub renaming: Option<(String, String)>,
    /// The band the rename was started in; each editor retains its own grid focus.
    pub rename_table: String,
    pub new_name: String,
    pub adding: bool,
    /// Destination group for the open add-row draft (`None` = User Parameters).
    new_group: Option<u64>,
    pub focus_new: bool,
    pub new_unit: usize,
    pub new_expr: String,
    pub new_comment: String,
    /// The last error from an action in the dialog.
    pub error: Option<String>,
    /// What the last action has to say where nothing failed (an export that wrote no parameter,
    /// #28815): shown as a hint, not as an error.
    pub notice: Option<String>,
    /// Why adding the add row's draft was refused, kept while the draft and the design document
    /// stay.
    new_refused: Option<NewRefused>,
    /// The expression edit to preview: (name, expression).
    pub preview: Option<(String, String)>,
    /// Whether an expression box set the preview this frame (else it ends with the edit).
    previewing: bool,
    /// Which opening of the window this is: each section's grid keeps its cursor and edit under
    /// it, so a window opened again starts clean.
    opening: u64,
    /// The sections whose grids were drawn, so closing the window forgets their state.
    grids: Vec<String>,
    /// The cell being typed in (section, parameter, column) and the draft it held before, which
    /// is what the cell holds until the edit commits: `editing` and `comments` show the typing.
    typing: Option<(String, String, usize, Option<String>)>,
    /// The rows as the engine listed them at one `(document_id, model_revision)` of the design
    /// (#2723, #28252): listing evaluates every parameter, so it happens when the design or
    /// active document changes, not on view-only updates or every frame.
    listed: Option<((String, u64), Arc<Vec<Row>>)>,
    user_groups: Vec<solidcraft_engine::doc::UserParameterGroup>,
    group_paths: std::collections::BTreeMap<u64, String>,
    group_name: Option<redesign::GroupNameDraft>,
    group_action: Option<(&'static str, Value)>,
    /// The add row's live check, by `((document_id, model_revision), unit, expression)`.
    new_check: Option<(((String, u64), String, String), Result<String, String>)>,
    /// Cached `expr.evaluate` results while editing expressions, scoped to
    /// `(document_id, model_revision)` and keyed by `(unit, expression)` (#28252).
    expr_cache: Option<((String, u64), std::collections::HashMap<(String, String), Result<String, String>>)>,
    /// How many times the rows were listed, the add row checked, and edit expressions evaluated
    /// (for the tests).
    pub lists: u32,
    pub checks: u32,
    pub edit_checks: u32,
    /// Each section band starts open and remembers its state while the dialog is open.
    bands: std::collections::HashMap<String, bool>,
    /// Closed from outside the window (its ribbon button clicked again): the next frame closes it
    /// as its close button does.
    closing: bool,
}

impl ParamsDialog {
    /// The add row starts blank, its expression too (#2919): a value put there for the user was
    /// almost never the one wanted, and had to be erased first.
    pub fn new() -> Self {
        static OPENINGS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let opening = OPENINGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ParamsDialog { reset_scroll: true, opening, ..Default::default() }
    }

    fn clear_add(&mut self) {
        self.adding = false;
        self.focus_new = false;
        self.new_group = None;
        self.new_name.clear();
        self.new_expr.clear();
        self.new_comment.clear();
        self.new_refused = None;
    }

    /// Forget the grids' cursors and open edits, as the window closes.
    fn forget_grids(&self, ctx: &egui::Context) {
        for salt in &self.grids {
            ui_kit::Grid::forget(ctx, grid_state(self, salt));
        }
    }

    /// What the window's banner says: the last action's message, else why the add row's draft
    /// was refused.
    pub fn banner(&self) -> Option<&str> {
        self.error.as_deref().or(self.new_refused.as_ref().map(|r| r.error.as_str()))
    }
    /// The command the live preview should run (a valid expression being edited).
    pub fn preview_commands(&self) -> Option<Vec<(String, Value)>> {
        let (n, e) = self.preview.as_ref()?;
        Some(vec![("parameters.change".to_string(), json!({"name": n, "expression": e}))])
    }
}

/// One row as the engine lists it.
#[derive(Clone, Debug, Default)]
struct Row {
    name: String,
    expression: String,
    unit: String,
    value: Option<f64>,
    error: Option<String>,
    comment: String,
    source: String,
    /// A group chosen by the user, independent of the feature/sketch owner.
    user_group: Option<u64>,
    group: String,
    /// The component the row's sketch or feature belongs to; 0 = the top level.
    component: u64,
    favorite: bool,
    measures: String,
    readers: Vec<String>,
    reader_features: usize,
    /// A text parameter's text.
    text: Option<String>,
    /// Set when the saved text parameter is an expression, even if its value looks literal.
    built_text: bool,
    /// Document-wide classification tags assigned to this parameter.
    tags: Vec<String>,
    /// Read-only evaluated parameter (e.g. driven sketch dimension, #14426).
    read_only: bool,
    /// A driven dimension placed without a name (#25214): its sketch feature's id and its
    /// constraint id. It has no parameter yet, so `name` holds a key no parameter can have.
    unnamed: Option<(u64, String)>,
}

impl Row {
    /// Whether the Filter box's text (lower case) is in the row's name, expression, text,
    /// comment or group. The expression lets a parameter's name find every one that uses it
    /// (#9706). The name also matches by the starts of its words, in order: `toodia` finds
    /// `tooth_outward_flange_diameter` (#11978).
    #[cfg(test)]
    fn matches(&self, filter: &str) -> bool {
        filter.is_empty()
            || [&self.name, &self.expression, &self.comment, &self.group, &self.measures]
                .into_iter()
                .chain(self.text.as_ref())
                .any(|field| field.to_ascii_lowercase().contains(filter))
            || solidcraft_engine::doc::name_words_match(&self.name, filter)
    }
}

fn rows(app: &mut SolveApp) -> Vec<Row> {
    read_rows(app, false).0
}

fn read_rows(app: &mut SolveApp, include_groups: bool) -> (Vec<Row>, Vec<solidcraft_engine::doc::UserParameterGroup>) {
    let mut list = app.session.execute("parameters.list", &json!({"include_user_groups": include_groups, "include_tags": true})).unwrap_or_default();
    let groups = list.get_mut("user_groups").and_then(|value| serde_json::from_value(value.take()).ok()).unwrap_or_default();
    // Sketch dimension parameters: the sketch that owns each.
    let mut owner: std::collections::BTreeMap<String, String> = Default::default();
    let mut measures = std::collections::BTreeMap::new();
    for f in &app.session.doc.features {
        if let solidcraft_engine::doc::FeatureKind::Sketch { sketch, .. } = &f.kind {
            for c in &sketch.constraints {
                if let Some(p) = &c.param {
                    owner.insert(p.clone(), f.name.clone());
                    measures.insert(p.clone(), redesign::measure(sketch, &c.kind));
                }
                if c.driven
                    && let Some(p) = &c.driven_param
                {
                    measures.insert(p.clone(), redesign::measure(sketch, &c.kind));
                }
            }
        }
    }
    // The component each sketch or feature belongs to, as the design records it.
    let doc = &app.session.doc;
    let mut component_of: std::collections::HashMap<&str, u64> = Default::default();
    for f in &doc.features {
        component_of.insert(f.name.as_str(), shown_component(&doc.components, f.component));
    }
    let unnamed = unnamed_driven_rows(&app.session.doc, &component_of);
    let built_text: std::collections::HashSet<_> = doc.text_params.iter().filter(|p| p.built).map(|p| p.name.as_str()).collect();
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let rows = list["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let name = s(r, "name");
            let source = s(r, "source");
            let group = match source.as_str() {
                "feature" | "driven" => s(r, "feature"),
                "sketch" => owner.get(&name).cloned().unwrap_or_else(|| "Sketch".into()),
                _ => String::new(),
            };
            let component = component_of.get(group.as_str()).copied().unwrap_or(0);
            Row {
                component,
                measures: measures.remove(&name).unwrap_or_else(|| solidcraft_ui_text::tr_label(&s(r, "input")).to_owned()),
                readers: r.get("used_by").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                reader_features: 0,
                expression: s(r, "expression"),
                unit: s(r, "unit"),
                // The dialog shows the parameter's own unit, so it reads `display_value`
                // (`value` is mm / degrees in every reply, #10747).
                value: r.get("display_value").and_then(Value::as_f64).or_else(|| r.get("value").and_then(Value::as_f64)),
                error: r.get("error").and_then(Value::as_str).map(str::to_string),
                comment: s(r, "comment"),
                favorite: r.get("favorite").and_then(Value::as_bool).unwrap_or(false),
                text: r.get("text").and_then(Value::as_str).map(str::to_string),
                built_text: built_text.contains(name.as_str()),
                tags: r.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                read_only: r.get("read_only").and_then(Value::as_bool).unwrap_or(false),
                unnamed: None,
                source,
                user_group: r.get("user_group").and_then(Value::as_u64),
                group,
                name,
            }
        })
        .chain(unnamed)
        .collect();
    (rows, groups)
}

/// The key of the row for driven dimension `constraint` of sketch feature `feature`, which has
/// no parameter name (#25214). A parameter name cannot hold a colon, so no parameter shares it.
pub(super) fn unnamed_key(feature: u64, constraint: &str) -> String {
    format!("unnamed:{feature}:{constraint}")
}

/// Whether `key` is an `unnamed_key`.
pub(super) fn is_unnamed_key(key: &str) -> bool {
    key.starts_with("unnamed:")
}

/// What driven dimension `kind` measures, as (unit, expression) in the design's unit, or
/// degrees for an angle; nothing while it measures no finite value.
pub(crate) fn driven_expression(
    doc: &solidcraft_engine::doc::Document,
    kind: &solidcraft_engine::sketch::ConstraintKind,
) -> Option<(String, String)> {
    let measured = kind.value().filter(|v| v.is_finite())?;
    Some(if kind.is_angle() {
        ("deg".to_owned(), format!("{} deg", (measured.to_degrees() * 1e6).round() / 1e6))
    } else {
        doc.design_length(measured)
    })
}

/// One read-only row for each driven dimension that has no name yet, so it can be found in the
/// window and given one (#25214). Their measure and group read as a named one's do.
fn unnamed_driven_rows(doc: &solidcraft_engine::doc::Document, component_of: &std::collections::HashMap<&str, u64>) -> Vec<Row> {
    let mut rows = Vec::new();
    for f in &doc.features {
        let solidcraft_engine::doc::FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
        for c in sketch.constraints.iter().filter(|c| c.driven && c.driven_param.is_none() && c.kind.is_dimension()) {
            let Some((unit, expression)) = driven_expression(doc, &c.kind) else { continue };
            let value = expression.split_whitespace().next().and_then(|n| n.parse::<f64>().ok());
            rows.push(Row {
                name: unnamed_key(f.id, &c.id),
                expression,
                unit,
                value,
                source: "driven".into(),
                group: f.name.clone(),
                component: component_of.get(f.name.as_str()).copied().unwrap_or(0),
                measures: redesign::measure(sketch, &c.kind),
                read_only: true,
                unnamed: Some((f.id, c.id.clone())),
                ..Row::default()
            });
        }
    }
    rows
}

/// The component to list a feature under: its own when it is in the design tree, else the top
/// level (a component that is missing, or whose parents never reach the top, cannot be shown
/// as a folder).
fn shown_component(components: &[solidcraft_engine::doc::Component], id: u64) -> u64 {
    let mut at = id;
    for _ in 0..=components.len() {
        if at == 0 {
            return id;
        }
        match components.iter().find(|c| c.id == at) {
            Some(c) => at = c.parent,
            None => return 0,
        }
    }
    0
}

/// One entry of the Model Parameters list, in the order it is drawn.
#[derive(Debug, PartialEq)]
enum Entry {
    /// The model group at this index of the sections' groups.
    Group(usize),
    /// A component's folder, holding its own groups and then its child components' folders.
    Folder { id: u64, name: String, entries: Vec<Entry> },
}

/// The order the Model Parameters list is drawn in (#20648). `group_components` is each group's
/// component (0 = the top level) in listing order; `components` is every component as
/// (id, parent, name) in the design's order. With `grouped` off the list is flat. Otherwise the
/// top-level groups come first (so do groups whose component is not in the tree, so a row is
/// never lost), then a folder per component with groups in it or below it, nested like the
/// components, a component's own groups before its child folders.
fn listing_order(group_components: &[u64], components: &[(u64, u64, &str)], grouped: bool) -> Vec<Entry> {
    if !grouped {
        return (0..group_components.len()).map(Entry::Group).collect();
    }
    let mut children: std::collections::HashMap<u64, Vec<(u64, &str)>> = Default::default();
    for (id, parent, name) in components.iter().filter(|(id, parent, _)| *id != 0 && id != parent) {
        children.entry(*parent).or_default().push((*id, *name));
    }
    let mut by_component: std::collections::HashMap<u64, Vec<usize>> = Default::default();
    for (index, component) in group_components.iter().enumerate().filter(|(_, c)| **c != 0) {
        by_component.entry(*component).or_default().push(index);
    }
    fn build(
        parent: u64,
        children: &std::collections::HashMap<u64, Vec<(u64, &str)>>,
        by_component: &std::collections::HashMap<u64, Vec<usize>>,
        seen: &mut std::collections::HashSet<u64>,
    ) -> Vec<Entry> {
        let mut folders = Vec::new();
        for (id, name) in children.get(&parent).into_iter().flatten() {
            // A component is visited once, so a damaged parent loop ends.
            if !seen.insert(*id) {
                continue;
            }
            let mut entries: Vec<Entry> = by_component.get(id).into_iter().flatten().map(|i| Entry::Group(*i)).collect();
            entries.extend(build(*id, children, by_component, seen));
            if !entries.is_empty() {
                folders.push(Entry::Folder { id: *id, name: (*name).to_owned(), entries });
            }
        }
        folders
    }
    let folders = build(0, &children, &by_component, &mut Default::default());
    fn placed(entries: &[Entry], into: &mut std::collections::HashSet<usize>) {
        for entry in entries {
            match entry {
                Entry::Group(i) => {
                    into.insert(*i);
                }
                Entry::Folder { entries, .. } => placed(entries, into),
            }
        }
    }
    let mut inside: std::collections::HashSet<usize> = Default::default();
    placed(&folders, &mut inside);
    let mut order: Vec<Entry> = (0..group_components.len()).filter(|i| !inside.contains(i)).map(Entry::Group).collect();
    order.extend(folders);
    order
}

/// Rows in `entries`, counting every group below a folder.
fn entry_rows(entries: &[Entry], groups: &[(&str, Vec<&Row>)]) -> usize {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Group(i) => groups.get(*i).map_or(0, |(_, members)| members.len()),
            Entry::Folder { entries, .. } => entry_rows(entries, groups),
        })
        .sum()
}

/// Draw `entries` into the shared table: each group as its band, each component folder as a
/// header band holding its own entries, indented one step per level. A closed folder hides all
/// that is in it. The table has no nesting of its own, so depth is shown by the label's indent.
fn draw_entries(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    (entries, groups): (&[Entry], &[(&str, Vec<&Row>)]),
    columns: &[ui_kit::GridColumn],
    depth: usize,
) {
    for entry in entries {
        match entry {
            Entry::Group(i) => {
                if let Some((group, members)) = groups.get(*i) {
                    let label = if d.redesign.selected_group.as_deref() == Some(group) {
                        tr!("parameters.redesign.selected_group", group = group)
                    } else {
                        group.to_string()
                    };
                    band_at(app, ui, table, d, (&format!("model:{group}"), &label, members), columns, depth, None);
                }
            }
            Entry::Folder { id, name, entries } => {
                // A component's name is the user's own text, so the header shows it as written
                // and never as a catalog word (a component named "Frame" is not the word "Frame").
                let salt = format!("component:{id}");
                let open = *d.bands.entry(salt.clone()).or_insert(true);
                let mut now = open;
                let response = table.group(ui, &salt, &format!("{}{name}", INDENT.repeat(depth)), entry_rows(entries, groups), &mut now);
                d.bands.insert(salt, now);
                crate::scenario::publish_target(&format!("dialog:section:{name}"), response.rect);
                if now {
                    draw_entries(app, ui, table, d, (entries, groups), columns, depth + 1);
                }
            }
        }
    }
}

/// One level of a component folder's indent in a band label.
const INDENT: &str = "\u{2003}\u{2003}";

fn show_value(r: &Row) -> String {
    match r.value {
        Some(v) if r.unit.is_empty() => format!("{v:.4}"),
        Some(v) => format!("{v:.4} {}", r.unit),
        None => r.text.clone().unwrap_or_else(|| "—".into()),
    }
}

/// Open the dialog (Change Parameters on the toolbar).
pub fn open(app: &mut SolveApp) {
    let mut dialog = ParamsDialog::new();
    let unit = crate::length_input::unit(&app.session.doc);
    dialog.new_unit = UNITS.iter().position(|u| *u == unit).unwrap_or(0);
    app.params = Some(dialog);
}

/// Whether the window is open and not about to close.
pub(crate) fn is_open(app: &SolveApp) -> bool {
    app.params.as_ref().is_some_and(|d| !d.closing)
}

/// Close the window as its close button does, from outside it (its ribbon button or key pressed
/// again): held edits go, what was applied live stays. The window closes as it draws next, where
/// the grids it leaves are forgotten.
pub(crate) fn close(app: &mut SolveApp) {
    if let Some(d) = app.params.as_mut() {
        d.closing = true;
    }
}

/// Cancel before drawing the editors: egui has already blurred the focused TextEdit on Esc,
/// and drawing it would apply its pending value through `lost_focus`.
pub(crate) fn cancel_on_escape(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    if !app.home.open && app.params.is_some() && params::search_bar::dismiss_open_popup(ctx) {
        app.esc_handled = true;
        return true;
    }
    if !app.home.open
        && let Some(d) = app.params.as_mut()
        && (d.group_name.is_some() || d.workbench.has_modal() || d.redesign.naming.is_some() || d.redesign.demote.is_some())
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        if d.workbench.pending_import.take().is_some() {
            d.error = None;
            d.notice = Some(tr!("parameters.import.cancelled").to_owned());
        } else if d.workbench.manage_tags_open {
            d.workbench.manage_tags_open = false;
            d.workbench.manage_tags_rename = None;
            d.error = None;
        } else {
            if d.group_name.take().is_some() {
                d.group_action = None;
            }
            d.redesign.naming = None;
            d.redesign.demote = None;
            d.renaming = None;
            d.error = None;
            d.notice = None;
            for salt in &d.grids {
                ui_kit::Grid::forget(ctx, grid_state(d, salt));
            }
        }
        ctx.input_mut(|i| i.raw.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Escape, .. })));
        app.esc_handled = true;
        return true;
    }
    if app.home.open || app.params.is_none() || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        return false;
    }
    ctx.input_mut(|i| {
        i.raw.events.retain(|event| !matches!(event, egui::Event::Key { key: egui::Key::Escape, modifiers, .. } if modifiers.matches_logically(egui::Modifiers::NONE)));
    });
    // A larger text field open over the rows owns the first Escape (#28413): it closes, its
    // typing stays in its cell, and the window stays open with every other draft.
    if ui_kit::close_larger_cell_editor(ctx) {
        app.esc_handled = true;
        return true;
    }
    // Dropping the dialog discards every draft. The regular preview update clears its scene.
    // What was applied live goes back first; a refused put-back keeps the dialog open to say so.
    if let Some(mut d) = app.params.take() {
        if revert_applied(app, &mut d) {
            d.forget_grids(ctx);
        } else {
            app.params = Some(d);
        }
    }
    app.esc_handled = true;
    true
}

/// Draw the dialog when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    // Completions are offered only when the Parameters dialog is open or a focused expression
    // box actually wants suggestions (not when a viewport pick focuses a numeric+unit box like
    // `2 mm`, #24011), so picking or agent commands do not evaluate every parameter unnecessarily.
    let requested = ctx.data(|d| d.get_temp::<u64>(needs_completions_id())).is_some_and(|frame| frame == ctx.cumulative_frame_nr());
    if app.params.is_some() || requested {
        publish(app, ctx);
    }
    // The shortcut handler defers Escape to the top modal when viewport
    // status is enabled. Give the prompt the same cancellation path here.
    if app.params.as_ref().is_some_and(|d| d.group_name.is_some() || d.workbench.has_modal()) {
        cancel_on_escape(app, ctx);
    }
    let Some(mut d) = app.params.take() else { return };
    forget_refused_add(app, &mut d);
    d.sort = ctx.data_mut(|m| m.get_persisted(sort_id())).unwrap_or_default();
    let sort = d.sort;
    let all = redesign::listed(app, &mut d);
    let rev_key = (app.session.document_id.clone(), app.session.model_revision());
    d.workbench.index.ensure(
        Some(&app.session.doc),
        &rev_key,
        &all,
        &d.group_paths,
        &d.filter,
        d.workbench.search_mode,
        &d.workbench.search_filters,
        d.workbench.chip,
        &d.workbench.tag_filters,
        d.workbench.tag_match_all,
    );
    // Top modals own Enter and dialog:ok/cancel handles before the underlying parameter table runs.
    redesign::edit_group_name(ctx, &mut d);
    params::import_flow::confirm_import_modal(app, ctx, &mut d);
    params::tags_ui::manage_modal(app, ctx, &mut d);
    let top_modal_active = d.group_name.is_some() || d.workbench.has_modal();
    let top_modal = top_modal_active.then(|| ["dialog:ok", "dialog:cancel", "dialog:close"].map(|id| (id, crate::scenario::rect_of(id))));
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let viewport = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !viewport.is_finite() || !viewport.is_positive() {
        app.params = Some(d);
        return;
    }
    let side = crate::frame::Side::Right;
    let (_, mut docked) = crate::shell::floating_editor_anchor(app, ctx);
    let moved = crate::frame::dock_offset(ctx, "PARAMETERS");
    let drag_bounds = crate::shell::tool_drag_rect(app, viewport);
    let t = solidcraft_theme::Tokens::get();
    if std::mem::take(&mut d.workbench.restore_default_size) {
        ctx.data_mut(|m| {
            m.remove::<f32>(egui::Id::unique(SIZE.width));
            m.remove::<f32>(egui::Id::unique(SIZE.height));
        });
        params::layout::set_right_width(ctx, None);
        params::layout::set_bottom_height(ctx, None);
        d.workbench.tier = None;
    }
    // Reclaim the compass gap on short/narrow displays so the tree-table and inspector have comfortable room.
    docked.y = docked.y.min((drag_bounds.bottom() - t.control_height * 28.0).max(viewport.top()));
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    let title = solidcraft_ui_text::tr_label("Parameters");
    let max_body_h = (drag_bounds.bottom() - anchor.y - t.form_header_height - t.control_height * 3.0).max(t.control_height * 6.0);
    let auto_rows = (max_body_h / t.control_height).clamp(10.0, 26.0);
    let reset_scroll = std::mem::take(&mut d.reset_scroll);
    if reset_scroll {
        d.workbench.restore_scroll_y = None;
    }
    let panel = ui_kit::Panel::new(
        title,
        egui::Id::unique("sc_params_dialog"),
        anchor,
        drag_bounds,
        side,
        ui_kit::Panel::feature_frame(ctx, app.ui.layout, side),
    )
    .wide()
    // A reset asked for while drawing (a view switch, a parameter chosen in a Used by list) is
    // kept for the next frame's panel; this frame's is used up here.
    .reset_scroll(reset_scroll);
    // Expanded Key controls use the available body height; the shared body scrolls the rest.
    // A manually resized height still takes precedence below.
    let panel = if d.redesign.compact.is_some() { panel } else { panel.body_rows(auto_rows) };
    // A width or body height the user dragged the card to replaces that default; each axis stays
    // automatic until the user drags it (review of #13422).
    let (chosen_width, chosen_height) = (SIZE.width(ctx), SIZE.height(ctx));
    // Resolve deferred `Name`-click inspector activation once egui's double-click window passes.
    if d.renaming.is_some() || d.redesign.ranges {
        d.workbench.pending_inspect = None;
    } else if let Some((name, clicked_at)) = d.workbench.pending_inspect.clone() {
        let delay = ctx.options(|o| o.input_options.max_double_click_delay);
        let waited = ctx.input(|i| i.time) - clicked_at;
        if !d.redesign.selected.contains(&name) {
            d.workbench.pending_inspect = None;
        } else if waited > delay {
            if d.workbench.inspected.as_deref() != Some(name.as_str()) {
                d.workbench.clear_tag_draft();
            }
            d.workbench.inspected = Some(name);
            d.workbench.pending_inspect = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((delay - waited).max(0.0) + 0.01));
        }
    }
    if d.redesign.ranges {
        d.workbench.inspected = None;
    }
    let max_w = (docked.x - drag_bounds.left()).max(crate::frame::DIALOG_MIN_W);
    let min_w = params::layout::MIN_WIDTH.min(max_w);
    let default_width = params::DEFAULT_WIDTH.min(max_w);
    let width = chosen_width.map_or(default_width, |w| w.clamp(min_w, max_w));
    let inspector_showing = d.workbench.inspector_enabled
        && d.redesign.compact.is_none()
        && d.workbench.inspected.as_ref().is_some_and(|n| all.iter().any(|r| r.name == *n));
    let default_height = if inspector_showing { Some((auto_rows * t.control_height).max(t.control_height * 18.0).min(max_body_h)) } else { None };
    let clamped_height = chosen_height.map(|h| h.clamp(t.control_height * 5.0, max_body_h)).or(default_height);
    let panel_scroll_y = (!inspector_showing).then(|| d.workbench.restore_scroll_y.take()).flatten();
    let panel = panel.body_height(clamped_height).scroll_y(panel_scroll_y);
    let panel = panel.width(width);
    let mut outcome = (false, ui_kit::Action::None);
    let live = app.preferences.parameters_apply_live;
    let mut live_choice = live;
    let held_status = if live { None } else { held_status(held(&d, &all).len()) };
    let mut resize = crate::card_resize::Resize::None;
    d.previewing = false;
    panel.window(ctx).show(ctx, |ui| {
        outcome = panel.feature_with_left(
            ui,
            ui_kit::FeatureOptions {
                icon: solidcraft_engine::find_command("parameters.change").map_or("", |c| c.icon),
                title,
                drag_key: "PARAMETERS",
                moved,
                docked,
                apply_label: (!live).then_some("Apply"),
            },
            false,
            !all.iter().any(|r| r.error.is_some()),
            |ui| {
                params::tree_presenter::toolbar(app, ui, &mut d, &all);
                if let Some(error) = d.banner() {
                    ui_kit::text(ui, error, ui_kit::Text::Error("parameters_error"));
                }
                if let Some(notice) = &d.notice {
                    ui_kit::text(ui, notice, ui_kit::Text::Hint("parameters_notice"));
                }
                d.workbench.index.ensure(
                    Some(&app.session.doc),
                    &rev_key,
                    &all,
                    &d.group_paths,
                    &d.filter,
                    d.workbench.search_mode,
                    &d.workbench.search_filters,
                    d.workbench.chip,
                    &d.workbench.tag_filters,
                    d.workbench.tag_match_all,
                );
                let visible = d.workbench.index.visible_rows(&all);
                params::actions::handle_keyboard_shortcuts(app, ui, &mut d, &visible);
                // One Name-column floor for every table in this dialog so Favorites, User and
                // Model sections stay lined up when only some lists hold a long name (#8551 review).
                let name_floor = visible
                    .iter()
                    .map(|r| ui_kit::ContentWidth::name(ui, &r.name))
                    .fold(solidcraft_theme::Tokens::get().form_label_width, f32::max)
                    .min(solidcraft_theme::Tokens::get().form_card_width);
                let mut sections = params::model::filtered_sections(&visible, &d);
                redesign::follow_selection(app, &mut d, &mut sections);
                params::tree_presenter::body(app, ui, &mut d, &sections, name_floor, &all);
                redesign::states(app, ui, &mut d, &all, &visible);
                ui_kit::ComputeStatus { text: None, busy: false, applying: false }
            },
            |ui| apply_live_checkbox(ui, &mut live_choice, held_status.as_deref()),
        );
        resize = SIZE.edges(ui, side, panel.last_body_scrollbar(ui.ctx()));
    });
    if d.workbench.dock == params::layout::InspectorDock::Hidden {
        d.workbench.last_scroll_y = panel.last_body_scroll_y(ctx);
    }
    if live_choice != live {
        app.preferences.parameters_apply_live = live_choice;
        if live_choice {
            apply_held(app, &mut d, &all);
        }
    }
    SIZE.apply(ctx, resize, panel.width, panel.last_body_height(ctx), viewport);
    redesign::confirm_demote(app, ctx, &mut d, &all);
    finish_group_action(app, ctx, &mut d, &all);
    // Held edits (#9279) and any active uncommitted cell edit (#25551) are committed by OK (and
    // held edits by Apply); Cancel, the close button and Escape drop them. Cancel and Escape also
    // put back what was applied live (#15377); the close button keeps it, as closing the window
    // the usual way never loses an edit. Its ribbon button clicked again (`close`) closes it as
    // the close button does.
    let (closed, action) = outcome;
    let deferred_settled = d.close_after_apply && d.applying.is_empty() && app.computing_since().is_none() && app.deferred_queue.is_empty();
    if deferred_settled {
        d.close_after_apply = false;
    }
    let commit_action = if action == ui_kit::Action::None && deferred_settled && d.error.is_none() { ui_kit::Action::Ok } else { action };
    let applied = commit_pending(app, &mut d, &all, live_choice, commit_action);
    let cancelled = action == ui_kit::Action::Cancel && revert_applied(app, &mut d);
    let close = closed || d.closing || cancelled || (commit_action == ui_kit::Action::Ok && applied);
    // Each cell owns fresh Enter from raw events. The panel itself must not submit on
    // Enter in the filter or with unrelated focus (the legacy editor left those alone), but
    // the filter, rename and comment fields still see Enter first to give up focus.
    if let Some(at) = crate::scenario::handle_at("dialog:close") {
        crate::scenario::publish_handle("params:close", at);
    }
    if let Some(rect) = crate::scenario::rect_of("dialog:header") {
        crate::scenario::publish_handle("params:title", rect.center());
    }
    if let Some(modal) = top_modal
        && (d.group_name.is_some() || d.workbench.has_modal())
    {
        for (id, rect) in modal {
            if let Some(rect) = rect {
                crate::scenario::publish_target(id, rect);
            }
        }
    }
    if d.sort != sort {
        let chosen = d.sort;
        ctx.data_mut(|m| m.insert_persisted(sort_id(), chosen));
    }
    // The preview lasts while its expression is being edited.
    if !d.previewing {
        d.preview = None;
    }
    if close {
        d.forget_grids(ctx);
    } else {
        app.params = Some(d);
    }
}

/// Where the chosen order is kept across dialog openings.
fn sort_id() -> egui::Id {
    egui::Id::unique("sc_params_sort")
}

/// Where the card's dragged width and body height are kept, and the names its edges publish.
const SIZE: crate::card_resize::CardSize = crate::card_resize::CardSize { width: "sc_params_width", height: "sc_params_height", handle: "params" };

/// Where the column widths the user dragged are kept, shared by every section's table.
fn columns_id() -> egui::Id {
    egui::Id::unique("sc_params_columns")
}

/// The dialog's sections, each in the chosen order.
struct Sections<'a> {
    favorites: Vec<&'a Row>,
    users: Vec<&'a Row>,
    /// Model parameters by the sketch or feature that drives them, groups in listing order.
    groups: Vec<(&'a str, Vec<&'a Row>)>,
}

/// Split the listed rows into sections and sort each one by name on its own (#8563): a sort
/// orders the rows inside Favorites, User Parameters and each model group, never moves a row
/// to another section, and keeps the groups themselves in the design's order.
fn sections<'a>(visible: &[&'a Row], sort: ui_kit::Sort) -> Sections<'a> {
    fn by_name<'o>(r: &'o &Row) -> &'o str {
        &r.name
    }
    let mut favorites: Vec<_> = visible.iter().copied().filter(|r| r.favorite && redesign::named(r)).collect();
    sort.apply(&mut favorites, by_name);
    let mut users: Vec<_> = visible.iter().copied().filter(|r| redesign::named(r) && !r.favorite).collect();
    sort.apply(&mut users, by_name);
    // Group once, in listing order, rather than scanning every parameter for each feature on
    // every frame (#2733).
    let mut groups: Vec<(&str, Vec<&Row>)> = Vec::new();
    let mut indices = std::collections::HashMap::new();
    for r in visible.iter().copied().filter(|r| !redesign::named(r)) {
        let index = *indices.entry(r.group.as_str()).or_insert_with(|| {
            groups.push((&r.group, Vec::new()));
            groups.len() - 1
        });
        if let Some((_, members)) = groups.get_mut(index) {
            members.push(r);
        }
    }
    for (_, members) in &mut groups {
        sort.apply(members, by_name);
    }
    Sections { favorites, users, groups }
}

/// Live check of an expression typed for a parameter of this unit: Ok(shown value) or the message.
fn check(app: &mut SolveApp, e: &str, unit: &str) -> Result<String, String> {
    let r = app.session.execute("expr.evaluate", &json!({"expression": e, "unit": unit})).map_err(|e| e.to_string())?;
    if let Some(text) = r["text"].as_str() {
        return Ok(text.to_string());
    }
    if r["ok"].as_bool().unwrap_or(false) {
        let v = r["display_value"].as_f64().unwrap_or(0.0);
        Ok(if unit.is_empty() { format!("{v:.4}") } else { format!("{v:.4} {unit}") })
    } else {
        Err(r["error"].as_str().unwrap_or("invalid").to_string())
    }
}

/// Live check of an expression being edited, cached per `(document_id, model_revision)` and
/// `(unit, expression)` so unchanged frames and view-only updates do not re-evaluate (#28252).
pub(super) fn check_cached(app: &mut SolveApp, d: &mut ParamsDialog, e: &str, unit: &str) -> Result<String, String> {
    let rev_key = (app.session.document_id.clone(), app.session.model_revision());
    let entry_key = (unit.to_owned(), e.to_owned());
    if let Some((k, cache)) = &d.expr_cache
        && *k == rev_key
        && let Some(cached) = cache.get(&entry_key)
    {
        return cached.clone();
    }
    let result = check(app, e, unit);
    d.edit_checks += 1;
    if d.expr_cache.as_ref().is_none_or(|(k, _)| *k != rev_key) {
        d.expr_cache = Some((rev_key, std::collections::HashMap::new()));
    }
    if let Some((_, cache)) = d.expr_cache.as_mut() {
        cache.insert(entry_key, result.clone());
    }
    result
}

/// The add row's check of its expression, kept until the design, unit or text changes.
fn new_check(app: &mut SolveApp, d: &mut ParamsDialog, unit: &str) -> Result<String, String> {
    let key = ((app.session.document_id.clone(), app.session.model_revision()), unit.to_string(), d.new_expr.clone());
    if let Some((k, r)) = &d.new_check
        && *k == key
    {
        return r.clone();
    }
    let r = check(app, &d.new_expr, unit);
    d.checks += 1;
    d.new_check = Some((key, r.clone()));
    r
}

/// The columns of every section's grid, in order.
const STAR: usize = 0;
const NAME: usize = 1;
const UNIT: usize = 2;
const EXPRESSION: usize = 3;
const VALUE: usize = 4;
const COMMENT: usize = 5;

/// A name drag belongs to one section of this opening of Change Parameters.
struct ParameterDrag {
    grid: egui::Id,
    name: String,
}

/// One section's parameters as a [`ui_kit::Grid`]: the cells show the design (or an edit held for
/// Apply), and each gesture on them comes back as one edit list, applied as one undo step.
struct ParamGrid<'a> {
    app: &'a mut SolveApp,
    d: &'a mut ParamsDialog,
    rows: &'a [&'a Row],
    salt: &'a str,
    columns: &'a [ui_kit::GridColumn],
    /// How far right an expression being edited may open (#9358).
    right: f32,
    /// The live check of each row's held or typed expression that differs from the design's.
    live: std::collections::HashMap<String, Result<String, String>>,
    cols: &'static [usize],
    /// Tree guide metadata for Groups view (`None` in Favorites/Dimensions views).
    tree: Option<params::tree_presenter::BandTreeMeta>,
    /// Actual rendered width of column 0 (`STAR`) from `Table::column_widths()`, used to compute
    /// `table_left` with 0.0 pt drift even if the user manually resizes the `STAR | Name` divider.
    star_col_width: f32,
}

impl ParamGrid<'_> {
    fn column(&self, col: usize) -> usize {
        self.cols.get(col).copied().unwrap_or(usize::MAX)
    }
    fn row(&self, row: usize) -> Option<&Row> {
        self.rows.get(row).copied()
    }

    fn can_drag(&self, r: &Row) -> bool {
        r.source == "user"
            && self.d.sort == ui_kit::Sort::Listed
            && !self.d.redesign.ranges
            && (self.rows.iter().any(|other| other.source == "user" && other.name != r.name) || !self.d.user_groups.is_empty())
    }

    fn drop_on_row(&mut self, ui: &egui::Ui, row: usize, response: &egui::Response) {
        if !response.container_contains_pointer() {
            return;
        }
        let Some(drag) = egui::DragAndDrop::payload::<ParameterDrag>(ui.ctx()) else { return };
        let Some(target) = self.rows.get(row) else { return };
        if drag.grid != grid_state(self.d, self.salt) || !self.can_drag(target) || drag.name == target.name {
            return;
        }
        let Some(at) = ui.ctx().pointer_interact_pos() else { return };
        let before = at.y < response.rect.center().y;
        // A drop back in the same gap must not create an undo step or move hidden rows.
        let Some(from) = self.rows.iter().position(|r| r.name == drag.name) else { return };
        if (before && from + 1 == row) || (!before && row + 1 == from) {
            return;
        }
        let y = if before { response.rect.top() } else { response.rect.bottom() };
        ui.painter().hline(response.rect.x_range(), y, egui::Stroke::new(2.0, solidcraft_theme::Tokens::get().accent));
        if ui.input(|i| i.pointer.primary_released()) {
            egui::DragAndDrop::clear_payload(ui.ctx());
            let side = if before { "before" } else { "after" };
            self.d.error = self.app.run("parameters.move", json!({"name": drag.name, side: target.name})).err();
        }
    }

    /// The expression a row shows: an edit held for Apply or being typed, else one still being
    /// applied, else the design's.
    fn expression<'r>(&'r self, r: &'r Row) -> &'r str {
        self.d.editing.get(&r.name).or_else(|| self.d.applying.get(&r.name)).map_or(r.expression.as_str(), String::as_str)
    }

    /// What the cell being typed in holds until its edit commits: the draft it had before (an edit
    /// held for Apply), else the design's.
    fn before_typing<'r>(&'r self, r: &'r Row, col: usize) -> Option<&'r str> {
        let (salt, name, typed, before) = self.d.typing.as_ref()?;
        if salt != self.salt || *name != r.name || *typed != col {
            return None;
        }
        Some(before.as_deref().unwrap_or(if col == COMMENT { r.comment.as_str() } else { r.expression.as_str() }))
    }

    /// The Value column: the live check of an edited expression, the row's error, or its value.
    fn shown(&self, r: &Row) -> (String, bool) {
        match (self.live.get(&r.name), &r.error) {
            (Some(Err(message)), _) | (None, Some(message)) => (message.clone(), true),
            (Some(Ok(value)), _) => (value.clone(), false),
            (None, None) => (show_value(r), false),
        }
    }
}

fn parameter_columns(name_floor: f32, unit_width: f32) -> Vec<ui_kit::GridColumn> {
    use ui_kit::{CellKind, GridColumn};
    let t = solidcraft_theme::Tokens::get();
    let units = UNITS.iter().map(|u| unit_label(u).to_owned()).collect();
    // Name keeps a larger share and a shared content floor so long identifiers stay readable
    // and every section's columns line up (#8533, #8551 review).
    vec![
        GridColumn::new("favorite", "", 0.0, CellKind::Custom).min_content_width(t.control_height),
        GridColumn::new("name", "Name", 2.0, CellKind::Text).flex().min_content_width(name_floor),
        GridColumn::new("unit", "Unit", 0.65, CellKind::Choice(units)).min_content_width(unit_width),
        GridColumn::new("expression", "Expression", 1.5, CellKind::Expression).flex().edit_on_click(),
        GridColumn::new("value", "Value", 1.1, CellKind::ReadOnly).flex(),
        GridColumn::new("comment", "Comment", 1.0, CellKind::Text).flex().edit_on_click(),
        GridColumn::new("actions", "Actions", 0.0, CellKind::Custom).icon_only().min_content_width(ui_kit::table_row_height()),
    ]
}

impl ui_kit::GridSource for ParamGrid<'_> {
    fn cell_ranges(&self) -> bool {
        self.d.redesign.ranges
    }
    fn columns(&self) -> Vec<ui_kit::GridColumn> {
        self.columns.to_vec()
    }

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn row_key(&self, row: usize) -> std::borrow::Cow<'_, str> {
        self.row(row).map_or(std::borrow::Cow::Borrowed(""), |r| std::borrow::Cow::Borrowed(r.name.as_str()))
    }

    fn text(&self, row: usize, col: usize) -> std::borrow::Cow<'_, str> {
        let col = self.column(col);
        use std::borrow::Cow;
        let Some(r) = self.row(row) else { return Cow::Borrowed("") };
        if let Some(before) = self.before_typing(r, col) {
            return Cow::Borrowed(before);
        }
        match col {
            STAR => Cow::Borrowed(if r.favorite { "★" } else { "" }),
            NAME if r.unnamed.is_some() => Cow::Borrowed(""),
            NAME => Cow::Borrowed(&r.name),
            UNIT => Cow::Borrowed(unit_label(&r.unit)),
            EXPRESSION => Cow::Borrowed(self.expression(r)),
            VALUE => Cow::Owned(self.shown(r).0),
            COMMENT => Cow::Borrowed(self.d.comments.get(&r.name).unwrap_or(&r.comment)),
            redesign::MEASURES => Cow::Borrowed(&r.measures),
            redesign::USED => Cow::Owned(r.readers.len().to_string()),
            _ => Cow::Borrowed(""),
        }
    }

    fn kind(&self, row: usize, col: usize) -> Option<ui_kit::CellKind> {
        let col = self.column(col);
        let r = self.row(row)?;
        // A model parameter's unit is the dimension's: shown, not chosen.
        // A driven dimension's expression is measured, not edited (#14426).
        ((col == UNIT && r.source != "user") || (col == EXPRESSION && r.read_only)).then_some(ui_kit::CellKind::ReadOnly)
    }

    fn message(&self, row: usize, col: usize) -> Option<(std::borrow::Cow<'_, str>, bool)> {
        let col = self.column(col);
        let r = self.row(row)?;
        let (shown, error) = self.shown(r);
        (col == EXPRESSION && error).then_some((std::borrow::Cow::Owned(shown), true))
    }

    fn set_cell(&mut self, row: usize, col: usize, text: &str) -> Result<(), String> {
        let col = self.column(col);
        let Some(r) = self.row(row) else { return Err(String::new()) };
        match col {
            // A blank name leaves a driven dimension unnamed (#25214).
            NAME if r.unnamed.is_some() && text.trim().is_empty() => Err(String::new()),
            COMMENT if r.unnamed.is_some() => Err(String::new()),
            NAME if !redesign::named(r) => redesign::validate_name(self.app, &r.name, text, true),
            NAME if text.trim().is_empty() => Err(tr!("parameters.grid_name_required").to_owned()),
            UNIT => unit_from(text).map(|_| ()),
            EXPRESSION if r.read_only => Err(String::new()),
            // An emptied non-text expression means "not typed": revert to the current expression
            // instead of sending "" to the expression parser (#28157). Text parameters still accept "".
            EXPRESSION if !is_text_param(r) && text.trim().is_empty() => Ok(()),
            // Applied as you go, an expression is checked before it is handed back, so a wrong one
            // keeps its box open; held for Apply, it is checked when it is held (#9279).
            EXPRESSION if self.app.preferences.parameters_apply_live => {
                let unit = r.unit.clone();
                check_cached(self.app, self.d, text, &unit).map(|_| ())
            }
            _ => Ok(()),
        }
    }

    fn add_row(&self) -> Option<std::borrow::Cow<'_, str>> {
        None
    }

    fn can_paste_new_rows(&self) -> bool {
        self.d.redesign.view == redesign::View::Named && (self.salt == "user" || group_id(self.salt).is_some())
    }

    fn draw(&mut self, ui: &mut egui::Ui, row: usize, col: usize) -> Option<egui::Response> {
        let col = self.column(col);
        let rows = self.rows;
        let r = *rows.get(row)?;
        match col {
            STAR => {
                if self.tree.is_some() && !self.d.redesign.narrow {
                    let (_, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width().max(1.0), ui_kit::row_height()), egui::Sense::hover());
                    return Some(resp);
                }
                Some(
                    ui.horizontal(|ui| {
                        let t = solidcraft_theme::Tokens::get();
                        let star = if r.favorite { "★" } else { "☆" };
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let cell_y = ui.max_rect().y_range();
                        let row_hovered = crate::scenario::rect_of("dialog:table:parameters:viewport")
                            .is_some_and(|vp| ui.ctx().pointer_hover_pos().is_some_and(|p| vp.x_range().contains(p.x) && cell_y.contains(p.y)));
                        let show_star = r.favorite || row_hovered || self.d.redesign.selected.contains(&r.name);
                        let favorite = if show_star {
                            ui_kit::compact_toggle(ui, star, "Favourite", true, r.favorite)
                        } else {
                            let (rect, resp) = ui.allocate_exact_size(egui::vec2(t.form_close_size, t.form_close_size), egui::Sense::click());
                            if resp.hovered() || resp.has_focus() {
                                if resp.hovered() {
                                    ui.painter().rect_filled(rect, t.control_radius, t.text.gamma_multiply(0.06));
                                }
                                if resp.has_focus() {
                                    ui.painter().rect_stroke(
                                        rect,
                                        t.control_radius,
                                        egui::Stroke::new(1.5, t.form_primary),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                ui.painter().text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    star,
                                    egui::FontId::proportional(t.font_label),
                                    t.form_dim,
                                );
                            }
                            resp.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), false, solidcraft_ui_text::tr_label("Favourite"))
                            });
                            resp.backing_on_hover_text(solidcraft_ui_text::tr_label("Favourite"))
                        };
                        crate::scenario::publish_handle(&format!("param:star:{}", r.name), favorite.rect.center());
                        if favorite.clicked() {
                            if !redesign::named(r) && !r.favorite {
                                self.d.redesign.start_name(r, true);
                            } else {
                                self.d.error = self.app.run("parameters.favorite", json!({"name": r.name, "favorite": !r.favorite})).err();
                            }
                        }
                        favorite
                    })
                    .inner,
                )
            }
            NAME => {
                // Keep long identifiers readable (#8533) without stacking the cell's own tooltip.
                let shown = if r.unnamed.is_some() { tr!("parameters.redesign.unnamed_driven") } else { r.name.as_str() };
                // The comment says what the parameter is for, so it comes before the rename hint (#26577).
                let rename = if self.can_drag(r) { tr!("parameters.drag_name") } else { solidcraft_ui_text::tr_label("Double-click to rename") };
                let comment = self.d.comments.get(&r.name).unwrap_or(&r.comment).trim();
                let hint =
                    if comment.is_empty() { std::borrow::Cow::Borrowed(rename) } else { std::borrow::Cow::Owned(format!("{comment}\n{rename}")) };
                let highlights = self.d.workbench.index.name_highlights();
                let response = if let Some(meta) = &self.tree
                    && !self.d.redesign.narrow
                {
                    let t = solidcraft_theme::Tokens::get();
                    let metrics = ui_kit::TreeMetrics::from_tokens(&t);
                    let cell = ui.max_rect();
                    let table_left = cell.left() - (t.space_4 + t.space_8 + self.star_col_width + t.space_8);
                    let spec = ui_kit::TreeRowSpec {
                        depth: meta.depth,
                        leading_slot_width: Some(params::tree_presenter::TREE_STAR_SLOT),
                        ..Default::default()
                    };
                    let layout = metrics.layout_row(table_left, cell, &spec);
                    if let Some(slot) = layout.leading_control_rect {
                        let row_hovered = crate::scenario::rect_of("dialog:table:parameters:viewport").is_some_and(|vp| {
                            ui.ctx().pointer_hover_pos().is_some_and(|p| vp.x_range().contains(p.x) && cell.y_range().contains(p.y))
                        });
                        let show_star = r.favorite || row_hovered || self.d.redesign.selected.contains(&r.name);
                        let star = if r.favorite { "★" } else { "☆" };
                        let fav_resp = ui
                            .interact(slot, ui.make_persistent_id(("tree_param_star", &r.name)), egui::Sense::click())
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if show_star || fav_resp.hovered() || fav_resp.has_focus() {
                            if fav_resp.hovered() {
                                ui.painter().rect_filled(slot, t.control_radius, t.text.gamma_multiply(0.06));
                            }
                            if fav_resp.has_focus() {
                                ui.painter().rect_stroke(slot, t.control_radius, egui::Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
                            }
                            let ink = if r.favorite { t.form_primary } else { t.form_dim };
                            ui.painter().text(slot.center(), egui::Align2::CENTER_CENTER, star, egui::FontId::proportional(t.font_label), ink);
                        }
                        fav_resp.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), r.favorite, solidcraft_ui_text::tr_label("Favourite"))
                        });
                        let fav_resp = fav_resp.backing_on_hover_text(solidcraft_ui_text::tr_label("Favourite"));
                        crate::scenario::publish_handle(&format!("param:star:{}", r.name), fav_resp.rect.center());
                        if fav_resp.clicked() {
                            if !redesign::named(r) && !r.favorite {
                                self.d.redesign.start_name(r, true);
                            } else {
                                self.d.error = self.app.run("parameters.favorite", json!({"name": r.name, "favorite": !r.favorite})).err();
                            }
                        }
                    }
                    // Reserve `t.space_2` (2 pt > 1.5 pt inside focus ring) ahead of `layout.content_left`
                    // so `draw_tree_name_cell` paints text at `layout.content_left` while clearing the focus ring.
                    let name_left = (layout.content_left - t.space_2).clamp(cell.left(), cell.right());
                    let name_rect = egui::Rect::from_min_max(egui::pos2(name_left, cell.top()), cell.max);
                    draw_tree_name_cell(ui, name_rect, shown, highlights, &hint)
                } else if highlights.is_empty() {
                    ui_kit::name_cell_with_hint(ui, shown, false, &hint)
                } else {
                    draw_highlighted_name_cell(ui, shown, highlights, &hint)
                };
                crate::scenario::publish_handle(&format!("param:name:{}", r.name), response.rect.center());
                Some(response)
            }
            UNIT if r.source != "user" => Some(ui_kit::text(ui, unit_label(&r.unit), ui_kit::Text::MonoCell)),
            EXPRESSION if r.read_only => Some(ui_kit::text(ui, &r.expression, ui_kit::Text::MonoCell)),
            EXPRESSION => {
                let text = self.expression(r);
                let badge = params::model::expression_badge(r);
                let highlights = self.d.workbench.index.expr_highlights();
                Some(draw_expression_cell(ui, text, badge, highlights, params::model::kind_label(r)))
            }
            VALUE => {
                let (shown, error) = self.shown(r);
                let number = if self.d.redesign.view == redesign::View::Named && !self.d.redesign.narrow && !error && !r.unit.is_empty() {
                    shown.strip_suffix(&format!(" {}", r.unit)).unwrap_or(&shown)
                } else {
                    &shown
                };
                let resp = ui_kit::value_cell_with_tooltip(ui, number, &format!("value:{}", r.name), error, &shown);
                crate::scenario::publish_target(&format!("params:inspect:{}", r.name), resp.rect);
                Some(resp)
            }
            COMMENT => {
                let request = egui::Id::unique(("sc_parameter_comment_expand", self.d.opening, self.salt, &r.name));
                let text = self.d.comments.get(&r.name).unwrap_or(&r.comment);
                let response = ui_kit::expandable_cell_preview(ui, request, text, &format!("param:comment:{}", r.name));
                if response.clicked() && !ui.input(|input| input.modifiers.shift) {
                    ui.data_mut(|data| data.insert_temp(request, true));
                }
                // The cell clips a long comment: the tooltip has all of it, wrapped (#25750).
                Some(if text.is_empty() { response } else { response.backing_on_hover_text(text) })
            }
            redesign::MEASURES => Some(ui_kit::text(ui, &r.measures, ui_kit::Text::MonoCell)),
            redesign::USED => Some(redesign::used_by(self.app, ui, self.d, r)),
            ACTIONS => Some(redesign::row_menu(self.app, ui, self.d, r, self.rows)),
            _ => None,
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui, row: usize, col: usize, id: egui::Id, text: &mut String) -> ui_kit::CellEditor {
        let col = self.column(col);
        let Some(r) = self.row(row).cloned() else {
            return ui_kit::CellEditor { response: ui_kit::cell_editor(ui, id, text, "", false), taken: false };
        };
        match col {
            EXPRESSION => {
                let blank_numeric = !is_text_param(&r) && text.trim().is_empty();
                let live = if blank_numeric {
                    Some(Ok(String::new()))
                } else {
                    (*text != r.expression).then(|| check_cached(self.app, self.d, text, &r.unit))
                };
                let (shown, error) = match (&live, &r.error) {
                    (Some(Err(_)), _) if crate::expression_complete::navigating(ui.ctx(), id) => (String::new(), false),
                    (Some(Err(message)), _) | (None, Some(message)) => (message.clone(), true),
                    (Some(Ok(value)), _) => (value.clone(), false),
                    (None, None) => (show_value(&r), false),
                };
                let response = ui_kit::wide_cell_editor(ui, id, text, "Expression", error, self.right, (&shown, error));
                let taken = complete(ui, &response, text);
                // Held edits (#9279) preview nothing: the preview is a rebuild too.
                if self.app.preferences.parameters_apply_live && response.has_focus() {
                    if blank_numeric {
                        if self.d.preview.as_ref().is_some_and(|(name, _)| *name == r.name) {
                            self.d.preview = None;
                        }
                    } else if matches!(live, Some(Ok(_))) {
                        self.d.preview = Some((r.name.clone(), text.clone()));
                    }
                }
                self.d.previewing |= self.d.preview.as_ref().is_some_and(|(name, _)| *name == r.name);
                ui_kit::CellEditor { response, taken }
            }
            NAME => {
                if let Some(meta) = &self.tree
                    && !self.d.redesign.narrow
                {
                    let t = solidcraft_theme::Tokens::get();
                    let metrics = ui_kit::TreeMetrics::from_tokens(&t);
                    let cell = ui.max_rect();
                    let table_left = cell.left() - (t.space_4 + t.space_8 + self.star_col_width + t.space_8);
                    let spec = ui_kit::TreeRowSpec {
                        depth: meta.depth,
                        leading_slot_width: Some(params::tree_presenter::TREE_STAR_SLOT),
                        ..Default::default()
                    };
                    let layout = metrics.layout_row(table_left, cell, &spec);
                    let indent = (layout.content_left - cell.left()).clamp(0.0, (cell.width() - 36.0).max(0.0));
                    if indent > 0.0 {
                        ui.add_space(indent);
                        ui.spacing_mut().text_edit_width = ui.available_width().max(36.0);
                    }
                }
                redesign::name_editor(self.app, ui, &r, id, text, &self.d.workbench)
            }
            _ => {
                let request = egui::Id::unique(("sc_parameter_comment_expand", self.d.opening, self.salt, &r.name));
                if ui.data_mut(|data| data.remove_temp::<bool>(request)).unwrap_or(false) {
                    ui.memory_mut(|memory| memory.request_focus(id));
                    ui.data_mut(|data| data.insert_temp(id.with("expanded"), true));
                }
                ui_kit::CellEditor {
                    response: ui_kit::expandable_cell_editor(ui, id, text, "Comment", &format!("param:comment:{}", r.name)),
                    taken: false,
                }
            }
        }
    }

    fn drawn(&mut self, ui: &egui::Ui, row: usize, col: usize, response: &egui::Response, editing: bool) {
        let col = self.column(col);
        let Some(&r) = self.rows.get(row) else { return };
        // The handles the scenarios click, as when every cell was an open box.
        match col {
            EXPRESSION => {
                crate::scenario::publish_target_as(&format!("param:{}", r.name), &format!("param:{}", r.name), response.rect);
                if self.salt == "fav" || r.favorite {
                    crate::scenario::publish_handle(&format!("param:favorite:{}", r.name), response.rect.center());
                }
            }
            COMMENT => crate::scenario::publish_handle(&format!("param:comment:{}", r.name), response.rect.center()),
            _ => {}
        }
        if col == NAME && !editing && self.can_drag(r) {
            if response.hovered() && !response.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                response.dnd_set_drag_payload(ParameterDrag { grid: grid_state(self.d, self.salt), name: r.name.clone() });
            }
        }
        if matches!(col, NAME | VALUE) && !editing {
            redesign::select_row(ui, self.d, self.rows, row, response, col == NAME);
        }
    }

    fn row_selected(&self, row: usize) -> bool {
        self.row(row).is_some_and(|r| self.d.redesign.selected.contains(&r.name))
    }
    fn row_drawn(&mut self, ui: &egui::Ui, row: usize, response: &egui::Response) {
        if let Some(r) = self.row(row)
            && self.d.workbench.scroll_to_param.as_deref() == Some(r.name.as_str())
        {
            self.d.workbench.pending_reveal_rect = Some(response.rect);
            self.d.workbench.scroll_to_param = None;
        }
        if let Some(meta) = &self.tree
            && !self.d.redesign.narrow
        {
            let t = solidcraft_theme::Tokens::get();
            let ppp = ui.ctx().pixels_per_point().max(0.5);
            let row_rect = response.rect;
            let table_left = row_rect.left() - t.space_4;
            let grip_bounds = egui::Rect::from_x_y_ranges(table_left..=row_rect.right(), row_rect.y_range());
            let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(grip_bounds));
            let draggable = self.row(row).is_some_and(|r| self.can_drag(r));
            let row_hovered = response.hovered() || ui.ctx().pointer_hover_pos().is_some_and(|p| row_rect.contains(p));
            let show_grip = draggable
                && (row_hovered
                    || response.has_focus()
                    || self.d.workbench.reorder_mode
                    || egui::DragAndDrop::has_payload_of_type::<ParameterDrag>(ui.ctx()));
            if show_grip {
                let grip_color = if row_hovered || response.has_focus() { t.form_ink } else { t.text_dim };
                params::tree_presenter::paint_drag_grip(&painter, table_left, row_rect.center().y, ppp, grip_color);
            }
            let has_draft_below = self.d.adding && self.d.new_group == group_id(self.salt) && (self.salt == "user" || group_id(self.salt).is_some());
            params::tree_presenter::paint_row_tree_lines(ui, row_rect, meta, row + 1 >= self.rows.len(), has_draft_below);
            if draggable && let Some(r) = self.row(row) {
                let in_grip = ui.ctx().pointer_interact_pos().is_some_and(|p| p.x <= table_left + 18.0 && grip_bounds.contains(p));
                if in_grip && !response.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                }
                if in_grip && response.drag_started_by(egui::PointerButton::Primary) {
                    response.dnd_set_drag_payload(ParameterDrag { grid: grid_state(self.d, self.salt), name: r.name.clone() });
                }
            }
        }
        redesign::select_row(ui, self.d, self.rows, row, response, false);
        self.drop_on_row(ui, row, response);
    }
}

const ACTIONS: usize = 6;

fn build_highlighted_job(text: &str, font: egui::FontId, ink: egui::Color32, highlights: &[String], max_width: f32) -> egui::text::LayoutJob {
    let t = solidcraft_theme::Tokens::get();
    let normal = egui::TextFormat::simple(font.clone(), ink);
    let mut matched = egui::TextFormat::simple(font, t.selected_ink);
    matched.background = t.accent_soft;
    let spans = params::model::highlight_spans(text, highlights);
    let mut job = egui::text::LayoutJob::default();
    let mut pos = 0usize;
    for (start, end) in spans {
        if start > pos
            && let Some(seg) = text.get(pos..start)
        {
            job.append(seg, 0.0, normal.clone());
        }
        if let Some(seg) = text.get(start..end) {
            job.append(seg, 0.0, matched.clone());
        }
        pos = end;
    }
    if pos < text.len()
        && let Some(seg) = text.get(pos..)
    {
        job.append(seg, 0.0, normal.clone());
    }
    if job.sections.is_empty() {
        job.append(text, 0.0, normal);
    }
    job.wrap.max_width = max_width.max(0.0);
    job.wrap.max_rows = 1;
    job
}

/// Draw a tree-aligned parameter Name cell inset by `t.space_2` (`2.0 pt`) inside `name_rect` so
/// rendered glyphs sit at `TreeRowLayout::content_left` while clearing the `1.5 pt` cell focus ring
/// on both left and right edges, matching `draw_highlighted_name_cell` typography and overflow tooltips.
fn draw_tree_name_cell(ui: &mut egui::Ui, name_rect: egui::Rect, name: &str, highlights: &[String], hint: &str) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let w = name_rect.width().max(1.0);
    let h = ui_kit::row_height();
    let rect = egui::Rect::from_min_size(egui::pos2(name_rect.left(), name_rect.center().y - h * 0.5), egui::vec2(w, h));
    let response = ui.interact(rect, ui.make_persistent_id(("tree_name_cell", name)), egui::Sense::hover());
    let font = ui_kit::type_face::medium(t.font_label);
    let pad_left = t.space_2;
    let pad_right = t.space_4;
    let max_w = (rect.width() - pad_left - pad_right).max(0.0);
    let job = build_highlighted_job(name, font, t.form_ink, highlights, max_w);
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let elided = galley.elided;
    if ui.is_rect_visible(rect) {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        let x = ((rect.left() + pad_left) * ppp).round() / ppp;
        let center_y = rect.center().y;
        let half_h = galley.size().y * 0.5;
        let y = ((center_y - half_h - rise) * ppp).round() / ppp;
        let text_clip = egui::Rect::from_min_max(
            egui::pos2((rect.left() + pad_left).min(rect.right()), rect.top()),
            egui::pos2((rect.right() - pad_right).max(rect.left()), rect.bottom()),
        );
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_clip)).galley(egui::pos2(x, y), galley, t.form_ink);
    }
    let tip = if elided { format!("{name}\n{hint}") } else { hint.to_owned() };
    response.backing_on_hover_text(tip)
}

/// Draw a parameter Name cell with search-match highlighting matching `ui_kit::name_cell_with_hint`'s
/// exact proportional `medium(font_label)` font, `form_inset` horizontal padding, and `cap_ink_rise`
/// vertical optical alignment so text never jumps on search.
fn draw_highlighted_name_cell(ui: &mut egui::Ui, name: &str, highlights: &[String], hint: &str) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let avail = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(egui::vec2(avail.x.max(1.0), ui_kit::row_height()), egui::Sense::hover());
    let inset = t.form_inset;
    let font = ui_kit::type_face::medium(t.font_label);
    let job = build_highlighted_job(name, font, t.form_ink, highlights, (rect.width() - inset * 2.0).max(0.0));
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let elided = galley.elided;
    if ui.is_rect_visible(rect) {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        let x = ((rect.left() + inset) * ppp).round() / ppp;
        let center_y = rect.center().y;
        let half_h = galley.size().y * 0.5;
        let y = ((center_y - half_h - rise) * ppp).round() / ppp;
        let text_clip = rect.shrink2(egui::vec2(inset, 0.0));
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_clip)).galley(egui::pos2(x, y), galley, t.form_ink);
    }
    let tip = if elided { format!("{name}\n{hint}") } else { hint.to_owned() };
    response.backing_on_hover_text(tip)
}

/// Draw an editable Expression cell inside a recessed frame with a subtle inline `fx` / `fxT` / `!`
/// badge ONLY for formulas and errors (no persistent `#` clutter on literals), optional search
/// match highlighting, and full-expression tooltip when clipped.
fn draw_expression_cell(
    ui: &mut egui::Ui,
    text: &str,
    badge: Option<(&'static str, bool)>,
    highlights: &[String],
    kind_tip: &'static str,
) -> egui::Response {
    let t = solidcraft_theme::Tokens::get();
    let avail = ui.available_size();
    // Match `ui_kit::Grid`'s standard `control_height` vertical inset so the focus outline matches Name cells.
    let (control, response) = ui.allocate_exact_size(egui::vec2(avail.x.max(1.0), t.control_height), egui::Sense::hover());
    let mut elided = false;
    if ui.is_rect_visible(control) {
        ui.painter().rect_filled(control, t.control_radius, t.input_fill());
        ui.painter().rect_stroke(control, t.control_radius, egui::Stroke::new(1.0, t.border.gamma_multiply(0.55)), egui::StrokeKind::Inside);
        let mut text_left = control.left() + t.space_8;
        if let Some((glyph, is_error)) = badge {
            let pill_w = if glyph.len() >= 3 { 26.0 } else { 20.0 };
            let pill_h = (t.font_small + 5.0).min(control.height() - 4.0);
            let pill =
                egui::Rect::from_min_size(egui::pos2(control.left() + t.space_4, control.center().y - pill_h * 0.5), egui::vec2(pill_w, pill_h));
            let (fill, ink) = if is_error { (t.form_error_fill, t.form_error) } else { (t.form_primary.gamma_multiply(0.18), t.form_primary) };
            if pill.right() < control.right() - t.space_8 {
                ui.painter().rect_filled(pill, t.radius_sm, fill);
                ui.painter().text(pill.center(), egui::Align2::CENTER_CENTER, glyph, egui::FontId::monospace(t.font_small), ink);
                text_left = pill.right() + t.space_6;
            }
        }
        let text_rect = egui::Rect::from_min_max(
            egui::pos2(text_left, control.top()),
            egui::pos2((control.right() - t.space_6).max(text_left), control.bottom()),
        );
        let font = egui::FontId::monospace(t.font_label);
        let ink = if badge.is_some_and(|(_, err)| err) { t.form_error } else { t.form_ink };
        let job = build_highlighted_job(text, font, ink, highlights, text_rect.width());
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        elided = galley.elided;
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        let x = (text_rect.left() * ppp).round() / ppp;
        let center_y = text_rect.center().y;
        let half_h = galley.size().y * 0.5;
        let y = ((center_y - half_h - rise) * ppp).round() / ppp;
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_rect)).galley(egui::pos2(x, y), galley, ink);
    }
    if elided {
        let tip = if badge.is_some() { format!("{text}\n{kind_tip}") } else { text.to_owned() };
        response.backing_on_hover_text(tip)
    } else if badge.is_some() {
        response.backing_on_hover_text(kind_tip)
    } else {
        response
    }
}

/// Whether `r` is a text parameter, where empty text is a valid value rather than "not typed" (#28157).
fn is_text_param(r: &Row) -> bool {
    r.unit.eq_ignore_ascii_case("text") || r.text.is_some()
}

/// The unit a Unit cell's text names: its label ("none" for no unit) or the unit itself.
fn unit_from(text: &str) -> Result<&'static str, String> {
    let text = text.trim();
    UNITS.iter().copied().find(|u| *u == text || unit_label(u) == text).ok_or_else(|| tr!("parameters.grid_unknown_unit", unit = text))
}

/// The grid state of section `salt` in this opening of the window: a new opening starts clean.
fn grid_state(d: &ParamsDialog, salt: &str) -> egui::Id {
    if salt.starts_with("user-group:") {
        let document = d.listed.as_ref().map(|((id, _), _)| id.as_str());
        return egui::Id::unique(("sc_params_grid", d.opening, document, salt));
    }
    egui::Id::unique(("sc_params_grid", d.opening, salt))
}

struct NamedBand<'a> {
    depth: usize,
    key: String,
    label: String,
    rows: Vec<&'a Row>,
}

#[cfg(test)]
fn named_bands<'a>(
    sections: &Sections<'a>,
    groups: &[solidcraft_engine::doc::UserParameterGroup],
    filtered: bool,
    draft_group: Option<Option<u64>>,
) -> Vec<NamedBand<'a>> {
    named_bands_with_pinned(sections, groups, filtered, draft_group, &[])
}

fn named_bands_with_pinned<'a>(
    sections: &Sections<'a>,
    groups: &[solidcraft_engine::doc::UserParameterGroup],
    filtered: bool,
    draft_group: Option<Option<u64>>,
    pinned_groups: &[u64],
) -> Vec<NamedBand<'a>> {
    let mut bands = vec![
        NamedBand { depth: 0, key: "fav".into(), label: tr!("parameters.redesign.key").to_string(), rows: sections.favorites.clone() },
        NamedBand { depth: 0, key: "user".into(), label: tr!("parameters.redesign.named").to_string(), rows: Vec::new() },
    ];
    let indices: std::collections::HashMap<_, _> = groups.iter().enumerate().map(|(index, group)| (group.id, index + bands.len())).collect();
    // Groups arrive in tree order, so the parent's depth is already known.
    for group in groups {
        let parent = group.parent.and_then(|id| indices.get(&id)).and_then(|i| bands.get(*i));
        let depth = parent.map_or(0, |p| p.depth + 1);
        let label = if group.namespace { format!("{}.", group.name) } else { group.name.clone() };
        bands.push(NamedBand { depth, key: format!("user-group:{}", group.id), label, rows: Vec::new() });
    }
    for row in sections.users.iter().copied() {
        let index = row.user_group.and_then(|id| indices.get(&id).copied()).unwrap_or(1);
        if let Some(band) = bands.get_mut(index) {
            band.rows.push(row);
        }
    }
    if filtered {
        // Retain the breadcrumb to each matching row, active draft group, and explicitly filtered empty groups.
        let mut keep = std::collections::HashSet::new();
        if let Some(Some(gid)) = draft_group {
            keep.insert(gid);
        }
        for &gid in pinned_groups {
            keep.extend(params::model::group_subtree_ids(groups, gid));
        }
        for group in groups.iter().rev() {
            if keep.contains(&group.id) || indices.get(&group.id).and_then(|i| bands.get(*i)).is_some_and(|b| !b.rows.is_empty()) {
                keep.insert(group.id);
                keep.extend(group.parent);
            }
        }
        bands.retain(|band| group_id(&band.key).is_none_or(|id| keep.contains(&id)));
    }
    bands
}

/// Drawing and Shift-selection must omit exactly the same descendants.
fn visible_bands<'a>(d: &ParamsDialog, sections: &Sections<'a>) -> Vec<NamedBand<'a>> {
    params::tree_presenter::bands(d, sections)
}

/// One shared card and header; each band keeps the upstream grid's editing and virtualization.
fn table(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, sections: &Sections<'_>, name_floor: f32, all: &[Row]) {
    if egui::DragAndDrop::has_payload_of_type::<ParameterDrag>(ui.ctx())
        && let Some(at) = ui.ctx().pointer_interact_pos()
        && ui_kit::in_held_drag_reach(ui, at)
    {
        ui_kit::held_drag_scroll(ui, at, true);
    }
    let t = solidcraft_theme::Tokens::get();
    let units: Vec<_> = UNITS.iter().map(|unit| unit_label(unit)).collect();
    let unit_width = ui_kit::ContentWidth::dropdown(ui, &units).max(t.space_24 * 3.0 + t.space_6);
    let avail = ui.available_width();
    d.redesign.narrow = avail < params::layout::NARROW_TABLE_WIDTH;
    d.workbench.compact_table = !d.redesign.narrow && avail < params::layout::COMPACT_TABLE_WIDTH;
    d.workbench.wide = avail >= params::layout::TABLE_COMMENT_MIN_WIDTH;
    let named_bands_list = if d.redesign.view == redesign::View::Named { visible_bands(d, sections) } else { Vec::new() };
    let mut tree_metas = if d.redesign.view == redesign::View::Named && !d.workbench.favorites {
        params::tree_presenter::band_tree_meta(&named_bands_list)
    } else {
        Vec::new()
    };
    if !tree_metas.is_empty() {
        let recursive_stats = params::tree_presenter::compute_recursive_group_stats(&d.user_groups, &sections.users);
        for (band, meta) in named_bands_list.iter().zip(&mut tree_metas) {
            if let Some(gid) = group_id(&band.key) {
                let (rec_total, rec_fx) = recursive_stats.get(&gid).copied().unwrap_or((band.rows.len(), 0));
                meta.recursive_count = rec_total;
                meta.recursive_formulas = rec_fx;
            }
        }
    }
    let max_tree_depth = tree_metas.iter().map(|m| m.depth).max().unwrap_or(0);
    let right_split = d.workbench.dock == params::layout::InspectorDock::Right;
    let effective_name_floor = if d.redesign.narrow {
        name_floor.min(80.0)
    } else if right_split || d.workbench.compact_table {
        name_floor.min((avail * 0.24).clamp(126.0, 210.0))
    } else {
        name_floor
    };
    let effective_unit_width = if right_split || d.workbench.compact_table {
        ui_kit::ContentWidth::dropdown(ui, &units).max(t.space_24 * 2.0 + t.space_12)
    } else {
        unit_width
    };
    let tree_mode = !tree_metas.is_empty() && !d.redesign.narrow;
    let cols = redesign::column_order(d);
    let columns = redesign::columns_for_tree(effective_name_floor, effective_unit_width, cols, tree_mode, max_tree_depth);
    let show_comments = d.workbench.wide || d.workbench.show_comments_col;
    let column_state = columns_id().with((
        "gen3_tree_v3",
        d.redesign.view == redesign::View::Dimensions,
        tree_mode,
        d.redesign.narrow,
        d.workbench.compact_table,
        show_comments,
        max_tree_depth,
        right_split,
    ));
    let manual: Vec<Option<f32>> = ui.ctx().data_mut(|m| m.get_persisted(column_state)).unwrap_or_default();
    let layout: Vec<_> = columns.iter().enumerate().map(|(i, c)| c.layout(manual.get(i).copied().flatten())).collect();
    let empty_note = if redesign::has_visible_pinned_group_band(d) { "" } else { tr!("manage.empty") };
    let table_rect = ui
        .scope(|ui| {
            ui_kit::table_custom(ui, "parameters", &layout, empty_note, |ui, table| {
                redesign::bulk(app, ui, d, all);
                table.headers_resizable(ui, column_state, |ui, index| {
                    if cols.get(index) != Some(&NAME) {
                        return false;
                    }
                    let response = ui_kit::sort_header(ui, "Name", &mut d.sort);
                    for salt in ["fav", "user"].into_iter().chain(sections.groups.iter().map(|(group, _)| *group)) {
                        crate::scenario::publish_handle(&format!("params:sort:{salt}"), response.rect.center());
                    }
                    true
                });
                if d.redesign.view == redesign::View::Named {
                    for (idx, section) in named_bands_list.iter().enumerate() {
                        let meta = tree_metas.get(idx).cloned();
                        band_at(app, ui, table, d, (&section.key, &section.label, &section.rows), &columns, section.depth, meta);
                    }
                } else {
                    // The Dimensions view keeps the component tree and flat-list preference.
                    let order = {
                        let components: Vec<_> = app.session.doc.components.iter().map(|c| (c.id, c.parent, c.name.as_str())).collect();
                        let of_group: Vec<u64> = sections.groups.iter().map(|(_, m)| m.first().map_or(0, |r| r.component)).collect();
                        listing_order(&of_group, &components, app.preferences.params_group_by_component)
                    };
                    draw_entries(app, ui, table, d, (&order, &sections.groups), &columns, 0);
                }
            });
        })
        .response
        .rect;
    if d.redesign.view == redesign::View::Named && !d.redesign.narrow {
        params::tree_presenter::paint_name_expr_divider(ui, table_rect);
    }
    // The sections now share one horizontal viewport; existing agents may still ask for
    // their original grid's viewport and content width.
    let viewport = crate::scenario::rect_of("dialog:table:parameters:viewport");
    let content_width = crate::scenario::count_of("dialog:table:parameters:content_width");
    for salt in ["fav", "user"].into_iter().chain(sections.groups.iter().map(|(group, _)| *group)) {
        if let Some(rect) = viewport {
            crate::scenario::publish_rect(&format!("dialog:table:{salt}:viewport"), rect);
        }
        if let Some(width) = content_width {
            crate::scenario::publish_count(&format!("dialog:table:{salt}:content_width"), width);
        }
    }
}

/// A band `depth` component folders deep.
#[allow(clippy::too_many_arguments)]
fn band_at(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    (salt, label, rows): (&str, &str, &[&Row]),
    columns: &[ui_kit::GridColumn],
    depth: usize,
    tree_meta: Option<params::tree_presenter::BandTreeMeta>,
) {
    let group = group_id(salt);
    let (response, show_rows) = if let Some(id) = group {
        let meta = tree_meta.clone().unwrap_or(params::tree_presenter::BandTreeMeta { depth, ..Default::default() });
        params::tree_presenter::draw_user_group_band(app, ui, table, d, salt, label, rows, &meta, id)
    } else if salt == "user" && tree_meta.is_some() {
        params::tree_presenter::draw_ungrouped_band(app, ui, table, d, label, rows)
    } else {
        let open = d.bands.entry(salt.to_owned()).or_insert(!salt.starts_with("model:") || !d.filter.is_empty());
        let response = table.group(ui, salt, &format!("{}{label}", INDENT.repeat(depth)), rows.len(), open);
        (response, *open)
    };
    if salt.starts_with("model:") && d.redesign.reveal_group && d.redesign.selected_group.as_deref() == salt.strip_prefix("model:") {
        table.reveal_row(response.rect);
        d.redesign.reveal_group = false;
    }
    let section = match salt {
        "fav" => "Favorites",
        "user" => "User Parameters",
        _ if salt.starts_with("user-group:") => salt,
        _ => salt.strip_prefix("model:").unwrap_or(label),
    };
    let published_count = tree_meta.as_ref().filter(|_| group.is_some()).map_or(rows.len(), |m| m.recursive_count);
    crate::scenario::publish_target(&format!("dialog:section:{section}"), response.rect);
    crate::scenario::publish_count(&format!("dialog:table:parameters:group:{salt}:count"), published_count as f64);
    if !show_rows {
        return;
    }
    if salt == "fav" && rows.is_empty() {
        ui_kit::text(ui, tr!("parameters.redesign.empty_key"), ui_kit::Text::Hint("empty_key"));
    }
    // The band has a namespaced key, while the grid keeps its original agent-facing id.
    let salt = salt.strip_prefix("model:").unwrap_or(salt);
    // Band-level vertical culling: skip building off-screen bands on 1,000-5,000 parameter sheets
    // unless the band owns an active draft, rename, newly created leaf focus, or scroll target.
    let has_active_target = (d.adding && d.new_group == group)
        || d.renaming.is_some()
        || d.typing.as_ref().is_some_and(|(s, ..)| s == salt)
        || d.redesign.naming.as_ref().is_some_and(|(n, ..)| rows.iter().any(|r| r.name == *n))
        || d.workbench.focus_created.as_ref().is_some_and(|n| rows.iter().any(|r| r.name == *n))
        || d.workbench.scroll_to_param.as_ref().is_some_and(|n| rows.iter().any(|r| r.name == *n));
    let est_rows = rows.len() + usize::from(d.adding && d.new_group == group);
    if !has_active_target && est_rows > 0 {
        let top = ui.cursor().top();
        let est_h = table.row_height() * est_rows as f32;
        let clip = ui.clip_rect().expand(table.row_height() * 2.0);
        if top > clip.bottom() || top + est_h < clip.top() {
            table.skip_rows(ui, est_rows);
            return;
        }
    }
    let right = ui.max_rect().right().min(ui.clip_rect().right());
    let state = grid_state(d, salt);
    if !d.grids.iter().any(|g| g == salt) {
        d.grids.push(salt.to_owned());
    }
    let mut live = std::collections::HashMap::new();
    for r in rows {
        if !r.read_only
            && let Some(edited) = d.editing.get(&r.name).filter(|e| **e != r.expression && (is_text_param(r) || !e.trim().is_empty()))
        {
            let edited = edited.clone();
            live.insert(r.name.clone(), check_cached(app, d, &edited, &r.unit));
        }
    }
    let cols = redesign::column_order(d);
    if let Some((name, _, started)) = d.redesign.naming.as_mut()
        && !*started
        && let Some((index, r)) = rows.iter().enumerate().find(|(_, r)| r.name == *name)
        && let Some(col) = cols.iter().position(|c| *c == NAME)
    {
        ui_kit::Grid::edit(ui.ctx(), state, &r.name, index, col, redesign::suggestions(r).into_iter().next().unwrap_or_default());
        *started = true;
    }
    if let Some(name) = &d.workbench.focus_created
        && let Some((index, r)) = rows.iter().enumerate().find(|(_, r)| r.name == *name)
        && let Some(col) = cols.iter().position(|c| *c == NAME)
    {
        let initial = r.name.rsplit('.').next().unwrap_or(&r.name);
        ui_kit::Grid::edit(ui.ctx(), state, &r.name, index, col, initial.to_owned());
        d.workbench.naming_created = Some(r.name.clone());
        d.workbench.focus_created = None;
    }
    let band_body_top = ui.cursor().top();
    let band_left = ui.cursor().left();
    let star_col_width = table.column_widths().first().copied().unwrap_or(0.0);
    let mut grid = ParamGrid { app, d, rows, salt, columns, right, live, cols, tree: tree_meta, star_col_width };
    let out = ui_kit::Grid::new(salt).state(state).show_in(ui, table, &mut grid, |ui, table, grid| {
        if grid.d.adding && grid.d.new_group == group && grid.d.redesign.view == redesign::View::Named && (grid.salt == "user" || group.is_some()) {
            let right = grid.right;
            let draft_tree = grid.tree.clone();
            let star_w = grid.star_col_width;
            ui.push_id(("parameter_draft", group), |ui| add_row(grid.app, ui, table, grid.d, right, draft_tree.as_ref(), star_w));
        }
    });
    if let Some(rect) = d.workbench.pending_reveal_rect.take() {
        table.reveal_row(rect);
    } else if let Some(target) = d.workbench.scroll_to_param.as_deref()
        && let Some(idx) = rows.iter().position(|r| r.name == target)
    {
        let row_h = table.row_height();
        let y = band_body_top + idx as f32 * row_h;
        let band_w = (right - band_left).max(1.0);
        table.reveal_row(egui::Rect::from_min_size(egui::pos2(band_left, y), egui::vec2(band_w, row_h)));
        d.workbench.scroll_to_param = None;
    }
    if out.add_row {
        // A partially entered draft must never silently change its destination.
        let missing = d.new_group.is_some_and(|id| app.session.doc.user_parameter_groups.group(id).is_err());
        if d.adding && d.new_group != group && !missing && has_draft(d) {
            d.workbench.clear_filters(&mut d.filter);
            if let Some(previous) = d.workbench.unfiltered.take() {
                d.bands = previous;
            }
            params::actions::reveal_group(d, d.new_group);
            refuse_add(app, d, tr!("parameters.hierarchy.finish_draft").to_owned());
        } else {
            if missing {
                d.new_refused = None;
            }
            d.new_group = group;
            d.adding = true;
        }
        d.focus_new = true;
    }
    let out = redesign::project_output(out, cols);
    let finished = d
        .workbench
        .naming_created
        .as_ref()
        .is_some_and(|n| rows.iter().any(|r| r.name == *n) && !matches!(&out.editing, Some((name, NAME, _)) if name == n));
    apply_grid(app, ui.ctx(), d, rows, salt, out);
    if finished {
        d.workbench.naming_created = None;
    }
}

/// Mirror the edit being typed into the dialog's drafts, then apply one gesture's edits as one
/// undo step: expressions in one `parameters.change` (or held for Apply), then units, comments,
/// renames and pasted new rows.
fn apply_grid(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, rows: &[&Row], salt: &str, out: ui_kit::GridOutput) {
    let find = |name: &str| rows.iter().copied().find(|r| r.name == name);
    let typing_here = d.typing.as_ref().is_some_and(|(s, ..)| s == salt);
    match &out.editing {
        Some((name, col, _)) if matches!(*col, EXPRESSION | COMMENT) => {
            let same = d.typing.as_ref().is_some_and(|(s, n, c, _)| s == salt && n == name && c == col);
            if !same {
                let before = if *col == COMMENT { d.comments.get(name) } else { d.editing.get(name) }.cloned();
                d.typing = Some((salt.to_owned(), name.clone(), *col, before));
            }
        }
        _ if typing_here => d.typing = None,
        _ => {}
    }
    match &out.editing {
        Some((name, EXPRESSION, text)) => {
            d.editing.insert(name.clone(), text.clone());
        }
        Some((name, COMMENT, text)) => {
            d.comments.insert(name.clone(), text.clone());
        }
        Some((name, NAME, text)) => {
            d.renaming = Some((name.clone(), d.workbench.initial_name(name, text)));
            d.rename_table = salt.to_owned();
            if d.redesign.naming.is_none() && find(name).is_some_and(|r| !redesign::named(r)) {
                d.redesign.naming = Some((name.clone(), false, true));
            }
        }
        _ => {}
    }
    if d.rename_table == salt && !matches!(out.editing, Some((_, NAME, _))) {
        d.renaming = None;
    }
    if let Some((name, col)) = &out.cancelled {
        // Back to the draft the cell held before the edit, if any.
        let before = d.typing.take().filter(|(s, n, c, _)| s == salt && n == name && c == col).and_then(|(.., before)| before);
        let drafts = match *col {
            EXPRESSION => Some(&mut d.editing),
            COMMENT => Some(&mut d.comments),
            _ => None,
        };
        if let Some(drafts) = drafts {
            match before {
                Some(before) => drafts.insert(name.clone(), before),
                None => drafts.remove(name),
            };
        }
    }
    if let Some(message) = out.refused {
        d.error = Some(message);
    }
    if let Some(notice) = out.notice {
        d.error = Some(notice);
    }
    if out.edits.is_empty() {
        return;
    }
    let live = app.preferences.parameters_apply_live;
    let mut changes = serde_json::Map::new();
    let mut steps: Vec<(&str, Value)> = Vec::new();
    let mut renames: Vec<(&str, Value)> = Vec::new();
    let mut new_rows: std::collections::BTreeMap<usize, [String; 4]> = Default::default();
    let mut held_error = None;
    let mut comments = Vec::new();
    let mut renamed = Vec::new();
    for edit in &out.edits {
        let text = edit.text();
        match edit.row() {
            ui_kit::RowRef::New(n) => {
                if let Some(slot) = [NAME, UNIT, EXPRESSION, COMMENT].iter().position(|c| *c == edit.col())
                    && let Some(cell) = new_rows.entry(*n).or_default().get_mut(slot)
                {
                    *cell = text.to_owned();
                }
            }
            ui_kit::RowRef::Existing(name) => {
                let Some(r) = find(name) else { continue };
                match edit.col() {
                    EXPRESSION if r.read_only => {}
                    EXPRESSION if !is_text_param(r) && text.trim().is_empty() => {
                        // An emptied non-text expression keeps the parameter's current value
                        // instead of sending "" to the expression parser (#28157).
                        d.editing.remove(&r.name);
                        d.error = None;
                    }
                    EXPRESSION if !live => {
                        // Kept in `editing` for Apply or OK, checked now (#9279).
                        held_error = held_error.or(check_cached(app, d, text, &r.unit).err());
                        d.editing.insert(r.name.clone(), text.to_owned());
                    }
                    EXPRESSION => {
                        changes.insert(r.name.clone(), json!(text));
                    }
                    UNIT => {
                        if let Ok(unit) = unit_from(text) {
                            steps.push(("parameters.change", json!({"name": r.name, "expression": r.expression, "unit": unit})));
                        }
                    }
                    COMMENT => {
                        steps.push(("parameters.comment", json!({"name": r.name, "comment": text})));
                        comments.push(r.name.clone());
                    }
                    NAME => {
                        let qualified = d.workbench.initial_name(&r.name, text);
                        let new = qualified.trim();
                        if !new.is_empty() && new != r.name {
                            if let Some((feature, constraint)) = &r.unnamed {
                                // No parameter exists yet: name the driven dimension itself (#25214).
                                renames.push(("parameters.name_driven", json!({"sketch": feature, "constraint": constraint, "name": new})));
                            } else {
                                renames.push(("parameters.rename", json!({"name": r.name, "new_name": new})));
                            }
                            if d.redesign.naming.as_ref().is_some_and(|(name, star, _)| name == &r.name && *star) {
                                renames.push(("parameters.favorite", json!({"name":new,"favorite":true})));
                            }
                            renamed.push((r.name.clone(), new.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let applied: Vec<String> = changes.keys().cloned().collect();
    // Expressions by their names as they are now, so they go before the renames.
    let mut all: Vec<(&str, Value)> = Vec::new();
    match changes.len() {
        0 => {}
        1 => {
            if let Some((name, expression)) = changes.into_iter().next() {
                all.push(("parameters.change", json!({"name": name, "expression": expression})));
            }
        }
        _ => all.push(("parameters.change", json!({"changes": changes}))),
    }
    all.extend(steps);
    all.extend(renames);
    let unit = UNITS.get(d.new_unit).copied().unwrap_or("mm");
    for [name, unit_text, expression, comment] in new_rows.into_values() {
        if name.trim().is_empty() || expression.trim().is_empty() {
            let message = tr!("parameters.grid_new_needs").to_owned();
            ui_kit::Grid::refuse(ctx, grid_state(d, salt), &message);
            d.error = Some(message);
            return;
        }
        let unit = if unit_text.trim().is_empty() { Ok(unit) } else { unit_from(&unit_text) };
        let unit = unit.unwrap_or("mm");
        let group = group_id(salt);
        let name = draft_name(app, group, name.trim());
        add_steps(&mut all, group, &name, &expression, unit, &comment);
    }
    if all.is_empty() {
        // Held edits only: the message is the check's.
        d.error = held_error;
        return;
    }
    let ran = match all.as_slice() {
        [("parameters.change", params)] => change(app, d, params.clone()),
        _ => app.run_as_one(&all),
    };
    match ran {
        Ok(()) => {
            redesign::renamed_batch(app, d, &renamed);
            d.error = held_error;
            // Listed once, right after the edit, before anything else can change it (#15377).
            let listed = if applied.is_empty() { Vec::new() } else { self::rows(app) };
            for name in applied {
                d.editing.remove(&name);
                // The first live edit keeps the expression to put back (#15377); the design may
                // write the edit differently (`30` becomes `30 mm`), so what it lists now is what
                // Cancel later checks is still there.
                if let Some(r) = find(&name)
                    && let Some(now) = listed.iter().find(|l| l.name == name)
                {
                    d.applied.entry(name).or_insert_with(|| (r.expression.clone(), String::new())).1 = now.expression.clone();
                }
            }
            for name in comments {
                d.comments.remove(&name);
            }
        }
        Err(error) => {
            d.error = Some(error.clone());
            ui_kit::Grid::refuse(ctx, grid_state(d, salt), &error);
        }
    }
}

// A submitted worker command still names the old parameters. Finishing an
// active cell may itself start a worker, so check again before consuming the action.
fn finish_group_action(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog, all: &[Row]) {
    let busy = |app: &SolveApp, d: &ParamsDialog| !d.applying.is_empty() || app.computing_since().is_some() || !app.deferred_queue.is_empty();
    if d.group_action.is_none() || busy(app, d) {
        return;
    }
    if !redesign::finish_view_edit(app, ctx, d, all) {
        d.group_action = None;
    } else if !busy(app, d)
        && let Some((command, params)) = d.group_action.take()
    {
        redesign::run_group_action(app, d, all, command, params);
    }
}

fn change_entries(params: &Value) -> Vec<(String, String)> {
    match (params.get("name").and_then(Value::as_str), params.get("expression").and_then(Value::as_str)) {
        (Some(name), Some(expression)) => vec![(name.to_owned(), expression.to_owned())],
        _ => params
            .get("changes")
            .and_then(Value::as_object)
            .map(|changes| changes.iter().filter_map(|(name, e)| Some((name.clone(), e.as_str()?.to_owned()))).collect())
            .unwrap_or_default(),
    }
}

/// Record the outcome of an off-thread `parameters.change` in the open dialog so a refusal keeps
/// the dialog open with its error and restores the rejected drafts instead of closing silently.
pub(crate) fn deferred_change_finished(app: &mut SolveApp, params: &Value, error: Option<&str>) {
    let Some(d) = app.params.as_mut() else { return };
    if let Some(error) = error {
        d.error = Some(error.to_owned());
        d.close_after_apply = false;
        d.group_action = None;
        for (name, expr) in change_entries(params) {
            d.editing.entry(name.clone()).or_insert(expr);
            d.applying.remove(&name);
        }
    }
}

/// Run a `parameters.change` as the timeline's commands run (#6777): a rebuild that takes a while
/// computes off the window thread, which goes on drawing meanwhile, and its rows show the
/// expressions being applied until the change is in.
fn change(app: &mut SolveApp, d: &mut ParamsDialog, params: Value) -> Result<(), String> {
    let applying = change_entries(&params);
    app.run_heavy("parameters.change", params)?;
    if app.computing_since().is_some() || !app.deferred_queue.is_empty() {
        d.applying.extend(applying);
    }
    Ok(())
}

fn unit_label(u: &str) -> &str {
    if u.is_empty() { solidcraft_ui_text::tr_label("none") } else { u }
}

/// Only a fresh Enter in this field submits; held keys and unrelated focus do not.
fn enter_for(ui: &mut egui::Ui, focused: bool) -> bool {
    focused
        && ui.input_mut(|i| {
            let fresh = i.raw.events.iter().any(|event| {
                matches!(event,
            egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if *modifiers == egui::Modifiers::NONE)
            });
            if fresh {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            }
            fresh
        })
}

/// The expression edits waiting for Apply (#9279): each non-empty draft (or empty text draft)
/// that differs from the design.
fn held(d: &ParamsDialog, rows: &[Row]) -> serde_json::Map<String, Value> {
    rows.iter()
        .filter(|r| !r.read_only)
        .filter_map(|r| {
            d.editing.get(&r.name).filter(|e| (is_text_param(r) || !e.trim().is_empty()) && **e != r.expression).map(|e| (r.name.clone(), json!(e)))
        })
        .collect()
}

/// The hint at the top of the dialog: when edits apply, as the check box under it says.
fn hint(live: bool) -> &'static str {
    if live { tr!("manage.parameters_hint") } else { tr!("parameters.held_hint") }
}

/// The footer's note of the edits waiting for Apply, if any.
fn held_status(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some(tr!("parameters.held_one").to_string()),
        n => Some(tr!("parameters.held", count = &n.to_string())),
    }
}

/// Set the edits waiting for Apply together: one `parameters.change`, so the design rebuilds once
/// and one undo takes them all back. A single edit goes as `name, expression`, which can also
/// rename (`new = …`). False, with the error shown and the edits kept, when it is refused.
fn apply_held(app: &mut SolveApp, d: &mut ParamsDialog, rows: &[Row]) -> bool {
    apply_pending_expressions(app, d, rows, false)
}

/// Apply pending expression edits from `d.editing`, optionally recording them in `d.applied` when
/// committed in live mode so a subsequent Cancel still puts them back.
fn apply_pending_expressions(app: &mut SolveApp, d: &mut ParamsDialog, rows: &[Row], record_live: bool) -> bool {
    let text_params: std::collections::HashSet<&str> = rows.iter().filter(|r| is_text_param(r)).map(|r| r.name.as_str()).collect();
    d.editing.retain(|name, expr| text_params.contains(name.as_str()) || !expr.trim().is_empty());
    let changes = held(d, rows);
    let params = match changes.iter().next() {
        None => return true,
        Some((name, expression)) if changes.len() == 1 => json!({"name": name, "expression": expression}),
        Some(_) => json!({"changes": changes}),
    };
    d.error = change(app, d, params).err();
    if d.error.is_some() {
        return false;
    }
    let listed = if record_live { self::rows(app) } else { Vec::new() };
    for name in changes.keys() {
        d.editing.remove(name);
        if record_live
            && let Some(r) = rows.iter().find(|r| r.name == *name)
            && let Some(now) = listed.iter().find(|l| l.name == *name)
        {
            d.applied.entry(name.clone()).or_insert_with(|| (r.expression.clone(), String::new())).1 = now.expression.clone();
        }
    }
    true
}

/// Commit any uncommitted edits when OK or Apply is pressed (#25551).
///
/// Pressing OK while an Expression, Comment, Name, or Add-row editor still has focus (for example
/// via accessibility invoke, a single-frame click, or after a live refusal on the same frame) must
/// apply the active edit before closing, or keep the dialog open with its error when refused.
fn commit_pending(app: &mut SolveApp, d: &mut ParamsDialog, rows: &[Row], live: bool, action: ui_kit::Action) -> bool {
    if !matches!(action, ui_kit::Action::Ok | ui_kit::Action::Apply) {
        return true;
    }
    if !apply_pending_expressions(app, d, rows, live) {
        return false;
    }
    if action != ui_kit::Action::Ok {
        return true;
    }
    if !d.applying.is_empty() {
        d.close_after_apply = true;
        return false;
    }
    let comments: Vec<(String, String)> =
        rows.iter().filter_map(|r| d.comments.get(&r.name).filter(|c| **c != r.comment).map(|c| (r.name.clone(), c.clone()))).collect();
    for (name, comment) in comments {
        if let Err(error) = app.run("parameters.comment", json!({"name": name, "comment": comment})) {
            d.error = Some(error);
            return false;
        }
        d.comments.remove(&name);
    }
    if let Some((old, new)) = d.renaming.clone() {
        let trimmed = new.trim();
        let promoting = d.redesign.naming.as_ref().is_some_and(|(name, _, _)| name == &old);
        if trimmed != old || promoting {
            if let Err(error) = redesign::validate_name(app, &old, trimmed, promoting) {
                d.error = Some(error);
                return false;
            }
            if trimmed != old {
                let mut steps = vec![("parameters.rename", json!({"name": old, "new_name": trimmed}))];
                if d.redesign.naming.as_ref().is_some_and(|(name, star, _)| name == &old && *star) {
                    steps.push(("parameters.favorite", json!({"name": trimmed, "favorite": true})));
                }
                if let Err(error) = app.run_as_one(&steps) {
                    d.error = Some(error);
                    return false;
                }
                redesign::renamed(app, d, &old, trimmed);
            }
        }
        d.renaming = None;
    }
    if d.adding && has_draft(d) {
        if d.new_name.trim().is_empty() || d.new_expr.trim().is_empty() {
            refuse_add(app, d, tr!("parameters.grid_new_needs").to_owned());
            return false;
        }
        let unit = UNITS.get(d.new_unit).copied().unwrap_or("mm");
        if let Err(error) = new_check(app, d, unit) {
            refuse_add(app, d, error);
            return false;
        }
        match add_parameter(app, d, unit) {
            Ok(_) => {
                d.new_name.clear();
                d.new_comment.clear();
                d.new_expr.clear();
                d.error = None;
                d.new_refused = None;
            }
            Err(error) => {
                refuse_add(app, d, error);
                return false;
            }
        }
    }
    true
}

/// Put back the expressions applied live since the dialog opened (#15377): one
/// `parameters.change`, so the design rebuilds once and one undo (or redo) covers them. A
/// parameter changed since by something else (an agent, an undo) or gone (renamed, deleted) is
/// left as it is. False, with the error shown, when the put-back is refused; what to put back is kept for the next try.
/// An edit still computing off the window thread (#6777) is not in the design yet: its put-back
/// waits its turn behind it.
fn revert_applied(app: &mut SolveApp, d: &mut ParamsDialog) -> bool {
    if d.applied.is_empty() {
        return true;
    }
    let now = rows(app);
    let changes: serde_json::Map<String, Value> = d
        .applied
        .iter()
        .filter_map(|(name, (before, listed))| {
            let current = &now.iter().find(|r| r.name == *name)?.expression;
            (d.applying.contains_key(name) || (listed == current && current != before)).then(|| (name.clone(), json!(before)))
        })
        .collect();
    if !changes.is_empty() {
        let params = json!({"changes": changes});
        d.error = if d.applying.is_empty() { app.run("parameters.change", params) } else { app.run_heavy("parameters.change", params) }.err();
        if d.error.is_some() {
            return false;
        }
    }
    d.applied.clear();
    true
}

/// "Apply each change as you leave its field", remembered across sessions (#9279). Turning it
/// back on applies what was waiting.
fn apply_live_checkbox(ui: &mut egui::Ui, live: &mut bool, status: Option<&str>) {
    let response = ui_kit::checkbox(ui, tr!("parameters.apply_live"), live)
        .backing_on_hover_text(tr!("parameters.apply_live_tip"))
        .backing_on_hover_text(status.unwrap_or_else(|| hint(*live)));
    crate::scenario::publish_target("params:apply_live", response.rect);
}

/// "Group model parameters by component" (#20648), remembered across sessions; off lists the model
/// parameters flat, in listing order.
fn group_checkbox(app: &mut SolveApp, ui: &mut egui::Ui) {
    let response = ui_kit::checkbox(ui, tr!("parameters.group_by_component"), &mut app.preferences.params_group_by_component);
    crate::scenario::publish_handle("params:group_by_component", response.rect.center());
}

/// The add row's draft (name, unit, expression, comment) an add was refused with, the design
/// document the refusal was about, and the message. The message is about that draft in that
/// design, as a dialog's refused OK is about its inputs and the design (#641): once either
/// changes, the message goes and the expression cell's own live check says what is wrong now, if
/// anything. A design change replaces the session's document (`Session::execute` keeps the one a
/// command started from, so an edit lands at a new address, and a refused command puts the old
/// one back); a selection or display change keeps it, though it moves the session's revision.
/// The row edits' messages live in `ParamsDialog::error`, apart from this one, so neither can
/// be taken for the other.
#[derive(Debug)]
struct NewRefused {
    draft: (String, usize, String, String),
    doc: Arc<solidcraft_engine::doc::Document>,
    error: String,
}

impl NewRefused {
    /// Whether the add row still holds the draft the refusal was about.
    fn same_draft(&self, d: &ParamsDialog) -> bool {
        self.draft.0 == d.new_name && self.draft.1 == d.new_unit && self.draft.2 == d.new_expr && self.draft.3 == d.new_comment
    }
}

fn new_draft(d: &ParamsDialog) -> (String, usize, String, String) {
    (d.new_name.clone(), d.new_unit, d.new_expr.clone(), d.new_comment.clone())
}

/// Show why the add was refused, for as long as the draft and the design stay as they are. It
/// takes the banner from an earlier action's message, as every action's result does.
fn refuse_add(app: &SolveApp, d: &mut ParamsDialog, error: String) {
    d.new_refused = Some(NewRefused { draft: new_draft(d), doc: app.session.doc.clone(), error });
    d.error = None;
}

/// A refused add's message gives way once its draft changes or the design document is another
/// one (the design document the refusal was about; a selection or display change keeps it).
fn forget_refused_add(app: &SolveApp, d: &mut ParamsDialog) {
    if let Some(was) = &d.new_refused
        && (!Arc::ptr_eq(&was.doc, &app.session.doc) || !was.same_draft(d))
    {
        d.new_refused = None;
    }
}

fn group_id(salt: &str) -> Option<u64> {
    salt.strip_prefix("user-group:")?.parse().ok()
}

fn has_draft(d: &ParamsDialog) -> bool {
    [&d.new_name, &d.new_expr, &d.new_comment].iter().any(|field| !field.trim().is_empty())
}

/// Both pasted rows and the regular draft use the same all-or-nothing command batch.
fn add_steps(steps: &mut Vec<(&'static str, Value)>, group: Option<u64>, name: &str, expression: &str, unit: &str, comment: &str) {
    steps.push(("parameters.add", json!({"name": name, "expression": expression, "unit": unit, "comment": comment})));
    if let Some(id) = group {
        steps.push(("parameters.group.assign", json!({"name": name, "group": id})));
    }
}

fn draft_name(app: &SolveApp, group: Option<u64>, name: &str) -> String {
    if !name.contains('.')
        && let Some(id) = group
        && let Ok(tree) = app.session.doc.user_parameter_groups.tree()
        && let Some((_, path, _)) = tree.iter().find(|(g, ..)| g.id == id && g.namespace)
    {
        return format!("{path}.{name}");
    }
    name.to_owned()
}

fn add_parameter(app: &mut SolveApp, d: &ParamsDialog, unit: &str) -> Result<(), String> {
    let mut steps = Vec::new();
    let name = draft_name(app, d.new_group, d.new_name.trim());
    add_steps(&mut steps, d.new_group, &name, &d.new_expr, unit, &d.new_comment);
    app.run_as_one(&steps)
}

/// The add row, one cell per column of the user table it ends.
fn add_row(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    right: f32,
    tree_meta: Option<&params::tree_presenter::BandTreeMeta>,
    star_col_width: f32,
) {
    let name_id = ui.make_persistent_id("pnew_name");
    let expr_id = ui.make_persistent_id("pnew_expr");
    let picking = crate::expression_complete::picking_suggestion(ui.ctx(), expr_id);
    let comment_id = ui.make_persistent_id("pnew_comment");
    let focused_id = ui.memory(|m| [name_id, expr_id, comment_id].into_iter().find(|id| m.has_focus(*id) || m.had_focus_last_frame(*id)));
    let mut row_ids = vec![name_id, expr_id, comment_id];
    let menu_was_open = egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx());
    let mut submit = false;
    let mut left = false;
    let mut discard = false;
    let mut comment_rect = egui::Rect::NOTHING;
    let mut unit_picker = None;
    let pick_unit = |ui: &mut egui::Ui, selected: &mut usize| {
        let units: Vec<_> = UNITS.iter().map(|u| unit_label(u)).collect();
        ui_kit::dropdown(ui, "pnew_unit", selected, &units)
    };
    let reveal = d.focus_new;
    let order = redesign::column_order(d);
    let name_placeholder = d
        .new_group
        .and_then(|gid| d.user_groups.iter().find(|g| g.id == gid && g.namespace))
        .and_then(|g| d.group_paths.get(&g.id))
        .map_or_else(|| "new parameter".to_owned(), |path| format!("{path}.name"));
    let response = table.row(ui, "new", false, |row| {
        for &col in order {
            row.cell(|ui| match col {
                NAME => {
                    if let Some(meta) = tree_meta
                        && !d.redesign.narrow
                    {
                        let t = solidcraft_theme::Tokens::get();
                        let metrics = ui_kit::TreeMetrics::from_tokens(&t);
                        let cell = ui.max_rect();
                        let table_left = cell.left() - (t.space_4 + t.space_8 + star_col_width + t.space_8);
                        let spec = ui_kit::TreeRowSpec {
                            depth: meta.depth,
                            state: ui_kit::TreeRowState::Draft,
                            leading_slot_width: Some(params::tree_presenter::TREE_STAR_SLOT),
                            ..Default::default()
                        };
                        let layout = metrics.layout_row(table_left, cell, &spec);
                        let indent = (layout.draft_editor_left - cell.left()).clamp(0.0, (cell.width() - 36.0).max(0.0));
                        if indent > 0.0 {
                            ui.add_space(indent);
                            ui.spacing_mut().text_edit_width = ui.available_width().max(36.0);
                        }
                    }
                    let response = ui_kit::cell_editor(ui, name_id, &mut d.new_name, &name_placeholder, false);
                    crate::scenario::publish_handle("param:new:name", response.rect.center());
                    if d.focus_new {
                        response.request_focus();
                        d.focus_new = false;
                    }
                    left |= response.lost_focus();
                }
                UNIT => {
                    unit_picker = Some(pick_unit(ui, &mut d.new_unit));
                }
                EXPRESSION | VALUE => {
                    let unit = UNITS.get(d.new_unit).copied().unwrap_or("mm");
                    let live = if d.new_expr.trim().is_empty() { Ok(String::new()) } else { new_check(app, d, unit) };
                    let (value, invalid) = match live {
                        Ok(v) => (v, false),
                        Err(_) if crate::expression_complete::navigating(ui.ctx(), expr_id) => (String::new(), false),
                        Err(e) => (e, true),
                    };
                    if col == EXPRESSION {
                        let response = ui_kit::wide_cell_editor(ui, expr_id, &mut d.new_expr, "Expression", invalid, right, (&value, invalid));
                        crate::scenario::publish_handle("param:new:expression", response.rect.center());
                        let completed = complete(ui, &response, &mut d.new_expr);
                        submit = !completed && enter_for(ui, focused_id.is_some());
                        left |= !completed && response.lost_focus();
                    } else {
                        ui_kit::text(ui, &value, ui_kit::Text::Value("new_value", invalid));
                    }
                }
                COMMENT => {
                    let response = ui_kit::expandable_cell_editor(ui, comment_id, &mut d.new_comment, "Comment", "param:new:comment");
                    comment_rect = response.rect;
                    crate::scenario::publish_handle("param:new:comment", response.rect.center());
                    left |= response.lost_focus();
                    submit |= enter_for(ui, focused_id.is_some());
                }
                redesign::USED if !order.contains(&COMMENT) && !d.redesign.narrow => {
                    let hint = if ui.available_width() < 76.0 { "" } else { "Comment" };
                    let response = ui_kit::expandable_cell_editor(ui, comment_id, &mut d.new_comment, hint, "param:new:comment")
                        .backing_on_hover_text(solidcraft_ui_text::tr_label("Comment"));
                    comment_rect = response.rect;
                    crate::scenario::publish_handle("param:new:comment", response.rect.center());
                    left |= response.lost_focus();
                    submit |= enter_for(ui, focused_id.is_some());
                }
                ACTIONS => {
                    let response = ui_kit::bin_button(ui, "Delete");
                    row_ids.push(response.id);
                    crate::scenario::publish_handle("param:new:delete", response.rect.center());
                    left |= response.lost_focus();
                    discard = response.clicked();
                }
                _ => {}
            });
        }
    });
    if let Some(meta) = tree_meta
        && !d.redesign.narrow
    {
        params::tree_presenter::paint_draft_tree_lines(ui, response.rect, meta);
    }
    // The narrow table has no Unit column. Keep the same picker just below the draft.
    let unit_picker = unit_picker.unwrap_or_else(|| ui_kit::row(ui, "Unit", |ui| pick_unit(ui, &mut d.new_unit)));
    row_ids.push(unit_picker.id);
    left |= unit_picker.lost_focus();
    crate::scenario::publish_handle("param:new:unit", unit_picker.rect.center());
    let mut draft_rect = response.rect.union(unit_picker.rect);
    // Nor a Comment column (when both Comment and Used by are hidden): its box follows the unit picker (#26760).
    if !order.contains(&COMMENT) && !order.contains(&redesign::USED) && d.redesign.view == redesign::View::Named {
        let comment =
            ui_kit::row(ui, "Comment", |ui| ui_kit::expandable_cell_editor(ui, comment_id, &mut d.new_comment, "Comment", "param:new:comment"));
        comment_rect = comment.rect;
        crate::scenario::publish_handle("param:new:comment", comment.rect.center());
        left |= comment.lost_focus();
        submit |= enter_for(ui, focused_id.is_some());
        draft_rect = draft_rect.union(comment.rect);
    }
    crate::scenario::publish_rect("dialog:table:user:new", draft_rect);
    for label in ["", "Name", "Unit", "Expression", "Value", "Comment", "Actions"] {
        if let Some(rect) = crate::scenario::rect_of(&format!("dialog:table:parameters:new:cell:{label}")) {
            crate::scenario::publish_rect(&format!("dialog:table:user:new:cell:{label}"), rect);
        }
    }
    if reveal {
        table.reveal_row(draft_rect);
    }
    let unit = UNITS.get(d.new_unit).copied().unwrap_or("mm");
    let blank = d.new_expr.trim().is_empty();
    let live = if blank { Err(String::new()) } else { new_check(app, d, unit) };
    let valid = !d.new_name.trim().is_empty() && live.is_ok();
    crate::scenario::publish_count("param:new:valid", f64::from(valid));
    let clicked = ui.input(|i| i.pointer.any_click().then(|| i.pointer.interact_pos()).flatten());
    let inside_row = |p| draft_rect.contains(p) || comment_rect.contains(p);
    let clicked_outside = !reveal && !picking && !menu_was_open && clicked.is_some_and(|p| !inside_row(p));
    // Losing a cell's focus is not leaving the draft: a click or Tab into another cell
    // must keep its values and geometry (#4461). The unit menu and comment overlay belong to the draft too.
    let left_row = !menu_was_open
        && !(egui::Popup::is_any_open(ui.ctx()) || crate::ui_kit::Menu::any_open(ui.ctx()))
        && (clicked_outside || (left && !ui.memory(|m| row_ids.iter().any(|id| m.has_focus(*id))) && !clicked.is_some_and(inside_row)));
    let abandoned = d.new_name.trim().is_empty() && clicked_outside;
    if discard || abandoned {
        d.clear_add();
    } else if submit || (left_row && valid) {
        if blank {
            // Enter after a name, before an expression is typed: on to the expression box. On an
            // empty row (as after an add), the box keeps the focus a single-line Enter gives up.
            let to = if d.new_name.trim().is_empty() { focused_id } else { Some(expr_id) };
            if let Some(id) = to {
                ui.memory_mut(|m| m.request_focus(id));
            }
            return;
        }
        if let Err(error) = live {
            refuse_add(app, d, error);
            if let Some(id) = focused_id {
                ui.memory_mut(|m| m.request_focus(id));
            }
            return;
        }
        match add_parameter(app, d, unit) {
            Ok(_) => {
                d.new_name.clear();
                d.new_comment.clear();
                d.new_expr.clear();
                d.error = None;
                d.new_refused = None;
                d.adding = true;
                d.focus_new = submit;
            }
            Err(error) => {
                refuse_add(app, d, error);
                // Enter stays in the field that was submitted. A click into another cell
                // has to keep that cell, or an invalid name cannot be corrected (#3965).
                if submit && let Some(id) = focused_id {
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
        }
    }
}

/// A completion offered under an expression box.
#[derive(Clone, Debug)]
pub struct Suggestion {
    pub text: String,
    pub kind: String,
    pub detail: String,
}

#[derive(Clone, Default)]
struct Cache {
    doc: std::sync::Weak<solidcraft_engine::doc::Document>,
    doc_revision: u64,
    state: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    all: Arc<Vec<Suggestion>>,
    /// How many parameters Down arrow lists (`Prefs::parameter_list_rows`).
    every: usize,
}

fn cache_id() -> egui::Id {
    egui::Id::unique("sc_param_completions")
}

fn needs_completions_id() -> egui::Id {
    egui::Id::unique("sc_param_completions_needed")
}

/// Ask [`show`] to publish completions at the end of this frame for a focused expression box
/// that actually wants suggestions (#24011). Requests a repaint when the cache is not yet built.
pub(crate) fn request_completions(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(needs_completions_id(), frame));
    if ctx.data(|d| d.get_temp::<Cache>(cache_id())).is_none() {
        ctx.request_repaint();
    }
}

fn cache_current(app: &SolveApp, ctx: &egui::Context) -> bool {
    let doc_revision = app.session.doc_revision();
    let doc_weak = Arc::downgrade(&app.session.doc);
    let state = app.session.model.state();
    let state_weak = Arc::downgrade(&state);
    let every =
        usize::from(app.preferences.parameter_list_rows.clamp(*crate::prefs::PARAMETER_LIST_ROWS.start(), *crate::prefs::PARAMETER_LIST_ROWS.end()));
    ctx.data(|d| d.get_temp::<Cache>(cache_id())).is_some_and(|c| {
        c.doc_revision == doc_revision
            && c.every == every
            && std::sync::Weak::ptr_eq(&c.doc, &doc_weak)
            && std::sync::Weak::ptr_eq(&c.state, &state_weak)
    })
}

/// Evict any stale completion cache before dialogs run, and populate it early when a focused text
/// box receives identifier-editing or caret-moving input (`Text`, `ImeEvent::Commit`, `Paste`,
/// `Ctrl+Space`, `ArrowDown`, `ArrowLeft`, `ArrowRight`, `Home`, `End`, `Backspace`, `Delete`),
/// so a cold cache still opens its popup on that very frame and never misses a next-frame `Tab`
/// or `Enter` completion (#24011).
pub(crate) fn publish_if_typing(app: &mut SolveApp, ctx: &egui::Context) {
    let (popup_open, popup_accepting) = crate::expression_complete::open_state(ctx);
    if !cache_current(app, ctx) {
        if popup_accepting {
            // Keep the displayed list through this frame so an accepted Tab/Enter applies the
            // exact row the user saw; `publish_if_requested` refreshes it after the editor runs.
            return;
        } else if popup_open {
            publish(app, ctx);
        } else {
            ctx.data_mut(|d| d.remove_temp::<Cache>(cache_id()));
        }
    }
    if ctx.memory(|m| m.focused().is_none()) {
        return;
    }
    let typing = crate::expression_complete::explicit_open(ctx)
        || ctx.input(|i| {
            i.raw.events.iter().any(|e| match e {
                egui::Event::Text(t) | egui::Event::Ime(egui::ImeEvent::Commit(t)) => t.chars().any(|c| c.is_alphabetic() || c == '_'),
                egui::Event::Paste(_) => true,
                egui::Event::Key { key: egui::Key::Space, pressed: true, modifiers, .. } if modifiers.ctrl => true,
                egui::Event::Key {
                    key:
                        egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight
                        | egui::Key::Home
                        | egui::Key::End
                        | egui::Key::Backspace
                        | egui::Key::Delete,
                    pressed: true,
                    ..
                } => true,
                _ => false,
            })
        });
    if typing {
        publish(app, ctx);
    }
}

#[cfg(test)]
pub(crate) mod publish_count {
    use std::cell::Cell;

    thread_local! {
        static COUNT: Cell<usize> = const { Cell::new(0) };
    }

    pub fn record() {
        COUNT.with(|c| c.set(c.get() + 1));
    }

    pub fn take() -> usize {
        COUNT.with(|c| c.replace(0))
    }
}

/// Keep the completion list (parameters, functions, constants, units) for this revision of the
/// design where expression boxes can reach it. Called once per frame.
pub fn publish(app: &mut SolveApp, ctx: &egui::Context) {
    if cache_current(app, ctx) {
        return;
    }
    let doc_revision = app.session.doc_revision();
    let doc_weak = Arc::downgrade(&app.session.doc);
    let state = app.session.model.state();
    let state_weak = Arc::downgrade(&state);
    let every =
        usize::from(app.preferences.parameter_list_rows.clamp(*crate::prefs::PARAMETER_LIST_ROWS.start(), *crate::prefs::PARAMETER_LIST_ROWS.end()));
    #[cfg(test)]
    publish_count::record();
    use solidcraft_engine::schema::parameters::CompletionKind;
    let mut seen = std::collections::HashSet::new();
    let all = solidcraft_engine::cmd::completion_catalog(&app.session)
        .into_iter()
        .filter(|s| seen.insert(s.text.clone()))
        .map(|s| {
            let kind = match s.kind {
                CompletionKind::Group => "group",
                CompletionKind::Parameter => "parameter",
                CompletionKind::Function => "function",
                CompletionKind::Constant => "constant",
                CompletionKind::Unit => "unit",
            };
            Suggestion { text: s.text, kind: kind.into(), detail: s.detail }
        })
        .collect();
    ctx.data_mut(|d| {
        d.insert_temp(cache_id(), Cache { doc: doc_weak, doc_revision, state: state_weak, all: Arc::new(all), every });
    });
}

/// The identifier being typed before `cursor` (chars) and where it starts.
pub(crate) fn word_before(text: &str, cursor: usize) -> (usize, String) {
    let prefix = text.char_indices().nth(cursor).and_then(|(end, _)| text.get(..end)).unwrap_or(text);
    let word = solidcraft_engine::cmd::completion_word(prefix);
    (prefix.chars().count() - word.chars().count(), word.to_owned())
}

/// Suggestions for the word being typed.
#[cfg(test)]
pub fn suggestions(ctx: &egui::Context, word: &str) -> Vec<Suggestion> {
    suggestions_for(ctx, word, false)
}

pub(crate) fn suggestions_for(ctx: &egui::Context, word: &str, explicit: bool) -> Vec<Suggestion> {
    if (!explicit && word.is_empty()) || word.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    let all = ctx.data(|d| d.get_temp::<Cache>(cache_id())).map(|c| c.all).unwrap_or_default();
    // A complete token stays out of its own list; longer names that start with it are still
    // offered (passively: see `expression_complete`, #3663), but only those: `in` lists `inner`,
    // not every name with `in` somewhere in it. A typed unit is complete in every sense, so only
    // parameters, functions and constants extend it: `in` does not offer `inch`.
    let exact = !explicit && all.iter().any(|s| s.kind != "group" && s.text == word);
    let mut buckets: [Vec<&Suggestion>; 3] = Default::default();
    for s in all.iter() {
        if (!explicit && s.text.trim_end_matches('(') == word) || (exact && s.kind == "unit") {
            continue;
        }
        let rank = if matches!(s.kind.as_str(), "parameter" | "group") {
            solidcraft_engine::cmd::completion_rank(&s.text, word)
        } else {
            s.text.get(..word.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(word)).then_some(0)
        };
        if let Some(rank) = rank
            && (!exact || rank == 0)
            && let Some(bucket) = buckets.get_mut(usize::from(rank))
            && bucket.len() < 8
        {
            bucket.push(s);
            if rank == 0 && bucket.len() == 8 {
                break;
            }
        }
    }
    buckets.into_iter().flatten().take(8).cloned().collect()
}

/// The named parameters, in the order the list offers them (favourites and the design's own
/// first), up to the Preferences' cap rather than a typed word's eight: what Down arrow in an
/// empty expression box shows (#9246).
pub(crate) fn every_parameter(ctx: &egui::Context) -> Vec<Suggestion> {
    let Some(cache) = ctx.data(|d| d.get_temp::<Cache>(cache_id())) else { return Vec::new() };
    cache.all.iter().filter(|s| matches!(s.kind.as_str(), "parameter" | "group")).take(cache.every).cloned().collect()
}

/// Is `word` itself one of the known tokens (a parameter or dimension name, a constant or a
/// unit)? Such a word is ready to submit as typed; the popup then only offers longer names.
pub(crate) fn exact_token(ctx: &egui::Context, word: &str) -> bool {
    let all = ctx.data(|d| d.get_temp::<Cache>(cache_id())).map(|c| c.all).unwrap_or_default();
    all.iter().any(|s| s.kind != "group" && s.text == word)
}

/// Is `word` a unit (`mm`, `in`, `deg`, ...)? Checked directly against the static unit table so
/// numeric+unit boxes (`2 mm`) never need the parameter completion cache to recognise their unit.
pub(crate) fn unit_token(_ctx: &egui::Context, word: &str) -> bool {
    !word.is_empty() && expr::UNITS.iter().any(|(u, _, _)| *u == word)
}

/// Offer keyboard and pointer completions under a focused expression box, and step a plain
/// number in it with Up/Down or the wheel (`value_step`, #2320).
/// Returns true when either changed the text; callers must not submit that frame.
pub fn complete(ui: &mut egui::Ui, resp: &egui::Response, text: &mut String) -> bool {
    let changed = crate::expression_complete::complete(ui, resp, text) || crate::value_step::step(ui, resp, text);
    ui_kit::note_numeric_edit(ui, resp, Some(text), resp.changed(), changed);
    changed
}

/// SolidCraft's expression language for the kit's value fields: literals and units as
/// `doc::expr` reads them, completion and stepping by [`complete`].
pub(crate) struct DocExpressions;

impl ui_kit::Expressions for DocExpressions {
    fn is_literal(&self, text: &str) -> bool {
        solidcraft_engine::doc::expr::is_literal(text)
    }

    fn is_unit(&self, unit: &str) -> bool {
        solidcraft_engine::doc::expr::unit_info(unit).is_some()
    }

    fn unit_is_prefix(&self, unit: &str) -> bool {
        let unit = if unit == "μ" { "µ" } else { unit };
        // Only a unit the typing can still reach with letters counts: `mm` is complete although
        // `mm²` and `mm³` start with it.
        !unit.is_empty()
            && solidcraft_engine::doc::expr::UNITS
                .iter()
                .any(|(name, _, _)| name.strip_prefix(unit).is_some_and(|rest| !rest.is_empty() && rest.chars().all(char::is_alphabetic)))
    }

    fn complete(&self, ui: &mut egui::Ui, response: &egui::Response, text: &mut String) -> bool {
        complete(ui, response, text)
    }

    fn numeric_step_delta(&self, ui: &egui::Ui, id: egui::Id, hovered: bool) -> f64 {
        crate::value_step::numeric_delta(ui, id, hovered)
    }

    fn unit_scale(&self, units: &str) -> (f64, &'static str) {
        crate::prefs::unit_scale(units)
    }

    fn length_number(&self, mm: f64, unit: &str, decimals: u8) -> String {
        crate::prefs::length_number(mm, unit, decimals)
    }

    fn parse_length_mm(&self, text: &str, scale: f64) -> Option<f64> {
        crate::prefs::parse_length_mm(text, scale)
    }

    fn scrub_step(&self, unit: &str, half_height_mm: Option<f64>, current_value: f64) -> f64 {
        match solidcraft_engine::doc::expr::unit_info(unit) {
            Some((solidcraft_engine::doc::expr::Kind::Angle, _)) => {
                if unit.trim().eq_ignore_ascii_case("rad") {
                    0.01
                } else {
                    1.0
                }
            }
            Some((solidcraft_engine::doc::expr::Kind::Length, scale)) if scale > 0.0 => {
                let hh_mm = half_height_mm.unwrap_or(100.0);
                let hh_unit = hh_mm / scale;
                ui_kit::snap_to_125((hh_unit * 0.001).max(1e-9))
            }
            _ => ui_kit::scrub_step(current_value),
        }
    }
}

/// Give the kit's value fields in `ctx` SolidCraft's expressions, unless they have them already.
/// The app calls this at the start of each frame entry point, so every context it draws into has them.
pub(crate) fn install_expressions(ctx: &egui::Context) {
    if ui_kit::expressions(ctx).is_none() {
        ui_kit::install_expressions(ctx, Arc::new(DocExpressions));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redesign_model() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.app.run("solid.box", json!({"length":10,"width":20,"height":30})).unwrap();
        h.app.start("parameters.change");
        h.frames(4);
        h
    }

    /// #28815: Export CSV on a design whose parameters are all dimensions writes the header
    /// only, since export writes user parameters only, and the window says why on its hint line
    /// (not as an error). With a user parameter the export has its row and the hint goes.
    #[test]
    fn exporting_a_design_with_only_dimension_parameters_shows_why_the_file_is_empty() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1280,"height":720}));
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Base"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 30]})),
            ("sketch.dimension", json!({"entities": ["l1"], "value": 40})),
            ("sketch.dimension", json!({"entities": ["l2"], "value": 30})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 10, "body_name": "Block"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        let path = h.dir.join("p.csv");
        let chosen = path.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        h.app.start("parameters.change");
        h.frames(4);
        h.step(&json!({"click": {"handle": "params:io:menu"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:export_csv"}})).unwrap();
        h.settle();
        h.frames(2);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "name,unit,expression,value,comment,favorite\n");
        let want = "No user parameters to export. This design has 3 dimension parameters (feature or sketch), which export does \
                    not write; add user parameters in the Parameters window to export them.";
        let d = h.app.params.as_ref().expect("the window stays open");
        assert_eq!(d.notice.as_deref(), Some(want));
        assert!(d.error.is_none(), "{:?}", d.error);
        assert!(h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == want)), "the hint is drawn");

        h.app.run("parameters.add", json!({"name": "gap", "expression": "2 mm"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:io:menu"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:export_csv"}})).unwrap();
        h.settle();
        h.frames(2);
        assert!(std::fs::read_to_string(&path).unwrap().contains("gap,mm,2 mm"));
        assert!(h.app.params.as_ref().is_some_and(|d| d.notice.is_none() && d.error.is_none()));
    }

    #[test]
    fn params_redesign_header_and_footer_match_the_reference_layout() {
        let mut h = redesign_model();
        let card = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).unwrap();
        assert!(card.width() <= 900.0, "default opening width must stay <= 900 pt: {card:?}");
        let fav = crate::scenario::rect_of("params:view:favorites").unwrap();
        let groups = crate::scenario::rect_of("params:view:groups").unwrap();
        let dims = crate::scenario::rect_of("params:view:dimensions").unwrap();
        let new_group = crate::scenario::rect_of("params:user-group:create").unwrap();
        let search_mode = crate::scenario::rect_of("params:search:mode").unwrap();
        let filter = crate::scenario::rect_of("dialog:Filter").unwrap();
        let io_menu = crate::scenario::rect_of("params:io:menu").unwrap();
        let inspector = crate::scenario::rect_of("params:wb:inspector_toggle").unwrap();
        let more = crate::scenario::rect_of("params:header:actions").unwrap();
        assert!(
            fav.right() <= groups.left()
                && groups.right() <= dims.left()
                && dims.right() < new_group.left()
                && new_group.right() < search_mode.left()
                && search_mode.right() <= filter.left() + 2.0
                && filter.right() <= io_menu.left() + 2.0
                && io_menu.right() < inspector.left()
                && inspector.right() < more.left()
        );
        for rect in [fav, groups, dims, new_group, search_mode, io_menu, inspector, more] {
            assert!((rect.center().y - filter.center().y).abs() < 2.0, "{rect:?} vs {filter:?}");
            assert!(card.contains_rect(rect), "{rect:?} clipped by {card:?}");
        }
        let check = crate::scenario::rect_of("params:apply_live").unwrap();
        let footer = crate::scenario::rect_of("dialog:footer").unwrap();
        let cancel = crate::scenario::handle_at("dialog:Cancel").unwrap();
        let ok = crate::scenario::handle_at("dialog:OK").unwrap();
        assert!(footer.contains_rect(check) && check.right() < cancel.x && cancel.x < ok.x);
        assert!((check.center().y - ok.y).abs() < 1.0);
        assert!(crate::scenario::rect_of("dialog:hint:manage").is_none());
        assert!(!h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.job.text == hint(true))));
        h.step(&json!({"click":{"handle":"params:header:actions"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"params:cell_ranges"}})).unwrap();
        assert!(h.app.params.as_ref().unwrap().redesign.ranges);
    }

    #[test]
    fn params_redesign_bulk_actions_are_inside_the_table_and_clear_selection() {
        let mut h = redesign_model();
        for name in ["width", "height"] {
            h.app.run("parameters.add", json!({"name":name,"expression":"5 mm"})).unwrap();
            h.app.params.as_mut().unwrap().redesign.selected.insert(name.to_owned());
        }
        h.frames(4);
        let bar = crate::scenario::rect_of("params:bulk").unwrap();
        let table = crate::scenario::rect_of("dialog:table:parameters:viewport").unwrap();
        assert!(table.contains_rect(bar), "{table:?} should contain {bar:?}");
        for index in 0..4 {
            let action = crate::scenario::rect_of(&format!("params:bulk:action:{index}")).unwrap();
            assert!((action.height() - 24.0).abs() < 0.1);
            assert!(bar.contains_rect(action));
        }
        h.step(&json!({"click":{"handle":"params:bulk:action:0"}})).unwrap();
        assert!(h.app.session.doc.favorites.contains("width") && h.app.session.doc.favorites.contains("height"));
        h.step(&json!({"click":{"handle":"params:header:actions"}})).unwrap();
        h.step(&json!({"click":{"handle":"params:name_prefix"}})).unwrap();
        h.run(&json!([{"text":"size_"}])).unwrap();
        h.step(&json!({"click":{"handle":"params:apply_prefix"}})).unwrap();
        h.frames(2);
        assert!(h.app.session.doc.param("size_width").is_some() && h.app.session.doc.param("size_height").is_some());
        h.step(&json!({"click":{"handle":"params:bulk:clear"}})).unwrap();
        h.frames(2);
        assert!(h.app.params.as_ref().unwrap().redesign.selected.is_empty());
        assert!(crate::scenario::rect_of("params:bulk").is_none());
    }

    #[test]
    fn parameter_cell_text_clears_both_sides_of_the_focus_outline() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"width","expression":"25 mm"})).unwrap();
        h.frames(4);
        let d = h.app.params.as_ref().unwrap();
        let state = grid_state(d, "user");
        let columns = redesign::column_order(d);
        for (col, key) in [(NAME, "name"), (VALUE, "value"), (redesign::USED, "used_by")] {
            let index = columns.iter().position(|id| *id == col).unwrap();
            ui_kit::Grid::select(&h.ctx, state, "width", 0, index);
            h.frames(3);
            let cell = crate::scenario::rect_of(&format!("grid:user:width:{key}")).unwrap();
            let ring = h
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if cell.contains(r.rect.center())
                            && r.stroke.color == solidcraft_theme::Tokens::get().form_primary
                            && r.stroke.width == 1.5 =>
                    {
                        Some(r)
                    }
                    _ => None,
                })
                .expect("selected cell has a focus outline");
            let (clip, origin) = h
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if ring.rect.contains(t.pos) && !t.galley.job.text.is_empty() => Some((s.clip_rect, t.pos)),
                    _ => None,
                })
                .expect("cell contains text");
            assert!(
                clip.left() > ring.rect.left() + ring.stroke.width && clip.right() < ring.rect.right() - ring.stroke.width,
                "{key}: text clip {:?}, focus outline {:?}",
                clip,
                ring.rect
            );
            assert!((origin.x - clip.left()).abs() <= 0.5, "{key}: first glyph starts at {origin:?}, text clip {clip:?}");
        }
    }

    #[test]
    fn parameter_expression_cell_focus_outline_is_inset_like_the_name_cell() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"width","expression":"25 mm"})).unwrap();
        h.frames(4);
        let d = h.app.params.as_ref().unwrap();
        let state = grid_state(d, "user");
        let columns = redesign::column_order(d);
        let mut insets = Vec::new();
        for (col, key) in [(NAME, "name"), (EXPRESSION, "expression")] {
            let index = columns.iter().position(|id| *id == col).unwrap();
            ui_kit::Grid::select(&h.ctx, state, "width", 0, index);
            h.frames(3);
            let cell = crate::scenario::rect_of(&format!("grid:user:width:{key}")).unwrap();
            let ring = h
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if cell.contains(r.rect.center())
                            && r.stroke.color == solidcraft_theme::Tokens::get().form_primary
                            && r.stroke.width == 1.5 =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .expect("selected cell has a focus outline");
            insets.push((key, ring.top() - cell.top(), cell.bottom() - ring.bottom()));
        }
        assert!(insets[0].1 > 0.0, "name cell outline is inset: {insets:?}");
        assert_eq!(insets[0].1, insets[1].1, "top inset of the expression outline differs from the name cell's: {insets:?}");
        assert_eq!(insets[0].2, insets[1].2, "bottom inset of the expression outline differs from the name cell's: {insets:?}");
    }

    #[test]
    fn params_redesign_used_by_is_plain_text_and_still_opens_readers() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"width","expression":"5 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"double_width","expression":"width * 2"})).unwrap();
        h.frames(4);
        let cell = crate::scenario::rect_of("param:users:width").unwrap();
        assert!(!h.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == cell && (r.fill.a() > 0 || r.stroke.width > 0.0))));
        h.step(&json!({"click":{"handle":"param:users:width"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:reader:width:double_width").is_some());
    }

    /// The Used by list follows a reading parameter, selects every reading feature at once, and
    /// names the uses it cannot select (#20879).
    #[test]
    fn used_by_follows_a_parameter_selects_all_and_names_other_uses() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"w","expression":"10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"depth","expression":"w * 2"})).unwrap();
        let sketch = h.app.run("sketch.create", json!({"plane":"XY","name":"Outline"})).unwrap()["sketch"].as_u64().unwrap();
        h.app.run("sketch.circle.center", json!({"center":[40,0],"radius":2})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["c1"],"type":"radius","value":"w"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let block = h.app.run("solid.box", json!({"length":"w","width":10,"height":5})).unwrap()["feature"].as_u64().unwrap();
        h.app.start("parameters.change");
        h.frames(4);
        let open = |h: &mut crate::scenario::Harness| {
            h.step(&json!({"click":{"handle":"param:users:w"}})).unwrap();
            h.frames(2);
        };
        open(&mut h);
        h.step(&json!({"click":{"handle":"param:readers:w:all"}})).unwrap();
        h.frames(2);
        let selected = h.app.session.selection.clone();
        for id in [sketch, block] {
            assert!(selected.contains(&solidcraft_engine::Sel::Feature { id }), "{selected:?}");
        }
        open(&mut h);
        h.step(&json!({"click":{"handle":"param:reader:w:depth"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().map(|d| d.filter.as_str()), Some("depth"));
        assert_eq!(h.app.session.selection, selected, "a parameter reader filters, it doesn't select");

        // A use the list cannot select is still named: a component's quantity reads `span`.
        h.app.run("parameters.add", json!({"name":"span","expression":"1","unit":"m"})).unwrap();
        h.app.run("component.create", json!({"name":"Cable","virtual":true,"bom_quantity":"2 * span"})).unwrap();
        let users = h.app.session.execute("parameters.users", &json!({"name":"span"})).unwrap();
        assert_eq!(redesign::other_uses(&users), vec!["Cable".to_string()]);
    }

    #[test]
    fn params_redesign_narrow_key_section_scrolls_to_its_last_control_above_the_footer() {
        let mut h = redesign_model();
        h.ctx.data_mut(|d| {
            d.insert_persisted(egui::Id::unique("sc_params_width"), 520.0_f32);
            d.insert_persisted(egui::Id::unique("sc_params_height"), 360.0_f32);
        });
        for index in 0..12 {
            let name = format!("key_{index}");
            h.app.run("parameters.add", json!({"name":name,"expression":"5 mm"})).unwrap();
            h.app.run("parameters.favorite", json!({"name":name,"favorite":true})).unwrap();
        }
        h.app.params.as_mut().unwrap().redesign.compact = Some(Default::default());
        h.frames(6);
        let last = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().rfind(|r| r.favorite).unwrap().name.clone();
        let filter = crate::scenario::rect_of("dialog:Filter").unwrap();
        assert!(filter.width() >= 130.0, "narrow unified search should keep generous input width: {filter:?}");
        let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
        h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":-100_000}));
        h.frames(40);
        assert!(crate::scenario::count_of("dialog:body:scroll_y").unwrap() > 0.0);
        let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
        let reset = crate::scenario::rect_of("params:key:reset").unwrap();
        let footer = crate::scenario::rect_of("dialog:footer").unwrap();
        assert!(viewport.contains_rect(reset), "{viewport:?} should reveal {reset:?}");
        let last_field = crate::scenario::rect_of(&format!("params:key:{last}")).unwrap();
        let last_slider = crate::scenario::rect_of(&format!("params:key:slider:{last}")).unwrap();
        assert!(viewport.contains_rect(last_field) && viewport.contains_rect(last_slider));
        assert!(reset.bottom() < footer.top());
        h.step(&json!({"click":{"handle":"params:key:reset"}})).unwrap();
        assert!(h.app.params.as_ref().unwrap().error.is_none());
    }

    #[test]
    fn params_redesign_promote_and_star_are_one_undo_step() {
        let mut h = redesign_model();
        let all = rows(&mut h.app);
        let row = all.iter().find(|r| r.source == "feature").unwrap();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let mut d = h.app.params.take().unwrap();
        d.redesign.start_name(row, true);
        apply_grid(
            &mut h.app,
            &h.ctx,
            &mut d,
            &[row],
            &row.group,
            ui_kit::GridOutput {
                edits: vec![ui_kit::Edit::Set { row: ui_kit::RowRef::Existing(row.name.clone()), col: NAME, text: "overall_length".into() }],
                ..Default::default()
            },
        );
        assert!(d.error.is_none(), "{:?}", d.error);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(h.app.session.doc.favorites.contains("overall_length"));
        assert!(d.redesign.view == redesign::View::Named);
        assert!(d.redesign.selected.contains("overall_length"));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn params_redesign_taken_and_invalid_name_leave_the_dimension_alone() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"width","expression":"5 mm"})).unwrap();
        let all = rows(&mut h.app);
        let row = all.iter().find(|r| r.source == "feature").unwrap();
        let before = h.app.session.doc.to_json();
        for name in ["width", "1bad", "sin", "d99", ""] {
            assert!(redesign::validate_name(&h.app, &row.name, name, true).is_err(), "{name}");
        }
        assert!(redesign::validate_name(&h.app, &row.name, "overall_width", true).is_ok());
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn params_redesign_name_it_keeps_a_taken_name_inline_then_promotes() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name":"width","expression":"5 mm"})).unwrap();
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        let row = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().find(|r| r.source == "feature").unwrap().clone();
        let band = format!("model:{}", row.group);
        if !h.app.params.as_ref().unwrap().bands[&band] {
            h.step(&json!({"click":{"handle":format!("dialog:table:parameters:group:{band}")}})).unwrap();
        }
        h.frames(3);
        h.step(&json!({"click":{"handle":format!("param:name_it:{}", row.name)}})).unwrap();
        h.frames(3);
        let undo = h.app.session.undo.len();
        h.run(&json!([{"key":"A","cmd":true},{"text":"width"},{"key":"Enter"}])).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(h.app.params.as_ref().unwrap().banner().unwrap().contains("already a parameter"));
        assert!(h.app.params.as_ref().unwrap().redesign.naming.is_some());
        h.run(&json!([{"key":"A","cmd":true},{"text":"overall_width"},{"key":"Enter"}])).unwrap();
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().banner().is_none());
        assert!(h.app.params.as_ref().unwrap().redesign.view == redesign::View::Named);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(crate::scenario::handle_at("param:overall_width").is_some());
    }

    #[test]
    fn params_redesign_star_asks_for_a_name_and_escape_cancels_both() {
        let mut h = redesign_model();
        let row = rows(&mut h.app).into_iter().find(|r| r.source == "feature").unwrap();
        let before = h.app.session.doc.to_json();
        h.app.params.as_mut().unwrap().redesign.start_name(&row, true);
        assert!(!h.app.session.doc.favorites.contains(&row.name));
        h.run(&json!([{"key":"Escape"}])).unwrap();
        assert!(h.app.params.as_ref().unwrap().redesign.naming.is_none());
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn params_redesign_demote_updates_readers_and_unpins_in_one_undo() {
        let mut h = redesign_model();
        let old = rows(&mut h.app).into_iter().find(|r| r.source == "feature").unwrap().name;
        h.app.run("parameters.rename", json!({"name":old,"new_name":"overall_width"})).unwrap();
        h.app.run("parameters.favorite", json!({"name":"overall_width"})).unwrap();
        h.app.run("parameters.add", json!({"name":"double_width","expression":"overall_width * 2"})).unwrap();
        let all = rows(&mut h.app);
        let row = all.iter().find(|r| r.name == "overall_width").unwrap();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let mut d = h.app.params.take().unwrap();
        redesign::demote(&mut h.app, &mut d, row, &all).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(!h.app.session.doc.favorites.contains("overall_width"));
        assert!(!h.app.session.doc.param("double_width").unwrap().expr.contains("overall_width"));
        assert!(d.redesign.view == redesign::View::Dimensions);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn params_redesign_counts_deduplicate_graph_edges_in_one_pass() {
        let graph = json!({"edges":[["height","width"],["height","width"],["Feature:Box1","width"],["d1","wall"]]});
        let counts = redesign::readers(&graph);
        assert_eq!(counts["width"], ["Feature:Box1", "height"]);
        assert_eq!(counts["wall"], ["d1"]);
        assert!(!counts.contains_key("height"));
    }

    #[test]
    fn params_redesign_view_switch_is_remembered_across_openings() {
        let mut h = redesign_model();
        assert!(h.app.params.as_ref().unwrap().redesign.view == redesign::View::Named);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().redesign.view == redesign::View::Dimensions);
        h.app.params = None;
        h.frames(2);
        h.app.start("parameters.change");
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().redesign.view == redesign::View::Dimensions);
        h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
        h.step(&json!({"click":{"handle":"params:view:named"}})).unwrap();
        h.frames(3);
        h.run(&json!([{"click":{"handle":"param:width"}},{"key":"A","cmd":true},{"text":"20 mm"}])).unwrap();
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "20 mm", "switching tables commits a live field as focus leaves it");
    }

    #[test]
    fn params_redesign_key_band_contains_each_named_row_once() {
        let all = [
            Row { name: "width".into(), source: "user".into(), favorite: true, ..Default::default() },
            Row { name: "d1".into(), source: "sketch".into(), group: "Sketch1".into(), ..Default::default() },
            Row { name: "hole_radius".into(), source: "sketch".into(), group: "Sketch1".into(), ..Default::default() },
        ];
        let visible: Vec<_> = all.iter().collect();
        let shown = sections(&visible, ui_kit::Sort::Listed);
        assert_eq!(shown.favorites.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["width"]);
        assert_eq!(shown.users.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["hole_radius"]);
        assert_eq!(shown.groups[0].1.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["d1"]);
    }

    #[test]
    fn params_redesign_measures_comes_from_the_constraint_and_entity() {
        use solidcraft_engine::sketch::{ConstraintKind, Sketch};
        crate::i18n::install();
        let mut sketch = Sketch::default();
        sketch.add_circle(cad_values::Vec2::new(0.0, 0.0), 2.0, None, Some("Circle2")).unwrap();
        assert_eq!(redesign::measure(&sketch, &ConstraintKind::Radius { c: 0, value: 2.0 }), "Radius, Circle2");
        assert!(redesign::measure(&sketch, &ConstraintKind::Radius { c: usize::MAX, value: 2.0 }).starts_with("Radius"));
    }

    #[test]
    fn params_redesign_selection_follows_and_opens_its_group() {
        let mut h = redesign_model();
        h.app.run("solid.box", json!({"length":5,"width":6,"height":7})).unwrap();
        let doc = Arc::make_mut(&mut h.app.session.doc);
        let parent = doc.add_component(Some("Frame"), 0).unwrap();
        let child = doc.add_component(Some("Lid"), parent).unwrap();
        doc.features.last_mut().unwrap().component = child;
        let all = rows(&mut h.app);
        let visible: Vec<_> = all.iter().collect();
        let mut sections = sections(&visible, ui_kit::Sort::Listed);
        let feature = h.app.session.doc.features.last().unwrap();
        let (id, name) = (feature.id, feature.name.clone());
        h.app.run("select.set", json!({"items":[{"type":"feature","id":id}]})).unwrap();
        let mut d = h.app.params.take().unwrap();
        d.bands.insert(format!("component:{parent}"), false);
        d.bands.insert(format!("component:{child}"), false);
        redesign::follow_selection(&h.app, &mut d, &mut sections);
        assert_eq!(sections.groups[0].0, name);
        assert!(d.bands[&format!("model:{name}")]);
        assert!(d.bands[&format!("component:{parent}")] && d.bands[&format!("component:{child}")], "selection opens its component ancestors");
        h.app.run("select.clear", json!({})).unwrap();
        redesign::follow_selection(&h.app, &mut d, &mut sections);
        assert!(d.bands[&format!("model:{name}")], "clearing selection keeps the group's open state");
    }

    #[test]
    fn params_redesign_narrow_columns_preserve_edit_semantics() {
        let mut d = ParamsDialog::new();
        d.redesign.narrow = true;
        let order = redesign::column_order(&d);
        assert_eq!(order, [STAR, NAME, EXPRESSION, VALUE, ACTIONS]);
        let out = redesign::project_output(ui_kit::GridOutput { editing: Some(("width".into(), 2, "30".into())), ..Default::default() }, order);
        assert_eq!(out.editing.unwrap().1, EXPRESSION);
    }

    #[test]
    fn active_form_refuses_parameters_without_queuing_a_hidden_dialog() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"box"})).unwrap();
        h.app.start("parameters.change");
        assert!(h.app.params.is_none());
        let (message, _, error) = h.app.status.as_ref().unwrap();
        assert!(*error);
        assert_eq!(message, tr!(h.app, "forms.context.finish_before_parameters"));
        h.app.run("form.prototype.close", json!({})).unwrap();
        assert!(h.app.params.is_none());
        h.app.start("parameters.change");
        assert!(h.app.params.is_some());
    }

    #[test]
    fn numeric_field_waits_for_unit_completion() {
        let ctx = crate::fonts::test_context();
        install_expressions(&ctx);
        let mut value = String::new();
        let mut id = egui::Id::NULL;
        let mut draw = |time, text: &str| {
            let events = if text.is_empty() { vec![] } else { vec![egui::Event::Text(text.into())] };
            let mut ready = true;
            let output = ui_kit::test_support::raw_frame(&ctx, egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                id = ui_kit::checked_field(ui, &mut value, "", false).1.id;
                ready = ui_kit::numeric_preview_ready(ui.ctx());
            });
            ctx.memory_mut(|m| m.request_focus(id));
            (value.clone(), ready, output)
        };
        draw(0.0, "");
        assert_eq!(draw(0.01, "2").0, "2", "a complete number updates immediately");
        let (text, ready, output) = draw(0.02, "m");
        assert_eq!(text, "2m", "completion and caret handling retain the draft");
        assert!(!ready, "m may still become mm or mil; do not preview two metres");
        assert!(ui_kit::test_support::text_shapes(&output).any(|s| s.galley.text() == "2m"), "the draft remains visible");
        let (text, ready, _) = draw(0.03, "m");
        assert_eq!(text, "2mm");
        assert!(ready, "a completed unit updates immediately");
    }

    #[test]
    fn numeric_unit_prefixes_follow_the_expression_languages_units() {
        let host: &dyn ui_kit::Expressions = &DocExpressions;
        for unit in ["m", "mi", "i", "in", "r", "µ", "μ"] {
            assert!(host.unit_is_prefix(unit), "{unit}");
        }
        for unit in ["", "mm", "cm", "rad", "inch", "R"] {
            assert!(!host.unit_is_prefix(unit), "{unit}");
        }
    }

    #[test]
    fn parameter_names_show_one_tooltip_and_only_repeat_clipped_names() {
        fn text_in(shape: &egui::Shape, within: egui::Rect, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) if within.contains(text.pos) => texts.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        text_in(shape, within, texts);
                    }
                }
                _ => {}
            }
        }

        let long = "Driver_MountHole_pitch_diameter_".repeat(2);
        for name in ["rip_length", long.as_str()] {
            for favorite in [false, true] {
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                h.app.run("parameters.add", json!({"name":name,"expression":"140 mm"})).unwrap();
                h.app.run("parameters.favorite", json!({"name":name,"favorite":favorite})).unwrap();
                h.step(&json!({"start":"parameters.change"})).unwrap();
                h.frames(6);
                let at = crate::scenario::handle_at(&format!("param:name:{name}")).unwrap();
                h.step(&json!({"move":[at.x,at.y]})).unwrap();
                h.frames(90);
                let tooltips: Vec<_> = h.ctx.memory(|m| {
                    m.areas()
                        .visible_layer_ids()
                        .into_iter()
                        .filter(|layer| layer.order == egui::Order::Tooltip)
                        .filter_map(|layer| m.area_rect(layer.id))
                        .collect()
                });
                assert_eq!(tooltips.len(), 1, "one name must not stack tooltips: {name}, favorite={favorite}");
                let mut texts = Vec::new();
                for shape in &h.shapes {
                    text_in(&shape.shape, tooltips[0], &mut texts);
                }
                let hint = solidcraft_ui_text::tr_label("Double-click to rename");
                let expected = if name == "rip_length" { hint.to_owned() } else { format!("{name}\n{hint}") };
                // The flattened paint stream includes table labels behind the tooltip (Used by).
                // The tooltip paints last; its own text must still be exactly this one message.
                assert_eq!(texts.last(), Some(&expected), "only a clipped name needs repeating");
                assert_eq!(texts.iter().filter(|text| **text == expected).count(), 1);
                h.step(&json!({"click":{"handle":format!("param:name:{name}")},"double":true})).unwrap();
                assert!(h.app.params.as_ref().unwrap().renaming.is_some(), "the name still renames by double-click");
            }
        }
    }

    /// #26577: resting on a name shows the parameter's comment above the rename hint.
    #[test]
    fn a_parameter_name_tooltip_shows_the_comment() {
        fn text_in(shape: &egui::Shape, within: egui::Rect, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) if within.contains(text.pos) => texts.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| text_in(shape, within, texts)),
                _ => {}
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"rip","expression":"140 mm","comment":"Height of the rip"})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(6);
        let at = crate::scenario::handle_at("param:name:rip").unwrap();
        h.step(&json!({"move":[at.x,at.y]})).unwrap();
        h.frames(90);
        let tooltips: Vec<_> = h.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|layer| layer.order == egui::Order::Tooltip)
                .filter_map(|layer| m.area_rect(layer.id))
                .collect()
        });
        assert_eq!(tooltips.len(), 1);
        let mut texts = Vec::new();
        for shape in &h.shapes {
            text_in(&shape.shape, tooltips[0], &mut texts);
        }
        let hint = solidcraft_ui_text::tr_label("Double-click to rename");
        assert_eq!(texts.last(), Some(&format!("Height of the rip\n{hint}")));
    }

    /// #26709: the compact header's icon-only Import/Export button shows exactly one tooltip.
    #[test]
    fn narrow_header_import_and_export_show_one_tooltip() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":700,"height":800}));
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(6);
        let rect = crate::scenario::rect_of("params:io:menu").unwrap();
        assert!(rect.width() < 48.0, "params:io:menu is icon-compact at 700 px: {rect:?}");
        h.step(&json!({"move":[rect.center().x,rect.center().y]})).unwrap();
        h.frames(90);
        let tooltips = h.ctx.memory(|m| m.areas().visible_layer_ids().into_iter().filter(|l| l.order == egui::Order::Tooltip).count());
        assert_eq!(tooltips, 1, "params:io:menu");
    }

    /// #26760: the narrow table has no Comment column; the new parameter still takes one.
    #[test]
    fn the_narrow_add_row_takes_a_comment() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":520,"height":900}));
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(6);
        assert!(h.app.params.as_ref().unwrap().redesign.narrow);
        let d = h.app.params.as_mut().unwrap();
        d.adding = true;
        d.focus_new = true;
        d.new_name = "lip".into();
        d.new_expr = "2 mm".into();
        h.frames(6);
        h.step(&json!({"click":{"handle":"param:new:comment"}})).unwrap();
        h.step(&json!({"text":"Height of the lip"})).unwrap();
        h.frames(2);
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        let p = h.app.session.doc.param("lip").expect("added");
        assert_eq!(p.comment, "Height of the lip");
    }

    /// #25751: hovering a parameter value cell (with or without a unit, and in the new-parameter
    /// row) must show one tooltip box containing the formatted value, never stacked duplicate boxes.
    #[test]
    fn parameter_values_show_one_tooltip_without_duplicating_the_value() {
        fn text_in(shape: &egui::Shape, within: egui::Rect, texts: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) if within.contains(text.pos) => texts.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        text_in(shape, within, texts);
                    }
                }
                _ => {}
            }
        }

        for (name, expression, unit, expected) in [("with_unit", "140 mm", Some("mm"), "140.0000 mm"), ("unitless", "5", Some(""), "5.0000")] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let mut params = json!({"name": name, "expression": expression});
            if let Some(u) = unit {
                params["unit"] = json!(u);
            }
            h.app.run("parameters.add", params).unwrap();
            h.step(&json!({"start":"parameters.change"})).unwrap();
            h.frames(6);
            let at = crate::scenario::handle_at(&format!("dialog:report:value:{name}")).unwrap();
            h.step(&json!({"move":[at.x,at.y]})).unwrap();
            h.frames(90);
            let tooltips: Vec<_> = h.ctx.memory(|m| {
                m.areas()
                    .visible_layer_ids()
                    .into_iter()
                    .filter(|layer| layer.order == egui::Order::Tooltip)
                    .filter_map(|layer| m.area_rect(layer.id))
                    .collect()
            });
            assert_eq!(tooltips.len(), 1, "value cell must not stack tooltips for {name}");
            let mut texts = Vec::new();
            for shape in &h.shapes {
                text_in(&shape.shape, tooltips[0], &mut texts);
            }
            assert_eq!(texts.last().map(String::as_str), Some(expected), "tooltip for {name}: {texts:?}");
            assert_ne!(texts.iter().rev().nth(1).map(String::as_str), Some(expected), "tooltip text must not repeat for {name}: {texts:?}");
        }

        // New-parameter preview value cell also shows a single tooltip box.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(6);
        let d = h.app.params.as_mut().unwrap();
        d.adding = true;
        d.new_name = "fresh".into();
        d.new_expr = "25".into();
        h.frames(6);
        let at = crate::scenario::handle_at("dialog:report:new_value").unwrap();
        h.step(&json!({"move":[at.x,at.y]})).unwrap();
        h.frames(90);
        let tooltips: Vec<_> = h.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|layer| layer.order == egui::Order::Tooltip)
                .filter_map(|layer| m.area_rect(layer.id))
                .collect()
        });
        assert_eq!(tooltips.len(), 1, "new-parameter value cell must not stack tooltips");
    }

    fn escape_dialog() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"width","expression":"10 mm","comment":"Saved comment"})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        h
    }

    fn escape_state(h: &crate::scenario::Harness) -> Value {
        let history = |steps: &[solidcraft_engine::Snapshot]| {
            steps
                .iter()
                .map(|s| json!({"label":s.label,"document":s.doc.to_json(),"sketch":s.active_sketch,"moves":s.pending_moves}))
                .collect::<Vec<_>>()
        };
        json!({
            "document":h.app.session.doc.to_json(), "revision":h.app.session.revision,
            "undo":history(&h.app.session.undo), "redo":history(&h.app.session.redo),
            "dirty":h.app.session.is_dirty(), "selection":h.app.session.selection
        })
    }

    fn escape_type(h: &mut crate::scenario::Harness, handle: &str, text: &str) {
        h.run(&json!([
            {"click":{"handle":handle}}, {"key":"A","cmd":true}, {"text":text}
        ]))
        .unwrap();
    }

    fn escape_key(h: &mut crate::scenario::Harness, pressed: bool) {
        h.app.synthetic.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.frame();
    }

    fn escape_closed(h: &mut crate::scenario::Harness, before: &Value, saved_expression: &str) {
        escape_key(h, true);
        assert!(h.app.params.is_none(), "the first Escape press closes Parameters");
        assert_eq!(&escape_state(h), before, "cancelling does not change the document, history or selection");
        assert!(
            !h.app.preview.active && !h.app.preview.busy && h.app.preview.replaced.is_empty(),
            "the parameter preview is cleared in the same frame"
        );
        escape_key(h, false);
        h.step(&json!({"start":"parameters.change"})).unwrap();
        let d = h.app.params.as_ref().unwrap();
        assert!(d.editing.is_empty() && d.comments.is_empty() && d.renaming.is_none() && d.preview.is_none());
        assert!(d.new_name.is_empty() && d.new_comment.is_empty() && !d.adding);
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, saved_expression);
    }

    #[test]
    fn escape_closes_parameters_without_clearing_selection_or_history() {
        let mut h = escape_dialog();
        h.app.run("parameters.change", json!({"name":"width","expression":"12 mm"})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Plane { name: "XY".into(), feature: None }];
        h.step(&json!({"click":{"handle":"params:title"}})).unwrap();
        assert!(!h.app.session.undo.is_empty() && !h.app.session.redo.is_empty());
        let before = escape_state(&h);
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_valid_parameter_expression_and_preview() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        escape_type(&mut h, "param:width", "20 mm");
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().preview.as_ref().map(|(_, e)| e.as_str()), Some("20 mm"));
        assert!(h.app.preview.active || h.app.preview.busy);
        assert_eq!(escape_state(&h), before, "typing only previews the edit");
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_invalid_parameter_expression() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        escape_type(&mut h, "param:width", "missing + 1 mm");
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("width").map(String::as_str), Some("missing + 1 mm"));
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_parameter_rename() {
        let mut h = escape_dialog();
        h.frames(30);
        let before = escape_state(&h);
        h.run(&json!([
            {"click":{"handle":"param:name:width"},"double":true}, {"key":"A","cmd":true}, {"text":"renamed_width"}
        ]))
        .unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().renaming.as_ref().map(|(_, n)| n.as_str()), Some("renamed_width"));
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_parameter_comment() {
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        let before = escape_state(&h);
        h.run(&json!([
            {"widget":"Saved comment"}, {"key":"A","cmd":true}, {"text":"Pending comment"}
        ]))
        .unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().comments.get("width").map(String::as_str), Some("Pending comment"));
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_valid_new_parameter_from_name() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        escape_type(&mut h, "param:new:expression", "25 mm");
        escape_type(&mut h, "param:new:name", "height");
        assert_eq!(h.app.params.as_ref().unwrap().new_name, "height");
        assert_eq!(crate::scenario::count_of("param:new:valid"), Some(1.0));
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_valid_new_parameter_from_expression() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        escape_type(&mut h, "param:new:expression", "missing + 1 mm");
        escape_type(&mut h, "param:new:name", "height");
        escape_type(&mut h, "param:new:expression", "25 mm");
        assert_eq!(h.app.params.as_ref().unwrap().new_expr, "25 mm");
        assert_eq!(crate::scenario::count_of("param:new:valid"), Some(1.0));
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_discards_new_parameter_from_comment() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        escape_type(&mut h, "param:new:expression", "missing + 1 mm");
        escape_type(&mut h, "param:new:name", "height");
        escape_type(&mut h, "param:new:comment", "Pending new comment");
        assert_eq!(h.app.params.as_ref().unwrap().new_comment, "Pending new comment");
        escape_closed(&mut h, &before, "10 mm");
    }

    /// #3399, #15377: Escape drops what is being typed and puts back an edit already applied, in
    /// one undo step.
    #[test]
    fn escape_drops_the_typed_value_and_puts_back_a_previously_committed_parameter_edit() {
        let mut h = escape_dialog();
        escape_type(&mut h, "param:width", "20 mm");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "20 mm");
        let undo = h.app.session.undo.len();
        escape_type(&mut h, "param:width", "30 mm");
        escape_key(&mut h, true);
        assert!(h.app.params.is_none(), "the first Escape press closes Parameters");
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm", "30 mm is never applied and 20 mm goes back");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one step puts the edit back");
        escape_key(&mut h, false);
    }

    #[test]
    fn escape_dismisses_parameter_completion_before_closing_window() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        escape_type(&mut h, "param:width", "wi");
        assert!(!suggestions(&h.ctx, "wi").is_empty());
        let editor = h.ctx.memory(|m| m.focused()).unwrap();
        escape_key(&mut h, true);
        assert!(h.app.params.is_some(), "the completion popup owns the first Escape");
        assert!(h.ctx.memory(|m| m.has_focus(editor)));
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("width").map(String::as_str), Some("wi"));
        assert_eq!(escape_state(&h), before);
        escape_key(&mut h, false);
        escape_closed(&mut h, &before, "10 mm");
    }

    #[test]
    fn escape_shortcut_capture_has_priority_over_parameters() {
        let mut h = escape_dialog();
        let before = escape_state(&h);
        h.call("ui.prefs", json!({"open":"Keyboard Shortcuts"}));
        escape_type(&mut h, "keymap:filter", "solid.extrude");
        h.step(&json!({"click":{"handle":"keymap:capture:solid.extrude"}})).unwrap();
        assert!(crate::keymap::capturing(&h.app));
        escape_key(&mut h, true);
        assert!(!crate::keymap::capturing(&h.app));
        assert!(h.app.prefs_window.shell.open && h.app.params.is_some(), "Escape cancels only shortcut capture");
        assert_eq!(escape_state(&h), before);
    }

    /// #9279: a box driven by `w` and `h`, the Parameters dialog open with live updates off.
    fn held_dialog() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.parameters_apply_live = false;
        h.app.run("parameters.add", json!({"name":"w","expression":"10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"h","expression":"20 mm"})).unwrap();
        h.app.run("solid.box", json!({"length":"w","width":"w","height":"h"})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        h
    }

    fn expression(h: &crate::scenario::Harness, name: &str) -> String {
        h.app.session.doc.param(name).map(|p| p.expr.clone()).unwrap_or_default()
    }

    /// Type into a parameter's expression and leave the field, as the user moves on.
    fn hold(h: &mut crate::scenario::Harness, name: &str, text: &str) {
        escape_type(h, &format!("param:{name}"), text);
        h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
    }

    #[test]
    fn held_edits_wait_for_apply_and_go_in_together_as_one_undo_step() {
        let mut h = held_dialog();
        let (revision, undo) = (h.app.session.revision, h.app.session.undo.len());
        hold(&mut h, "w", "30 mm");
        hold(&mut h, "h", "w * 2");
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("10 mm", "20 mm"), "leaving a field changes nothing yet");
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), (revision, undo), "no rebuild and no undo step while held");
        let d = h.app.params.as_ref().unwrap();
        assert!(d.preview.is_none() && d.error.is_none());
        assert_eq!(d.editing.len(), 2);
        h.step(&json!({"click":{"handle":"dialog:Apply"}})).unwrap();
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("30 mm", "w * 2"));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for both");
        let d = h.app.params.as_ref().expect("Apply keeps the dialog open");
        assert!(d.editing.is_empty() && d.error.is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("10 mm", "20 mm"), "one undo takes both back");
    }

    /// #15377: the box of `held_dialog`, the dialog open with live updates on (the default).
    fn live_dialog() -> crate::scenario::Harness {
        let mut h = held_dialog();
        h.app.preferences.parameters_apply_live = true;
        h.frames(2);
        h
    }

    fn reopen(h: &mut crate::scenario::Harness) {
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(2);
    }

    #[test]
    fn live_edits_are_put_back_by_cancel_or_escape_in_one_undo_step_and_kept_by_ok_or_the_close_button() {
        let mut h = live_dialog();
        let undo = h.app.session.undo.len();
        hold(&mut h, "w", "30 mm");
        hold(&mut h, "h", "w * 2");
        hold(&mut h, "w", "35 mm");
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("35 mm", "w * 2"), "live edits apply as each field is left");
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert!(h.app.params.is_none(), "Cancel closes the dialog");
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("10 mm", "20 mm"), "Cancel puts back what the dialog opened with");
        assert_eq!(h.app.session.undo.len(), undo + 4, "three live edits, then one step that puts both parameters back");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("35 mm", "w * 2"), "one undo brings the edits back");
        h.app.run("edit.redo", json!({})).unwrap();

        reopen(&mut h);
        hold(&mut h, "w", "30 mm");
        escape_key(&mut h, true);
        escape_key(&mut h, false);
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "10 mm", "Escape puts live edits back");

        reopen(&mut h);
        escape_type(&mut h, "param:w", "30 mm");
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "10 mm", "an edit applied by the Cancel click that leaves its field goes back too");

        reopen(&mut h);
        hold(&mut h, "w", "30 mm");
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "30 mm", "OK keeps live edits");

        reopen(&mut h);
        hold(&mut h, "w", "40 mm");
        h.step(&json!({"click":{"handle":"params:close"}})).unwrap();
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "40 mm", "the close button only closes, keeping live edits");
    }

    /// Parameters' ribbon button clicked again closes the window as its close button does: a
    /// held edit goes, what was applied live stays (nothing is put back as by Cancel).
    #[test]
    fn its_ribbon_button_clicked_again_closes_parameters_as_the_close_button_does() {
        let mut h = held_dialog();
        assert!(crate::toolbar::shows_pressed(&h.app, "parameters.change"), "lit while open");
        hold(&mut h, "w", "30 mm");
        h.step(&json!({"click":{"handle":"button:parameters.change"}})).unwrap();
        h.frames(2);
        assert!(h.app.params.is_none(), "the second click closes the window");
        assert!(!crate::toolbar::shows_pressed(&h.app, "parameters.change"));
        assert_eq!(expression(&h, "w"), "10 mm", "the held edit is dropped");

        let mut h = live_dialog();
        let undo = h.app.session.undo.len();
        hold(&mut h, "w", "40 mm");
        h.step(&json!({"click":{"handle":"button:parameters.change"}})).unwrap();
        h.frames(2);
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "40 mm", "the live edit stays");
        assert_eq!(h.app.session.undo.len(), undo + 1, "nothing is put back");
    }

    #[test]
    fn cancel_leaves_a_parameter_changed_elsewhere() {
        let mut h = live_dialog();
        hold(&mut h, "w", "30 mm");
        hold(&mut h, "h", "25 mm");
        h.frames(1);
        // An agent changes `w` while the dialog is open: Cancel must not undo that.
        h.app.run("parameters.change", json!({"name":"w","expression":"40 mm"})).unwrap();
        h.frames(1);
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert_eq!((expression(&h, "w").as_str(), expression(&h, "h").as_str()), ("40 mm", "20 mm"), "only the dialog's own edit goes back");
    }

    /// An agent can change a parameter between the frame that applies a live edit and the next
    /// one that lists the rows: Escape and Cancel leave the agent's expression (#15377 review).
    #[test]
    fn cancel_and_escape_leave_a_change_made_before_the_rows_are_listed_again() {
        for escape in [true, false] {
            let mut h = live_dialog();
            escape_type(&mut h, "param:w", "30 mm");
            // Enter applies the edit in this one frame; nothing lists the rows after it.
            h.app.synthetic.push(egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
            h.frame();
            assert_eq!(expression(&h, "w"), "30 mm", "Enter applied the edit live");
            h.app.run("parameters.change", json!({"name":"w","expression":"40 mm"})).unwrap();
            if escape {
                escape_key(&mut h, true);
                escape_key(&mut h, false);
            } else {
                h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
            }
            assert!(h.app.params.is_none(), "escape {escape}: the dialog closes");
            assert_eq!(expression(&h, "w"), "40 mm", "escape {escape}: the agent's change stays");
        }
    }

    /// A refused put-back keeps the dialog open with its error, and the next Cancel tries again
    /// (#15377 review).
    #[test]
    fn a_refused_put_back_is_tried_again_by_the_next_cancel() {
        let mut h = live_dialog();
        h.app.run("parameters.add", json!({"name":"k","expression":"5 mm"})).unwrap();
        h.app.run("parameters.change", json!({"name":"w","expression":"k * 2"})).unwrap();
        h.frames(2);
        hold(&mut h, "w", "30 mm");
        assert_eq!(expression(&h, "w"), "30 mm");
        // Without `k`, `k * 2` can't go back.
        h.app.run("parameters.delete", json!({"name":"k"})).unwrap();
        h.frames(1);
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert!(h.app.params.as_ref().is_some_and(|d| d.error.is_some()), "the refused put-back keeps the dialog open with its error");
        assert_eq!(expression(&h, "w"), "30 mm");
        h.app.run("parameters.add", json!({"name":"k","expression":"5 mm"})).unwrap();
        h.frames(1);
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert!(h.app.params.is_none(), "the second Cancel puts it back and closes");
        assert_eq!(expression(&h, "w"), "k * 2");
    }

    #[test]
    fn held_edits_go_in_with_ok_and_are_dropped_by_cancel_or_escape() {
        let mut h = held_dialog();
        let before = escape_state(&h);
        hold(&mut h, "w", "30 mm");
        h.step(&json!({"click":{"handle":"dialog:Cancel"}})).unwrap();
        assert!(h.app.params.is_none());
        assert_eq!(escape_state(&h), before, "Cancel drops held edits");
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(2);
        hold(&mut h, "w", "30 mm");
        escape_key(&mut h, true);
        assert!(h.app.params.is_none());
        assert_eq!(escape_state(&h), before, "Escape drops held edits");
        escape_key(&mut h, false);
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(2);
        hold(&mut h, "w", "30 mm");
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        assert!(h.app.params.is_none());
        assert_eq!(expression(&h, "w"), "30 mm", "OK applies held edits");
    }

    #[test]
    fn a_refused_held_edit_keeps_the_dialog_open_with_its_error() {
        let mut h = held_dialog();
        hold(&mut h, "w", "30 mm");
        hold(&mut h, "h", "nonexistent * 2");
        assert!(h.app.params.as_ref().unwrap().error.is_some(), "a held edit is checked when its field is left");
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        let d = h.app.params.as_ref().expect("OK keeps the dialog open when the edits are refused");
        assert!(d.error.is_some());
        assert_eq!(d.editing.len(), 2, "the held edits are kept to correct");
        assert_eq!(expression(&h, "w"), "10 mm", "all or nothing");
    }

    /// Invoke the dialog's OK button through AccessKit while keeping keyboard focus inside the
    /// active cell editor (matching #25551).
    fn invoke_ok_a11y(h: &mut crate::scenario::Harness) {
        let tree = h.output.accesskit_update.as_ref().expect("accessibility tree");
        let ok_id = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some("OK"))
            .map(|(id, _)| *id)
            .expect("OK button in accessibility tree");
        h.app.synthetic.push(egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: ok_id,
            data: None,
        }));
        h.frame();
    }

    /// #25551: pressing OK in live mode while an Expression, Comment, or Name editor still has
    /// focus commits the typed value before closing, or keeps the dialog open with its error when
    /// the typed value is invalid.
    #[test]
    fn ok_commits_uncommitted_focused_edits_or_stays_open_with_error() {
        // 1. Valid uncommitted Expression edit committed when OK is invoked without blurring.
        let mut h = live_dialog();
        escape_type(&mut h, "param:w", "30 mm");
        assert_eq!(expression(&h, "w"), "10 mm", "still uncommitted while focused");
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_none(), "valid uncommitted edit commits and closes");
        assert_eq!(expression(&h, "w"), "30 mm", "typed value was applied, not discarded");

        // 2. Invalid uncommitted Expression edit keeps the dialog open with its error (both a11y
        // invoke and mouse click), and correcting it then pressing OK commits and closes.
        reopen(&mut h);
        escape_type(&mut h, "param:w", "nonexistent * 2");
        invoke_ok_a11y(&mut h);
        let d = h.app.params.as_ref().expect("invalid focused edit must keep dialog open");
        assert!(d.error.is_some(), "error banner shown for invalid focused edit");
        assert_eq!(expression(&h, "w"), "30 mm", "document unchanged on refusal");

        // Mouse click on OK while the invalid edit is active also keeps the dialog open.
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        let d = h.app.params.as_ref().expect("mouse OK on invalid edit must keep dialog open");
        assert!(d.error.is_some());
        assert_eq!(expression(&h, "w"), "30 mm");

        // Correcting the Expression and invoking OK commits it and closes.
        escape_type(&mut h, "param:w", "35 mm");
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_none(), "corrected edit commits and closes");
        assert_eq!(expression(&h, "w"), "35 mm");

        // 3. Uncommitted Comment edit committed when OK is invoked without blurring.
        reopen(&mut h);
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        h.run(&json!([
            {"click":{"handle":"param:comment:w"}}, {"key":"A","cmd":true}, {"text":"main width"}
        ]))
        .unwrap();
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_none());
        assert_eq!(h.app.session.doc.param("w").unwrap().comment, "main width");

        // 4. Uncommitted Name edit committed on OK, or refused on empty / duplicate name.
        reopen(&mut h);
        h.frames(30);
        h.run(&json!([
            {"click":{"handle":"param:name:w"},"double":true}, {"key":"A","cmd":true}, {"key":"Backspace"}
        ]))
        .unwrap();
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.as_ref().is_some_and(|d| d.error.is_some()), "empty rename keeps dialog open with error");
        assert!(h.app.session.doc.param("w").is_some(), "original parameter kept when rename is empty");
        h.run(&json!([
            {"key":"A","cmd":true}, {"text":"h"}
        ]))
        .unwrap();
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.as_ref().is_some_and(|d| d.error.is_some()), "duplicate rename keeps dialog open with error");
        h.run(&json!([
            {"key":"A","cmd":true}, {"text":"width_ok"}
        ]))
        .unwrap();
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_none(), "valid rename commits and closes");
        assert!(h.app.session.doc.param("width_ok").is_some() && h.app.session.doc.param("w").is_none());

        // Nonempty unchanged Name edit is a valid no-op on OK.
        reopen(&mut h);
        h.frames(30);
        h.run(&json!([{"click":{"handle":"param:name:width_ok"},"double":true}])).unwrap();
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_none(), "unchanged rename closes cleanly");
        assert!(h.app.session.doc.param("width_ok").is_some());

        // 5. Deferred off-thread expression edits on OK wait until settled: a refusal keeps the
        // dialog open with its error and restores the draft, while a valid edit closes on finish.
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        reopen(&mut h);
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        escape_type(&mut h, "param:width_ok", "missing_var * 2");
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_some(), "dialog stays open while deferred change is computing");
        assert!(h.app.computing_since().is_some(), "deferred change is in flight");
        drop(release);
        for _ in 0..80 {
            h.frame();
            if h.app.computing_since().is_none() && h.app.deferred_queue.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.frame();
        let d = h.app.params.as_ref().expect("deferred refusal must keep dialog open");
        assert!(d.error.is_some(), "deferred refusal surfaces in dialog banner");
        assert_eq!(d.editing.get("width_ok").map(String::as_str), Some("missing_var * 2"), "refused draft kept for editing");
        assert_eq!(expression(&h, "width_ok"), "35 mm", "document unchanged on deferred refusal");

        // Correcting to a valid deferred edit closes once the off-thread rebuild completes.
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        escape_type(&mut h, "param:width_ok", "42 mm");
        invoke_ok_a11y(&mut h);
        assert!(h.app.params.is_some(), "dialog waits for valid deferred change to finish");
        drop(release);
        for _ in 0..80 {
            h.frame();
            if h.app.computing_since().is_none() && h.app.deferred_queue.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.frame();
        assert!(h.app.params.is_none(), "dialog closes once valid deferred change completes");
        assert_eq!(expression(&h, "width_ok"), "42 mm");
    }

    #[test]
    fn the_apply_live_choice_is_remembered_and_turning_it_on_applies_what_waits() {
        crate::i18n::install();
        assert!(crate::prefs::Prefs::default().parameters_apply_live, "live updates stay the default");
        // The footer check box's tooltip says when edits apply, whichever way it is set.
        assert_eq!(hint(true), tr!("manage.parameters_hint"));
        assert_ne!(hint(false), hint(true));
        assert!(hint(false).contains("Apply") && !hint(false).contains("leaving"), "{}", hint(false));
        let mut h = held_dialog();
        hold(&mut h, "w", "30 mm");
        h.step(&json!({"click":{"handle":"params:apply_live"}})).unwrap();
        assert!(h.app.preferences.parameters_apply_live);
        assert_eq!(expression(&h, "w"), "30 mm");
        assert!(h.app.params.as_ref().unwrap().editing.is_empty());
        h.step(&json!({"click":{"handle":"params:apply_live"}})).unwrap();
        assert!(!h.app.preferences.parameters_apply_live);
        let saved = h.app.prefs();
        let mut other = crate::scenario::Harness::new();
        other.app.load_prefs(&saved);
        assert!(!other.app.preferences.parameters_apply_live, "the choice persists with the preferences");
    }

    /// #20648: the Parameters window's own option turns the grouping on and off, and the choice is kept
    /// with the stored preferences; there is no Preferences page row for it.
    #[test]
    fn the_windows_option_toggles_the_grouping_and_is_remembered() {
        crate::i18n::install();
        assert!(!crate::prefs::Prefs::default().params_group_by_component, "grouping stays off by default");
        let mut h = held_dialog();
        h.frames(3);
        h.step(&json!({"click":{"handle":"params:header:actions"}})).unwrap();
        h.step(&json!({"click":{"handle":"params:group_by_component"}})).unwrap();
        assert!(h.app.preferences.params_group_by_component, "the option turns the grouping on");
        let saved = h.app.prefs();
        let mut other = crate::scenario::Harness::new();
        other.app.load_prefs(&saved);
        assert!(other.app.preferences.params_group_by_component, "the choice persists with the preferences");
        // A new harness clears the published handles: draw the first window again before clicking.
        h.frames(2);
        h.step(&json!({"click":{"handle":"params:group_by_component"}})).unwrap();
        assert!(!h.app.preferences.params_group_by_component, "and off again");
    }

    #[test]
    fn words_and_suggestions() {
        assert_eq!(word_before("2 * wid", 7), (4, "wid".to_string()));
        assert_eq!(word_before("width + 1", 5), (0, "width".to_string()));
        assert_eq!(word_before("1 + ", 4), (4, String::new()));
        assert_eq!(word_before("ü", 9), (0, "ü".to_string()));
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let _ = app.run("parameters.add", json!({"name": "width", "expression": "40 mm"}));
        let _ = app.run("parameters.add", json!({"name": "radius", "expression": "10 mm"}));
        let _ = app.run("parameters.add", json!({"name": "rounding", "expression": "3 mm"}));
        publish(&mut app, &ctx);
        let s = suggestions(&ctx, "wi");
        assert_eq!(s.first().map(|x| x.text.as_str()), Some("width"));
        // A name that extends a unit is still offered at the unit's own prefix (#3663); the
        // prefix itself is a complete token, so the caller knows Enter should submit it.
        assert!(suggestions(&ctx, "rad").iter().any(|x| x.text == "radius"));
        assert!(!suggestions(&ctx, "rad").iter().any(|x| x.text == "rad"));
        // A typed unit is not extended by other units: `in` offers no `inch` (a popup there sat
        // over dialog buttons); a prefix that is not itself a unit still does. A complete token
        // is extended only by names that start with it: `in` does not list `rounding` (a fillet
        // dialog opening on `2 in` showed it over the OK button), while `und` still does (#2757).
        assert!(suggestions(&ctx, "in").is_empty() && suggestions(&ctx, "mm").is_empty());
        assert!(suggestions(&ctx, "und").iter().any(|x| x.text == "rounding"));
        assert!(unit_token(&ctx, "in") && unit_token(&ctx, "rad") && !unit_token(&ctx, "radius") && !unit_token(&ctx, "i"));
        let m: Vec<String> = suggestions(&ctx, "m").into_iter().map(|x| x.kind).collect();
        assert!(!m.is_empty() && m.iter().all(|k| k == "function"), "{m:?}");
        assert!(suggestions(&ctx, "i").iter().any(|x| x.text == "inch"));
        assert!(exact_token(&ctx, "rad") && exact_token(&ctx, "width") && !exact_token(&ctx, "radi") && !exact_token(&ctx, "wi"));
        assert!(suggestions(&ctx, "ata").iter().any(|x| x.text == "atan2("));
        assert!(suggestions(&ctx, "1").is_empty());
        // The dialog's rows come from the engine.
        let r = rows(&mut app);
        assert!(r.iter().any(|x| x.name == "width" && x.source == "user"));
        assert!(check(&mut app, "width / 2", "mm").is_ok());
        assert!(check(&mut app, "width + 1 deg", "mm").is_err());
    }

    /// #4811: a mass parameter's row shows its value in its unit, a check reads the unit picked,
    /// every unit is offered once its first letter is typed (`µm` too), and the Unit cell lists
    /// every unit there is, then none, and reads the new ones back.
    #[test]
    fn mass_volume_and_area_units_in_the_dialog() {
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.run("parameters.add", json!({"name": "grease", "expression": "50 g"})).unwrap();
        app.run("parameters.add", json!({"name": "span", "expression": "90", "unit": "degrees"})).unwrap();
        let names: Vec<&str> = expr::UNITS.iter().map(|(name, _, _)| *name).chain(["", "text"]).collect();
        assert_eq!((UNITS.to_vec(), UNITS.first().copied()), (names, Some("mm")));
        let r = rows(&mut app);
        let row = |n: &str| r.iter().find(|x| x.name == n).cloned().unwrap_or_default();
        assert_eq!(show_value(&row("grease")), "0.0500 kg");
        assert_eq!(check(&mut app, "grease * 4", "kg"), Ok("0.2000 kg".to_string()));
        assert_eq!(check(&mut app, "500 ml", "cm³"), Ok("500.0000 cm³".to_string()));
        assert!(check(&mut app, "grease", "mm").is_err());
        publish(&mut app, &ctx);
        for (typed, unit) in [("k", "kg"), ("l", "lb"), ("c", "cm²"), ("µ", "µm")] {
            assert!(suggestions(&ctx, typed).iter().any(|s| s.text == unit && s.kind == "unit"), "{typed} offers {unit}");
        }
        for unit in ["kg", "lb", "cm³", "m²"] {
            assert_eq!(unit_from(unit), Ok(unit), "the Unit cell reads {unit}");
        }
        assert_eq!(row("span").unit, "degrees");
    }

    /// #2757: typing part of a parameter's name offers it, not only its start; names that start
    /// with the word come first, and functions still match from the start.
    #[test]
    fn a_parameter_is_offered_for_any_part_of_its_name() {
        let ctx = egui::Context::default();
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        for (name, e) in [("cab_side_thickness", "18 mm"), ("sides", "4"), ("inner_diameter", "6 mm")] {
            let _ = app.run("parameters.add", json!({"name": name, "expression": e}));
        }
        // A favourite is listed first in the cache, but a match by word starts alone still
        // comes after every name that contains the word (#11978).
        let _ = app.run("parameters.favorite", json!({"name": "inner_diameter", "favorite": true}));
        publish(&mut app, &ctx);
        let texts = |w: &str| suggestions(&ctx, w).into_iter().map(|s| s.text).collect::<Vec<_>>();
        assert_eq!(texts("side"), ["sides", "cab_side_thickness"]);
        assert_eq!(texts("Thick"), ["cab_side_thickness"]);
        // #11978: the starts of the name's words, in order.
        assert_eq!(texts("cabthi"), ["cab_side_thickness"]);
        assert_eq!(texts("sidthi"), ["cab_side_thickness"]);
        assert!(texts("thicab").is_empty());
        assert_eq!(texts("id"), ["cab_side_thickness", "sides", "inner_diameter"]);
        assert!(!texts("in").iter().any(|t| t == "sin("), "functions match from the start");
    }

    /// A favourite is listed twice, under Favorites and in its own table; typing into either of its
    /// expression boxes enters each key once (#1767: `1.1` came out `1.11.1`).
    #[test]
    fn a_favourite_parameter_takes_each_key_once() {
        for (favourite, row) in [(false, 0), (true, 0), (true, 1)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
            if favourite {
                h.app.run("parameters.favorite", json!({"name": "width", "favorite": true})).unwrap();
            }
            h.step(&json!({"start": "parameters.change"})).unwrap();
            h.frames(4);
            // `param:width` is the box in the parameter's own table, `param:favorite:width` the one
            // under Favorites.
            h.step(&json!({"click": {"handle": if row == 0 { "param:width" } else { "param:favorite:width" }}})).unwrap();
            h.frames(2);
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": "1.1"})).unwrap();
            h.frames(2);
            let editing = h.app.params.as_ref().unwrap().editing.get("width").cloned();
            assert_eq!(editing.as_deref(), Some("1.1"), "favourite {favourite}, row {row}");
        }
    }

    #[test]
    fn a_parameter_draft_stays_in_place_when_switching_fields() {
        for keyboard in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.step(&json!({"start": "parameters.change"})).unwrap();
            h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
            h.step(&json!({"text": "width"})).unwrap();
            let before = crate::scenario::rect_of("dialog:table:user:new").unwrap();
            if keyboard {
                h.step(&json!({"key": "Tab"})).unwrap(); // Expression
            } else {
                h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
            }
            assert!(h.app.session.doc.param("width").is_none(), "moving between cells must not save the draft");
            assert_eq!(crate::scenario::rect_of("dialog:table:user:new"), Some(before), "the draft row must not move");
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": "25 mm"})).unwrap();
            if keyboard {
                h.step(&json!({"key": "Tab"})).unwrap(); // Unit, now after Expression and Value
                h.step(&json!({"key": "Tab"})).unwrap(); // Comment
            } else {
                h.step(&json!({"click": {"handle": "param:new:comment"}})).unwrap();
            }
            h.step(&json!({"text": "Overall width"})).unwrap();
            assert!(h.app.session.doc.param("width").is_none());
            assert_eq!(crate::scenario::rect_of("dialog:table:user:new"), Some(before));
            h.step(&json!({"key": "Enter"})).unwrap();
            let parameter = h.app.session.doc.param("width").unwrap();
            assert_eq!(parameter.expr, "25 mm");
            assert_eq!(parameter.comment, "Overall width");
        }
    }

    #[test]
    fn a_parameter_draft_keeps_unit_picks_and_saves_when_leaving_the_row() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.step(&json!({"text": "width"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"text": "25 mm"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:unit"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Unit:cm"}})).unwrap();
        assert!(h.app.session.doc.param("width").is_none(), "choosing the draft's unit must not submit it");
        assert_eq!(h.app.params.as_ref().unwrap().new_unit, 1);
        h.step(&json!({"click": {"handle": "dialog:Filter"}})).unwrap();
        assert_eq!(h.app.session.doc.param("width").unwrap().unit, "cm");
        assert!(h.app.params.as_ref().unwrap().banner().is_none());
    }

    /// A refused add's message is about the draft it ran with: correcting the draft takes the
    /// message away before any second Enter, for a refused `parameters.add` and for the
    /// expression's own live check alike.
    #[test]
    fn correcting_a_refused_new_parameter_clears_its_error() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.step(&json!({"text": "width"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"text": "25 mm"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        let error = h.app.params.as_ref().unwrap().banner().map(str::to_owned);
        assert!(error.as_deref().is_some_and(|e| e.contains("already a parameter")), "a taken name is refused: {error:?}");
        h.step(&json!({"click": {"handle": "param:new:name"}})).unwrap();
        h.step(&json!({"text": "2"})).unwrap();
        h.frames(2);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.new_name, "width2");
        assert_eq!(d.banner(), None, "the message was about the name `width`, which is gone");
        // The expression's live check: Enter on an unfinished expression shows it in the banner,
        // and correcting the expression takes it away.
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "10 +"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        let error = h.app.params.as_ref().unwrap().banner().map(str::to_owned);
        assert!(error.is_some(), "an unfinished expression is refused: {error:?}");
        assert!(h.app.session.doc.param("width2").is_none());
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "10 + 5"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().banner(), None, "the message was about `10 +`, which is gone");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.param("width2").unwrap().expr, "10 + 5");
    }

    /// The dialog with `width` and `depth` saved, and the add row holding the draft `width`,
    /// `25 mm`, not yet submitted.
    fn taken_name_draft() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "depth", "expression": "5 mm"})).unwrap();
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.step(&json!({"text": "width"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"text": "25 mm"})).unwrap();
        h
    }

    fn banner(h: &crate::scenario::Harness) -> Option<String> {
        h.app.params.as_ref().unwrap().banner().map(str::to_owned)
    }

    #[test]
    fn discarding_a_refused_new_parameter_takes_its_message_away() {
        let mut h = taken_name_draft();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(banner(&h).is_some_and(|e| e.contains("already a parameter")), "{:?}", banner(&h));
        h.step(&json!({"click": {"handle": "param:new:delete"}})).unwrap();
        h.frames(2);
        let d = h.app.params.as_ref().unwrap();
        assert!(!d.adding && d.new_name.is_empty(), "the row is gone");
        assert_eq!(d.banner(), None, "and its message with it");
    }

    #[test]
    fn a_new_parameter_refused_on_leaving_the_row_clears_its_message_when_corrected() {
        let mut h = taken_name_draft();
        h.step(&json!({"click": {"handle": "dialog:Filter"}})).unwrap();
        h.frames(2);
        assert!(banner(&h).is_some_and(|e| e.contains("already a parameter")), "{:?}", banner(&h));
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm", "nothing was added or changed");
        h.step(&json!({"click": {"handle": "param:new:name"}})).unwrap();
        h.step(&json!({"text": "2"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().new_name, "width2");
        assert_eq!(banner(&h), None, "the message was about the name `width`, which is gone");
    }

    /// A design change can make a refused draft fine (here `width` is removed by a command, as an
    /// agent or Undo would): the message goes with the design it was about, and Enter adds.
    #[test]
    fn a_refused_new_parameter_is_checked_again_when_the_design_changes() {
        let mut h = taken_name_draft();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(banner(&h).is_some_and(|e| e.contains("already a parameter")), "{:?}", banner(&h));
        let doc = h.app.session.doc.clone();
        h.app.run("parameters.delete", json!({"name": "width"})).unwrap();
        h.frames(2);
        assert!(!Arc::ptr_eq(&doc, &h.app.session.doc), "a design change replaces the session's document");
        assert_eq!(banner(&h), None, "the message was about a design that had `width`");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "25 mm");
    }

    /// A row's own refusal with the very same words (renaming `depth` to the taken `width`) is
    /// not the add row's: it leaves the add row's refusal in place (the refused command puts the
    /// document it started from back), and correcting the draft leaves the rename's message
    /// where it is. A rename's message clears only through a rename that succeeds, which changes
    /// the design, so the refusal showing again once a row's message is cleared is in
    /// `the_banner_shows_the_newer_of_a_rows_message_and_the_add_rows_refusal`.
    #[test]
    fn correcting_a_refused_new_parameter_keeps_a_rows_message() {
        let mut h = taken_name_draft();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(banner(&h).is_some_and(|e| e.contains("already a parameter")), "{:?}", banner(&h));
        let (doc, revision) = (h.app.session.doc.clone(), h.app.session.revision);
        // Let the clicks that filled the draft age, or egui counts the double-click as a triple.
        h.frames(30);
        h.run(&json!([{"click": {"handle": "param:name:depth"}, "double": true}, {"key": "A", "cmd": true}, {"text": "width"}])).unwrap();
        assert!(h.app.params.as_ref().unwrap().renaming.is_some(), "double click enters rename mode");
        // The rename commits when its box loses the focus, here to the add row's name box.
        h.step(&json!({"click": {"handle": "param:new:name"}})).unwrap();
        h.frames(2);
        let d = h.app.params.as_ref().unwrap();
        assert!(d.error.as_deref().is_some_and(|e| e.contains("already a parameter `width`")), "the rename is refused: {:?}", d.error);
        assert_ne!(revision, h.app.session.revision, "a refused rename restores the design and refreshes it, which moves the revision");
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "but the restore puts the document the rename started from back");
        assert!(d.new_refused.is_some(), "so the draft's own refusal stays, under the rename's message");
        assert_eq!(h.app.session.doc.param("depth").unwrap().expr, "5 mm");
        h.step(&json!({"text": "2"})).unwrap();
        h.frames(2);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.new_name, "width2");
        assert!(d.new_refused.is_none(), "the draft's own refusal goes with the draft");
        assert!(d.error.as_deref().is_some_and(|e| e.contains("already a parameter `width`")), "the rename's message stays: {:?}", d.error);
        assert_eq!(d.banner(), d.error.as_deref(), "and is what the banner shows");
    }

    /// A click on a body in the viewport selects it (`select.set`), which moves the session's
    /// revision but not the design: the message is about the draft in the design, so it stays.
    #[test]
    fn selecting_a_body_keeps_a_refused_new_parameters_message() {
        let mut h = taken_name_draft();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("there is already a parameter `width`"));
        let (doc, revision) = (h.app.session.doc.clone(), h.app.session.revision);
        h.app.run("select.set", json!({"items": [solidcraft_engine::Sel::Body { name: "Body1".into() }]})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection.len(), 1, "the body is selected");
        assert_ne!(revision, h.app.session.revision, "a selection moves the revision");
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "and leaves the document alone");
        assert_eq!(banner(&h).as_deref(), Some("there is already a parameter `width`"), "so the message stays");
        assert!(h.app.params.as_ref().unwrap().new_refused.is_some());
    }

    /// A unit or comment edit changes the draft the message was about, so the message goes with
    /// it, although neither cures a taken name: Enter checks again and says so again.
    #[test]
    fn a_unit_or_comment_edit_on_a_refused_new_parameter_clears_its_message() {
        let mut h = taken_name_draft();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("there is already a parameter `width`"));
        h.step(&json!({"click": {"handle": "param:new:unit"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Unit:cm"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().new_unit, 1);
        assert_eq!(banner(&h), None, "the message was about the draft in mm");
        // The unit menu holds the focus after a pick; Enter submits from one of the row's boxes.
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("there is already a parameter `width`"), "Enter checks the draft again");
        h.step(&json!({"click": {"handle": "param:new:comment"}})).unwrap();
        h.step(&json!({"text": "Overall width"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().new_comment, "Overall width");
        assert_eq!(banner(&h), None, "the message was about the draft without a comment");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("there is already a parameter `width`"), "Enter checks the draft again");
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm", "nothing was added");
    }

    /// With a row's message and the add row's refusal both alive, the banner shows the newer one.
    /// A row's expression that fails its check runs no design-changing command, so the document
    /// stays and the add row's refusal stays with it, under the row's message; once the row is
    /// corrected, the refusal shows again with no new Enter; and a refusal after a row's message
    /// takes the banner back, as any action's result did. The edits are held (#9279): in the live
    /// mode a row's message clears only through a `parameters.change` that succeeds, which changes
    /// the design and drops the refusal too. The draft's expression is unfinished, so leaving the
    /// add row attempts nothing (a valid draft is attempted on every click outside the row).
    #[test]
    fn the_banner_shows_the_newer_of_a_rows_message_and_the_add_rows_refusal() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.parameters_apply_live = false;
        h.app.run("parameters.add", json!({"name": "depth", "expression": "5 mm"})).unwrap();
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.step(&json!({"text": "height"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"text": "10 +"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        let refusal = banner(&h).expect("an unfinished expression is refused");
        assert!(h.app.session.doc.param("height").is_none(), "nothing was added");
        let doc = h.app.session.doc.clone();
        h.run(&json!([{"click": {"handle": "param:depth"}}, {"key": "A", "cmd": true}, {"text": "missing + 1 mm"}, {"key": "Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("unknown parameter `missing`"), "the row's message is the newer one");
        assert!(h.app.params.as_ref().unwrap().new_refused.is_some(), "the add row's refusal is alive under it");
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "a failed check leaves the document alone");
        h.run(&json!([{"click": {"handle": "param:depth"}}, {"key": "A", "cmd": true}, {"text": "6 mm"}, {"key": "Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some(refusal.as_str()), "the correction clears the row's message and the refusal shows again, no Enter");
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("depth").map(String::as_str), Some("6 mm"), "the held edit waits for Apply");
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "and the design is as it was");
        h.run(&json!([{"click": {"handle": "param:depth"}}, {"key": "A", "cmd": true}, {"text": "missing + 1 mm"}, {"key": "Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some("unknown parameter `missing`"), "the row's message is the newer one again");
        h.step(&json!({"click": {"handle": "param:new:expression"}})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert_eq!(banner(&h).as_deref(), Some(refusal.as_str()), "the add row's refusal is the newer one");
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("depth").map(String::as_str), Some("missing + 1 mm"), "the row's edit is kept");
        assert_eq!(h.app.session.doc.param("depth").unwrap().expr, "5 mm");
    }

    /// #8563: sorting orders each section, and each model group, by itself.
    #[test]
    fn sorting_orders_each_section_and_model_group_on_its_own() {
        let row = |name: &str, source: &str, group: &str, favorite: bool| Row {
            name: name.into(),
            source: source.into(),
            group: group.into(),
            favorite,
            ..Default::default()
        };
        let listed = [
            row("d10", "user", "", true),
            row("width", "user", "", false),
            row("d2", "user", "", false),
            row("Alpha", "user", "", true),
            row("d1", "user", "", false),
            row("s_d3", "sketch", "Sketch1", false),
            row("s_d1", "sketch", "Sketch1", true),
            row("b_len", "feature", "Box1", false),
            row("b_h", "feature", "Box1", false),
            row("s_d2", "sketch", "Sketch1", false),
        ];
        let visible: Vec<&Row> = listed.iter().collect();
        fn names<'a>(rows: &[&'a Row]) -> Vec<&'a str> {
            rows.iter().map(|r| r.name.as_str()).collect()
        }
        let shown = |sort| {
            let s = sections(&visible, sort);
            (names(&s.favorites), names(&s.users), s.groups.iter().map(|(g, m)| (g.to_string(), names(m))).collect::<Vec<_>>())
        };
        let (fav, users, groups) = shown(ui_kit::Sort::Listed);
        assert_eq!(
            (fav, users),
            (vec!["d10", "Alpha", "s_d1"], vec!["width", "d2", "d1", "s_d3", "b_len", "b_h", "s_d2"]),
            "unsorted: the listed order"
        );
        assert!(groups.is_empty(), "renamed model dimensions belong in Named");
        let (fav, users, groups) = shown(ui_kit::Sort::Ascending);
        assert_eq!(fav, ["Alpha", "d10", "s_d1"]);
        assert_eq!(users, ["b_h", "b_len", "d1", "d2", "s_d2", "s_d3", "width"]);
        assert!(groups.is_empty());
        let (fav, users, groups) = shown(ui_kit::Sort::Descending);
        assert_eq!(fav, ["s_d1", "d10", "Alpha"]);
        assert_eq!(users, ["width", "s_d3", "s_d2", "d2", "d1", "b_len", "b_h"]);
        assert!(groups.is_empty());
    }

    /// #9706: the Filter box reads expressions too, so a parameter's name lists every parameter
    /// that uses it, and a value finds the parameter that holds it. #11978: the starts of a
    /// name's words, in order, find it.
    #[test]
    fn the_filter_lists_the_parameters_that_use_a_name() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 1400}));
        for (name, expression) in [("width", "40 mm"), ("height", "width * 2"), ("depth", "5 mm"), ("tooth_outward_flange_diameter", "8 mm")] {
            h.app.run("parameters.add", json!({"name": name, "expression": expression})).unwrap();
        }
        h.app.start("parameters.change");
        h.frames(6);
        let all = ["width", "height", "depth", "tooth_outward_flange_diameter"];
        let tooth = vec!["tooth_outward_flange_diameter"];
        for (filter, expected) in [
            ("width", vec!["width", "height"]),
            ("WIDTH *", vec!["height"]),
            ("5 mm", vec!["depth"]),
            ("toodia", tooth.clone()),
            ("OutDia", tooth.clone()),
            ("diatoo", vec![]),
            ("", all.to_vec()),
        ] {
            h.app.params.as_mut().unwrap().filter = filter.into();
            h.frames(4);
            let shown: Vec<&str> = all.into_iter().filter(|n| crate::scenario::rect_of(&format!("dialog:table:user:{n}")).is_some()).collect();
            assert_eq!(shown, expected, "filter {filter:?}");
        }
    }

    /// #8563: clicking the Name heading sorts every band in the window, the choice outlives the
    /// window, and moving a user parameter waits for the listed order.
    #[test]
    fn the_name_heading_sorts_the_window_and_is_remembered() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 1400}));
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        for name in ["t10", "span", "t2", "Alpha", "t1"] {
            h.app.run("parameters.add", json!({"name": name, "expression": "10 mm"})).unwrap();
        }
        h.app.start("parameters.change");
        h.frames(6);
        let order = |table: &str, names: &[String]| {
            let mut rows: Vec<_> =
                names.iter().map(|n| (crate::scenario::rect_of(&format!("dialog:table:{table}:{n}")).expect(n).top(), n.clone())).collect();
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            rows.into_iter().map(|(_, n)| n).collect::<Vec<_>>()
        };
        let users: Vec<String> = ["t10", "span", "t2", "Alpha", "t1"].map(String::from).to_vec();
        let group = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().find(|r| r.source != "user").unwrap().group.clone();
        let model: Vec<String> =
            h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().filter(|r| r.group == group).map(|r| r.name.clone()).collect();
        // Dimensions start collapsed; sorting Named also sorts those groups.
        let model_band = format!("dialog:table:parameters:group:model:{group}");
        assert_eq!(order("user", &users), users, "the listed order by default");
        assert!(model.len() > 1, "the box drives several parameters: {model:?}");
        let mut sorted_model = model.clone();
        ui_kit::Sort::Ascending.apply(&mut sorted_model, |s| s.as_str());

        h.step(&json!({"click": {"handle": "params:sort:user"}})).unwrap();
        h.frames(3);
        assert_eq!(order("user", &users), ["Alpha", "span", "t1", "t2", "t10"]);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        // Filter to a model group so all of its cells are in view.
        h.app.params.as_mut().unwrap().filter = group.clone();
        h.frames(4);
        h.step(&json!({"click":{"handle":model_band}})).unwrap();
        h.frames(3);
        assert_eq!(order(&group, &model), sorted_model, "a model group sorts too");
        h.app.params.as_mut().unwrap().filter.clear();
        h.frames(4);
        h.step(&json!({"click":{"handle":model_band}})).unwrap();
        h.frames(3);
        // Closed and opened again: still sorted.
        h.app.params = None;
        h.frames(2);
        h.app.start("parameters.change");
        h.frames(4);
        h.step(&json!({"click":{"handle":model_band}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.params.as_ref().unwrap().sort, ui_kit::Sort::Ascending);
        h.step(&json!({"click":{"handle":"params:view:named"}})).unwrap();
        h.frames(3);
        h.step(&json!({"click": {"handle": "params:sort:user"}})).unwrap();
        h.frames(3);
        assert_eq!(order("user", &users), ["t10", "t2", "t1", "span", "Alpha"]);
        h.step(&json!({"click": {"handle": "params:sort:user"}})).unwrap();
        h.frames(3);
        assert_eq!(order("user", &users), users, "the third click goes back to the listed order");
    }

    /// A design with hundreds of chained parameters.
    fn big_design() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "p0", "expression": "10 mm"})).unwrap();
        for i in 1..400 {
            h.app.run("parameters.add", json!({"name": format!("p{i}"), "expression": format!("p{} + 1 mm", i - 1)})).unwrap();
        }
        h
    }

    /// Mean milliseconds per frame over `n` frames.
    fn frame_ms(h: &mut crate::scenario::Harness, n: usize) -> f64 {
        let start = std::time::Instant::now();
        h.frames(n);
        start.elapsed().as_secs_f64() * 1000.0 / n as f64
    }

    /// Frame times with the window closed and open (`cargo test -p solidcraft-ui-egui params_frame_time -- --nocapture`).
    #[test]
    fn params_frame_time() {
        let mut h = big_design();
        h.frames(5);
        let closed = frame_ms(&mut h, 20);
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.frames(5);
        let open = frame_ms(&mut h, 20);
        assert!(h.app.params.is_some());
        eprintln!("params frame time: closed {closed:.2} ms, open {open:.2} ms");
    }

    /// #2733: many feature groups, rather than only many user parameters.
    fn many_feature_groups() -> crate::scenario::Harness {
        use solidcraft_engine::doc::{Document, FeatureKind, PlaneRef};
        let mut doc = Document::default();
        for i in 0..51 {
            doc.add_user_param(&format!("p{i}"), "10 mm", None, None).unwrap();
        }
        for i in 0..740 {
            doc.add_feature(
                FeatureKind::ConstructionPlane {
                    plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: format!("{} mm", i + 1).into() },
                },
                Some(&format!("Plane{i}")),
            )
            .unwrap();
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session = solidcraft_engine::Session::new(doc);
        h.app.set_origin_shown(false);
        h
    }

    #[test]
    fn params_many_feature_groups_frame_time() {
        let mut h = many_feature_groups();
        h.frames(5);
        let closed = frame_ms(&mut h, 20);
        h.app.start("parameters.change");
        h.frames(5);
        let open = frame_ms(&mut h, 20);
        let listed = &h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1;
        assert_eq!(listed.iter().filter(|r| r.source == "feature").count(), 740);
        let model_rows = crate::scenario::rects("dialog:table:parameters:Plane");
        assert!(model_rows.is_empty(), "user parameters precede the offscreen model groups");
        eprintln!("740 feature groups: closed {closed:.2} ms, open {open:.2} ms");
    }

    #[test]
    fn model_groups_keep_scroll_geometry_and_editability() {
        let mut h = many_feature_groups();
        h.app.start("parameters.change");
        h.frames(3);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(5);
        let height = crate::scenario::count_of("dialog:body:content_height").unwrap();
        h.frames(20);
        assert_eq!(crate::scenario::count_of("dialog:body:content_height"), Some(height), "idle rows keep their scroll geometry");
        let last = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().find(|r| r.group == "Plane739").unwrap().name.clone();
        let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
        h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":-100_000}));
        h.frames(40);
        assert!((crate::scenario::count_of("dialog:body:content_height").unwrap() - height).abs() < 1.0);
        let band = crate::scenario::rect_of("dialog:table:parameters:group:model:Plane739").unwrap();
        h.step(&json!({"click":{"handle":"dialog:table:parameters:group:model:Plane739"}})).unwrap();
        h.frames(3);
        let row_y = band.bottom() + ui_kit::table_row_height() * 0.5;
        // Centre the last model row in the viewport before editing it.
        h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":viewport.center().y - row_y}));
        h.frames(40);
        let at = crate::scenario::handle_at(&format!("param:{last}")).unwrap();
        assert!(crate::scenario::rect_of("dialog:body:viewport").unwrap().contains(at), "the last model parameter remains reachable");
        let model_rows = crate::scenario::rects("dialog:table:parameters:Plane");
        assert!(!model_rows.is_empty() && model_rows.len() < 80, "only visible model rows build their cells");
        h.step(&json!({"click":{"handle":format!("param:{last}")}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"900 mm"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        let value = |h: &crate::scenario::Harness| {
            h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().find(|r| r.name == last).unwrap().value.unwrap()
        };
        assert_eq!(value(&h), 900.0);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(value(&h), 740.0);
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(3);
        assert_eq!(value(&h), 900.0);
        h.app.params.as_mut().unwrap().filter = "Plane739".into();
        h.frames(5);
        assert_eq!(crate::scenario::rects("dialog:table:parameters:group:model:").len(), 1, "filtering keeps only the matching group");
        assert!(crate::scenario::handle_at(&format!("param:{last}")).is_some());
    }

    /// #20648: the order the list is drawn in. Top level first, components in the design's order,
    /// folders nested like the components, empty components skipped, flat when grouping is off.
    #[test]
    fn the_model_list_is_ordered_by_component() {
        use super::Entry::{Folder, Group};
        // Components: 1 Frame, 2 Lid, 3 Hinge (in Frame), 4 Empty, 5 Pin (in Hinge).
        let components = [(1, 0, "Frame"), (2, 0, "Lid"), (3, 1, "Hinge"), (4, 0, "Empty"), (5, 3, "Pin")];
        // Groups in listing order: Lid, Pin, top level, Frame, Frame.
        let of_group = [2, 5, 0, 1, 1];
        let folder = |id: u64, name: &str, entries| Folder { id, name: name.into(), entries };
        assert_eq!(
            listing_order(&of_group, &components, true),
            vec![
                Group(2),
                folder(1, "Frame", vec![Group(3), Group(4), folder(3, "Hinge", vec![folder(5, "Pin", vec![Group(1)])])]),
                folder(2, "Lid", vec![Group(0)]),
            ]
        );
        assert_eq!(listing_order(&of_group, &components, false), (0..5).map(Group).collect::<Vec<_>>(), "flat when grouping is off");
        assert_eq!(listing_order(&[], &components, true), vec![], "nothing listed, nothing drawn");
        // A group whose component is unknown, or whose parents loop, is still drawn at the top.
        let broken = [(1, 2, "A"), (2, 1, "B")];
        assert_eq!(listing_order(&[1, 9, 0], &broken, true), vec![Group(0), Group(1), Group(2)]);
    }

    /// #20648: model parameters sit under the component their feature belongs to: top-level
    /// features first, then a folder per component; a design without components stays flat.
    #[test]
    fn model_parameters_group_under_their_component() {
        use solidcraft_engine::doc::{Document, FeatureKind, PlaneRef};
        let plane = |i: u32| FeatureKind::ConstructionPlane {
            plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: format!("{} mm", i + 1).into() },
        };
        let mut doc = Document::default();
        let a = doc.add_component(Some("Frame"), 0).unwrap();
        let b = doc.add_component(Some("Lid"), 0).unwrap();
        for (name, component) in [("PlaneB", b), ("PlaneA", a), ("PlaneTop", 0)] {
            doc.add_feature(plane(1), Some(name)).unwrap();
            if let Some(f) = doc.features.iter_mut().find(|f| f.name == name) {
                f.component = component;
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session = solidcraft_engine::Session::new(doc);
        // Grouping is opt-in (the Parameters window's own option).
        h.app.preferences.params_group_by_component = true;
        h.app.start("parameters.change");
        h.frames(5);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:table:parameters:group:model:PlaneB"}})).unwrap();
        h.frames(3);
        let listed = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.clone();
        let row_of = |group: &str| listed.iter().find(|r| r.group == group).unwrap().clone();
        assert_eq!((row_of("PlaneTop").component, row_of("PlaneA").component, row_of("PlaneB").component), (0, a, b));
        // A group off the dialog's visible part is not drawn, so scroll the body to the end: the
        // last folder's row must then be drawn, inside the dialog.
        let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
        h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":-100_000}));
        h.frames(10);
        let at = crate::scenario::handle_at(&format!("param:{}", row_of("PlaneB").name)).unwrap();
        assert!(crate::scenario::rect_of("dialog:body:viewport").unwrap().contains(at), "a row inside a component folder is drawn");
        h.app.preferences.params_group_by_component = true;

        let mut flat = Document::default();
        flat.add_feature(plane(1), Some("PlaneTop")).unwrap();
        h.app.session = solidcraft_engine::Session::new(flat);
        h.app.params = None;
        h.app.start("parameters.change");
        h.frames(5);
        h.step(&json!({"click":{"handle":"dialog:table:parameters:group:model:PlaneTop"}})).unwrap();
        h.frames(3);
        let listed = &h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1;
        assert!(listed.iter().all(|r| r.component == 0), "a design without components lists every row at the top level");
        assert!(crate::scenario::handle_at(&format!("param:{}", listed.iter().find(|r| r.group == "PlaneTop").unwrap().name)).is_some());
    }

    /// #20648: in the one Parameters table, grouping on draws the top-level features' bands first,
    /// then a header band per component with that component's bands after it, in tree order; off,
    /// the bands are in listing order and there are no component headers.
    #[test]
    fn the_table_draws_component_bands_in_tree_order_when_grouped() {
        use solidcraft_engine::doc::{Document, FeatureKind, PlaneRef};
        let plane = FeatureKind::ConstructionPlane {
            plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "1 mm".into() },
        };
        let mut doc = Document::default();
        let a = doc.add_component(Some("Frame"), 0).unwrap();
        let b = doc.add_component(Some("Lid"), 0).unwrap();
        for (name, component) in [("PlaneB", b), ("PlaneA", a), ("PlaneTop", 0)] {
            doc.add_feature(plane.clone(), Some(name)).unwrap();
            if let Some(f) = doc.features.iter_mut().find(|f| f.name == name) {
                f.component = component;
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1600}));
        h.app.session = solidcraft_engine::Session::new(doc);
        let order = || {
            let mut bands = crate::scenario::rects("dialog:table:parameters:group:");
            bands.sort_by(|x, y| x.1.top().total_cmp(&y.1.top()));
            bands.into_iter().map(|(key, _)| key.trim_start_matches("dialog:table:parameters:group:").to_owned()).collect::<Vec<_>>()
        };
        h.app.start("parameters.change");
        h.frames(6);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        assert_eq!(order(), ["model:PlaneB", "model:PlaneA", "model:PlaneTop"], "off: the listing order, no folders");
        h.app.preferences.params_group_by_component = true;
        h.frames(6);
        let model = |name: &str| format!("model:{name}");
        assert_eq!(
            order(),
            [model("PlaneTop"), format!("component:{a}"), model("PlaneA"), format!("component:{b}"), model("PlaneB")],
            "on: top level first, then a header band per component with its own bands after it"
        );
    }

    /// A component's name is the user's text, so its folder in the Model Parameters list shows
    /// the name as written in every language: "Frame" is also a catalog word, and in German the
    /// folder read "BILDAUSSCHNITT".
    #[test]
    fn a_component_folder_shows_the_components_name_in_german() {
        use solidcraft_engine::doc::{Document, FeatureKind, PlaneRef};
        crate::i18n::install();
        assert_ne!(solidcraft_ui_text::Locale::for_language("de").label("Frame"), "Frame", "the German catalog translates the word Frame");
        let mut doc = Document::default();
        let a = doc.add_component(Some("Frame"), 0).unwrap();
        let plane = FeatureKind::ConstructionPlane {
            plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: "1 mm".into() },
        };
        doc.add_feature(plane, Some("PlaneA")).unwrap();
        if let Some(f) = doc.features.iter_mut().find(|f| f.name == "PlaneA") {
            f.component = a;
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session = solidcraft_engine::Session::new(doc);
        h.app.preferences.params_group_by_component = true;
        h.app.preferences.language = "de".into();
        h.app.start("parameters.change");
        h.frames(5);
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        let texts: Vec<String> =
            h.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.job.text.to_string()) } else { None }).collect();
        assert!(texts.iter().any(|t| t.eq_ignore_ascii_case("Frame")), "the folder is named Frame: {texts:?}");
        assert!(!texts.iter().any(|t| t.eq_ignore_ascii_case("Bildausschnitt")), "the name was not translated: {texts:?}");
    }

    /// #2919: the add row starts blank; a blank expression shows no error and adds nothing, and
    /// Enter after the name goes on to it; after an add the row is blank again; Tab into a box
    /// selects its text, so typing replaces it.
    #[test]
    fn the_add_row_starts_blank_and_tab_selects_a_box() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.start", json!({"command": "parameters.change"}));
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.params.as_ref().unwrap().new_expr, "", "a new parameter's expression starts blank");
        h.step(&json!({"click": {"handle": "param:new:name"}})).unwrap();
        h.step(&json!({"text": "width"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.session.doc.params.iter().all(|p| p.name != "width"), "no expression: nothing added");
        assert_eq!(h.app.params.as_ref().unwrap().banner(), None, "and nothing wrong is said");
        h.step(&json!({"text": "25 mm"})).unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().new_expr, "25 mm", "Enter went on to the expression");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(h.app.session.doc.params.iter().any(|p| p.name == "width" && p.expr == "25 mm"));
        let d = h.app.params.as_ref().unwrap();
        assert_eq!((d.new_name.as_str(), d.new_expr.as_str()), ("", ""), "blank again after an add");
        // A value already in the expression box: Tab into it from Name and type, and the
        // value is replaced.
        h.app.params.as_mut().unwrap().new_expr = "5 mm".into();
        h.step(&json!({"click": {"handle": "param:new:name"}})).unwrap();
        h.step(&json!({"key": "Tab"})).unwrap();
        h.step(&json!({"text": "2"})).unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().new_expr, "2", "Tab selected the expression, typing replaced it");
    }

    /// Enter commits a cell and moves to the cell below in the same column, its text selected;
    /// Shift+Enter moves up; in the last row Enter only commits; a click keeps the caret.
    #[test]
    fn enter_moves_down_a_column_and_shift_enter_up() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (name, expression) in [("a", "1 mm"), ("b", "2 mm"), ("c", "3 mm")] {
            h.app.run("parameters.add", json!({"name":name,"expression":expression,"comment":format!("note {name}")})).unwrap();
        }
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        let expr = |h: &crate::scenario::Harness, name: &str| h.app.session.doc.param(name).map(|p| p.expr.clone()).unwrap_or_default();
        let comment = |h: &crate::scenario::Harness, name: &str| h.app.session.doc.param(name).map(|p| p.comment.clone()).unwrap_or_default();
        h.run(&json!([{"click":{"handle":"param:a"}}, {"key":"A","cmd":true}, {"text":"10 mm"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "a"), "10 mm", "Enter commits the cell");
        h.run(&json!([{"text":"20 mm"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "b"), "20 mm", "and the cell below took the keyboard with its text selected");
        h.run(&json!([{"text":"30 mm"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "c"), "30 mm");
        h.run(&json!([{"click":{"handle":"param:c"}}, {"key":"A","cmd":true}, {"text":"31 mm"}, {"key":"Enter","shift":true}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "c"), "31 mm", "Shift+Enter commits too");
        h.run(&json!([{"text":"21 mm"}, {"key":"Enter","shift":true}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "b"), "21 mm", "Shift+Enter moved up the column");
        h.run(&json!([{"text":"11 mm"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(expr(&h, "a"), "11 mm");
        // The comment column moves the same way, and Escape still discards the edit it is in.
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        h.run(&json!([{"click":{"handle":"param:comment:a"}}, {"key":"A","cmd":true}, {"text":"first"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        h.run(&json!([{"text":"second"}])).unwrap();
        h.frames(1);
        assert_eq!(comment(&h, "a"), "first");
        assert_eq!(h.app.params.as_ref().and_then(|d| d.comments.get("b").cloned()).as_deref(), Some("second"), "typing replaced b's comment");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(2);
        assert_eq!(comment(&h, "b"), "note b", "Escape discards the edit");
    }

    /// A block pasted from a spreadsheet (Excel's tab-separated text) over Expression, Value and
    /// Comment goes in as one gesture: one undo step takes all of it back. The read-only Value
    /// column keeps its text.
    #[test]
    fn a_pasted_block_is_one_undo_step() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (name, expression) in [("a", "1 mm"), ("b", "2 mm"), ("c", "3 mm")] {
            h.app.run("parameters.add", json!({"name": name, "expression": expression})).unwrap();
        }
        h.step(&json!({"start": "parameters.change"})).unwrap();
        h.app.params.as_mut().unwrap().redesign.ranges = true;
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        // The cursor on a's expression without editing it: click its Value, then Left.
        h.run(&json!([{"click": {"handle": "grid:user:a:value"}}])).unwrap();
        let state = grid_state(h.app.params.as_ref().unwrap(), "user");
        h.run(&json!([{"key": "ArrowLeft"}])).unwrap();
        assert!(h.app.params.as_ref().unwrap().editing.is_empty(), "the cursor moved; nothing is edited");
        let expression_column = redesign::column_order(h.app.params.as_ref().unwrap()).iter().position(|c| *c == EXPRESSION).unwrap();
        assert_eq!(ui_kit::Grid::selection(&h.ctx, state), Some((0, 0, expression_column, expression_column)), "the cursor is on a's expression");
        assert!(h.ctx.memory(|m| m.focused()).is_some_and(|f| f == state.with("focus")), "and the grid has the keyboard");
        let undo = h.app.session.undo.len();
        h.app.synthetic.push(egui::Event::Paste("20 mm\tignored\tmm\tfirst\r\n30 mm\tignored\tmm\tsecond\r\n".into()));
        h.frames(3);
        let param = |h: &crate::scenario::Harness, name: &str| {
            let p = h.app.session.doc.param(name).unwrap();
            (p.expr.clone(), p.comment.clone())
        };
        assert_eq!(param(&h, "a"), ("20 mm".into(), "first".into()));
        assert_eq!(param(&h, "b"), ("30 mm".into(), "second".into()));
        assert_eq!(param(&h, "c"), ("3 mm".into(), String::new()), "the block ends at b");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one paste, one undo step");
        assert!(h.app.params.as_ref().unwrap().error.is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(param(&h, "a"), ("1 mm".into(), String::new()));
        assert_eq!(param(&h, "b"), ("2 mm".into(), String::new()), "one undo takes the whole paste back");
        // Ctrl+D fills a's expression down to b and c, again as one step.
        h.run(&json!([{"click": {"handle": "grid:user:a:value"}}, {"key": "ArrowLeft"}, {"key": "ArrowDown", "shift": true}, {"key": "ArrowDown", "shift": true}, {"key": "D", "cmd": true}])).unwrap();
        h.frames(2);
        assert_eq!((param(&h, "b").0, param(&h, "c").0), ("1 mm".into(), "1 mm".into()));
        assert_eq!(h.app.session.undo.len(), undo + 1, "the fill is one step too (the paste was undone)");
    }

    /// An open window lists and checks once per revision of the design, not once per frame
    /// (#2723), and shows a change at once.
    #[test]
    fn the_window_does_not_re_evaluate_every_frame() {
        let mut h = big_design();
        h.step(&json!({"start": "parameters.change"})).unwrap();
        // The redesign only checks a new expression while its inline draft is open, and a blank
        // one isn't checked (#2919).
        h.app.params.as_mut().unwrap().adding = true;
        h.app.params.as_mut().unwrap().new_expr = "10 mm".into();
        h.frames(30);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!((d.lists, d.checks), (1, 1), "30 frames of an unchanged design");
        h.app.run("parameters.change", json!({"name": "p0", "expression": "20 mm"})).unwrap();
        h.frames(30);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!((d.lists, d.checks), (2, 2), "one more for the change");
        let shown = d.listed.as_ref().unwrap().1.iter().find(|r| r.name == "p399").and_then(|r| r.value);
        assert_eq!(shown, Some(20.0 + 399.0));
        // A comment is a change too.
        h.app.run("parameters.comment", json!({"name": "p1", "comment": "hello"})).unwrap();
        h.frames(2);
        let d = h.app.params.as_ref().unwrap();
        assert!(d.listed.as_ref().unwrap().1.iter().any(|r| r.name == "p1" && r.comment == "hello"));
    }

    /// #28252: body visibility, section planes and other view-only revision bumps leave
    /// `d.listed` (and `d.new_check`) cached, while model edits and switching documents (even at
    /// the same numeric `model_revision`) invalidate and refresh them.
    #[test]
    fn visibility_and_section_changes_keep_listed_while_model_edit_and_doc_switch_refresh() {
        let mut h = live_dialog();
        h.app.params.as_mut().unwrap().adding = true;
        h.app.params.as_mut().unwrap().new_expr = "10 mm".into();
        h.frames(2);
        let lists_before = h.app.params.as_ref().unwrap().lists;
        let checks_before = h.app.params.as_ref().unwrap().checks;
        let model_rev = h.app.session.model_revision();

        let rev = h.app.session.revision;
        h.app.run("browser.visibility", json!({"items": ["Body1"], "visible": false})).unwrap();
        h.frames(5);
        assert!(h.app.session.revision > rev);
        assert_eq!(h.app.session.model_revision(), model_rev);
        assert_eq!(h.app.params.as_ref().unwrap().lists, lists_before, "toggling body visibility leaves d.lists unchanged");
        assert_eq!(h.app.params.as_ref().unwrap().checks, checks_before, "toggling body visibility leaves new_check cached");

        let rev = h.app.session.revision;
        h.app.run("inspect.section", json!({"plane": "XY"})).unwrap();
        h.frames(5);
        assert!(h.app.session.revision > rev);
        assert_eq!(h.app.session.model_revision(), model_rev);
        assert_eq!(h.app.params.as_ref().unwrap().lists, lists_before, "adding a section plane leaves d.lists unchanged");
        assert_eq!(h.app.params.as_ref().unwrap().checks, checks_before);

        let rev = h.app.session.revision;
        h.app.run("select.set", json!({"items": [{"type": "body", "name": "Body1"}]})).unwrap();
        h.frames(5);
        assert!(h.app.session.revision > rev);
        assert_eq!(h.app.session.model_revision(), model_rev);
        assert_eq!(h.app.params.as_ref().unwrap().lists, lists_before, "selecting a body leaves d.lists unchanged");

        let rev = h.app.session.revision;
        h.app.session.invalidate_view(rev);
        h.frames(5);
        assert!(h.app.session.revision > rev);
        assert_eq!(h.app.session.model_revision(), model_rev);
        assert_eq!(h.app.params.as_ref().unwrap().lists, lists_before, "non-modeling invalidate_view leaves d.lists unchanged");

        h.app.run("parameters.change", json!({"name": "w", "expression": "25 mm"})).unwrap();
        h.frames(3);
        let d = h.app.params.as_ref().unwrap();
        assert!(h.app.session.model_revision() > model_rev);
        assert_eq!(d.lists, lists_before + 1, "editing a parameter invalidates and refreshes d.listed");
        assert_eq!(d.checks, checks_before + 1);
        assert!(d.listed.as_ref().unwrap().1.iter().any(|r| r.name == "w" && r.expression == "25 mm"));

        // Switching to another document that happens to sit at the same numeric model_revision must
        // still invalidate and refresh d.listed.
        let target_model_rev = h.app.session.model_revision();
        let mut other_doc = solidcraft_engine::doc::Document::default();
        other_doc.add_user_param("other_p", "99 mm", None, None).unwrap();
        let mut other = solidcraft_engine::Session::new(other_doc);
        while other.model_revision() < target_model_rev {
            let next = format!("{} mm", 99 + other.model_revision());
            other.execute("parameters.change", &json!({"name": "other_p", "expression": next})).unwrap();
        }
        assert_eq!(other.model_revision(), target_model_rev);
        assert_ne!(other.document_id, h.app.session.document_id);
        h.app.session = other;
        h.frames(3);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.lists, lists_before + 2, "switching documents refreshes even at equal model_revision");
        assert!(d.listed.as_ref().unwrap().1.iter().any(|r| r.name == "other_p"));
        assert!(!d.listed.as_ref().unwrap().1.iter().any(|r| r.name == "w"));
    }

    /// #28252: editing an expression across unchanged frames (and view-only updates) evaluates
    /// `expr.evaluate` once per `(document_id, model_revision, unit, expr_text)`.
    #[test]
    fn editing_expression_across_unchanged_frames_evaluates_once() {
        let mut h = live_dialog();
        assert_eq!(h.app.params.as_ref().unwrap().edit_checks, 0);
        escape_type(&mut h, "param:w", "w + 5 mm");
        h.frames(30);
        assert_eq!(h.app.params.as_ref().unwrap().edit_checks, 1, "unchanged frames while editing evaluate once");

        h.app.run("browser.visibility", json!({"items": ["Body1"], "visible": false})).unwrap();
        h.frames(5);
        assert_eq!(h.app.params.as_ref().unwrap().edit_checks, 1, "visibility toggle does not re-evaluate edited expression");

        h.run(&json!([{"key": "A", "cmd": true}, {"text": "w + 10 mm"}])).unwrap();
        h.frames(10);
        assert_eq!(h.app.params.as_ref().unwrap().edit_checks, 2, "changing expression text evaluates once for the new text");

        let mut h = held_dialog();
        hold(&mut h, "w", "30 mm");
        hold(&mut h, "h", "w * 2");
        let checks = h.app.params.as_ref().unwrap().edit_checks;
        assert!(checks >= 2);
        h.frames(20);
        assert_eq!(h.app.params.as_ref().unwrap().edit_checks, checks, "held edits do not re-evaluate across unchanged frames");
    }

    /// #25750: a comment cell clips a long comment; resting the pointer on it shows all of it.
    #[test]
    fn resting_on_a_comment_cell_shows_the_whole_comment() {
        let long = "bore for the left bearing, ream after printing and check against the shaft END";
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.app.run("parameters.add", json!({"name":"w","expression":"1 mm"})).unwrap();
        h.app.run("parameters.comment", json!({"name":"w","comment":long})).unwrap();
        h.app.start("parameters.change");
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(6);
        let cell = crate::scenario::handle_at("param:comment:w").unwrap();
        let shown = |h: &crate::scenario::Harness| {
            h.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == long && !t.galley.elided)).count()
        };
        assert_eq!(shown(&h), 0, "the cell itself clips it");
        h.frame_with(vec![egui::Event::PointerMoved(cell - egui::vec2(20.0, 0.0))]);
        h.frames(120);
        assert_eq!(shown(&h), 1, "the tooltip has it whole");
    }

    /// #8551 review: a long name in User cannot shift its Expression column relative to Favorites.
    #[test]
    fn parameter_bands_share_the_same_columns_and_have_distinct_row_keys() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.app.run("parameters.add", json!({"name":"w","expression":"1 mm","favorite":true})).unwrap();
        h.app.run("parameters.add", json!({"name":"Driver_MountHole_to_Cover_Shared_Base_Layout_Angle","expression":"8 deg"})).unwrap();
        h.app.start("parameters.change");
        h.frames(6);
        let named = crate::scenario::handle_at("param:Driver_MountHole_to_Cover_Shared_Base_Layout_Angle").unwrap();
        let w_in_groups = crate::scenario::handle_at("param:w").unwrap();
        assert!((w_in_groups.x - named.x).abs() < 1.0, "all bands share their expression column");
        assert!(crate::scenario::rect_of("dialog:table:parameters:user:w").is_some());
        assert_eq!(crate::scenario::rects("dialog:column:parameters:").iter().filter(|(key, _)| key.ends_with(":Name")).count(), 1);
        h.step(&json!({"click":{"handle":"params:view:favorites"}})).unwrap();
        h.frames(4);
        let fav = crate::scenario::handle_at("param:favorite:w").unwrap();
        assert!((fav.x - named.x).abs() < 1.0, "Favorites tab shares the same expression column alignment");
        assert!(crate::scenario::rect_of("dialog:table:parameters:fav:w").is_some());
        assert!(crate::scenario::rect_of("dialog:table:parameters:user:w").is_none(), "Favorites tab lists only key rows");
    }

    #[test]
    fn named_user_groups_show_empty_groups_and_each_favorite_once() {
        let rows = [
            Row { name: "width".into(), source: "user".into(), user_group: Some(10), ..Default::default() },
            Row { name: "tag".into(), source: "user".into(), user_group: Some(10), favorite: true, ..Default::default() },
            Row { name: "depth".into(), source: "user".into(), user_group: Some(10), ..Default::default() },
            Row { name: "height".into(), source: "user".into(), ..Default::default() },
        ];
        let groups = [
            solidcraft_engine::doc::UserParameterGroup { id: 10, name: "Favorites".into(), parent: None, namespace: false },
            solidcraft_engine::doc::UserParameterGroup { id: 11, name: "Empty".into(), parent: None, namespace: false },
        ];
        let visible: Vec<_> = rows.iter().collect();
        let sections = sections(&visible, ui_kit::Sort::Listed);
        let bands = named_bands(&sections, &groups, false, None);
        assert_eq!(bands.iter().map(|band| band.key.as_str()).collect::<Vec<_>>(), ["fav", "user", "user-group:10", "user-group:11"]);
        assert_eq!(bands[0].rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["tag"]);
        assert_eq!(bands[1].rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["height"]);
        assert_eq!(bands[2].rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["width", "depth"]);
        assert!(bands[3].rows.is_empty());
        assert_eq!(named_bands(&sections, &groups, true, None).len(), 3);
        let sorted = super::sections(&visible, ui_kit::Sort::Ascending);
        assert_eq!(named_bands(&sorted, &groups, false, None)[2].rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["depth", "width"]);
    }

    #[test]
    fn native_group_prompt_requires_explicit_namespace_opt_in() {
        let mut h = redesign_model();
        h.step(&json!({"click":{"handle":"params:user-group:create"}})).unwrap();
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().group_name.is_some());
        escape_key(&mut h, true);
        escape_key(&mut h, false);
        h.frames(4);
        assert!(h.app.params.as_ref().expect("only the prompt closes").group_name.is_none());
        assert!(h.app.session.doc.user_parameter_groups.groups().is_empty());
        for (name, namespace) in [("Original group", false), ("servo", true)] {
            h.step(&json!({"click":{"handle":"params:user-group:create"}})).unwrap();
            h.frames(4);
            h.step(&json!({"text":name})).unwrap();
            if namespace {
                h.step(&json!({"click":{"handle":"params:user-group:namespace"}})).unwrap();
            }
            h.frames(3);
            h.step(&json!({"key":"Enter"})).unwrap();
            h.frames(4);
            let groups = h.app.session.doc.user_parameter_groups.groups();
            let group = groups.iter().find(|g| g.name == name).unwrap_or_else(|| panic!("expected {name} in {groups:?}"));
            assert_eq!(group.namespace, namespace);
            assert!(group.parent.is_none());
            assert!(crate::scenario::handle_at(&format!("params:user-group:{}", group.id)).is_some());
        }
    }

    #[test]
    fn nested_parameter_group_creation_filter_and_collapse_share_the_same_tree() {
        let mut h = redesign_model();
        let root = h.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.group.create", json!({"name":"pcb","namespace":true})).unwrap();
        let child = h.app.run("parameters.group.create", json!({"name":"mounting","parent":root})).unwrap()["group"]["id"].as_u64().unwrap();
        h.frames(5);
        let header = format!("params:user-group:{root}");
        let count = format!("dialog:table:parameters:group:user-group:{child}:count");
        assert_eq!(crate::scenario::count_of(&count), Some(0.0));
        h.run(&json!([
            {"click":{"handle":format!("dialog:table:user-group:{child}:add")}},
            {"text":"hole"}, {"key":"Enter"}, {"text":"2 mm"}, {"key":"Enter"}
        ]))
        .unwrap();
        h.frames(5);
        let key = "servo.mounting.hole";
        assert_eq!(h.app.session.doc.user_parameter_groups.membership(key), Some(child));
        assert_eq!(crate::scenario::count_of(&count), Some(1.0));
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.param(key).is_none());
        h.app.run("edit.redo", json!({})).unwrap();
        h.frames(5);
        let dialog = h.app.params.as_ref().unwrap();
        let all = &dialog.listed.as_ref().unwrap().1;
        let visible: Vec<_> = all.iter().filter(|r| r.matches("hole")).collect();
        let sections = sections(&visible, ui_kit::Sort::Ascending);
        let bands = named_bands(&sections, &dialog.user_groups, true, None);
        assert_eq!(bands.len(), 4);
        assert_eq!(bands[2].label, "servo.");
        assert_eq!(bands[3].depth, 1);
        assert_eq!(bands[3].rows[0].name, key);
        h.step(&json!({"click":{"handle":header}})).unwrap();
        h.frames(4);
        let dialog = h.app.params.as_ref().unwrap();
        assert_eq!(dialog.bands.get(&format!("user-group:{root}")), Some(&false));
        assert!(crate::scenario::count_of(&count).is_none());
        h.step(&json!({"click":{"handle":header}})).unwrap();
        h.frames(4);
        assert_eq!(crate::scenario::count_of(&count), Some(1.0));
        h.app.run("parameters.favorite", json!({"name":key,"favorite":true})).unwrap();
        h.frames(5);
        let mut d = h.app.params.take().unwrap();
        d.redesign.selected.insert(key.into());
        let listed = d.listed.as_ref().unwrap().1.clone();
        redesign::run_group_action(&mut h.app, &mut d, &listed, "parameters.group.rename", json!({"group":child,"name":"drill","parent":null}));
        assert!(d.error.is_none());
        assert!(d.redesign.selected.contains("drill.hole"));
        assert!(h.app.session.doc.favorites.contains("drill.hole"));
        assert_eq!(draft_name(&h.app, Some(child), "pitch"), "drill.pitch");
    }

    #[test]
    fn parameter_group_add_is_atomic_including_undo_and_redo() {
        let mut h = redesign_model();
        let group = h.app.run("parameters.group.create", json!({"name":"Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
        h.frames(5);
        for (target, name, expr) in [("user".to_string(), "span", "20 mm"), (format!("user-group:{group}"), "depth", "span * 2")] {
            h.run(&json!([
                {"click":{"handle":format!("dialog:table:{target}:add")}},
                {"text":name}, {"key":"Enter"}, {"text":expr}, {"key":"Enter"}
            ]))
            .unwrap();
            h.frames(4);
            let expected = (name == "depth").then_some(group);
            assert_eq!(h.app.session.doc.param(name).unwrap().expr, expr);
            assert_eq!(h.app.session.doc.user_parameter_groups.membership(name), expected);
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(h.app.session.doc.param(name).is_none());
            assert_eq!(h.app.session.doc.user_parameter_groups.membership(name), None);
            h.app.run("edit.redo", json!({})).unwrap();
            assert_eq!(h.app.session.doc.param(name).unwrap().expr, expr);
            assert_eq!(h.app.session.doc.user_parameter_groups.membership(name), expected);
            h.frames(4);
        }
        let mut d = h.app.params.take().unwrap();
        d.new_name = "span".into();
        d.new_expr = "1 mm".into();
        assert!(add_parameter(&mut h.app, &d, "mm").is_err());
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("span"), None);
        d.new_name = "orphan".into();
        d.new_group = Some(u64::MAX);
        assert!(add_parameter(&mut h.app, &d, "mm").is_err());
        assert!(h.app.session.doc.param("orphan").is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.param("depth").is_none(), "neither failed batch entered history");
    }

    #[test]
    fn namespace_actions_wait_for_changes_and_protect_unfinished_add_rows() {
        let mut h = redesign_model();
        let id = h.app.run("parameters.group.create", json!({"name":"servo","namespace":true})).unwrap()["group"]["id"].as_u64().unwrap();
        let mut d = h.app.params.take().unwrap();
        let ctx = egui::Context::default();
        let _ = redesign::listed(&mut h.app, &mut d);
        let input = &h.app.session.doc.features[0].param_names[0];
        assert!(redesign::validate_name(&h.app, input, "servo.depth", false).is_err());
        d.adding = true;
        d.new_name = "servo.gap".into();
        d.group_action = Some(("parameters.group.rename", json!({"group":id,"name":"motor"})));
        d.applying.insert("servo.width".into(), "2 mm".into());
        finish_group_action(&mut h.app, &ctx, &mut d, &[]);
        assert!(d.group_action.is_some());
        assert_eq!(h.app.session.doc.user_parameter_groups.group(id).unwrap().name, "servo");
        d.applying.clear();
        finish_group_action(&mut h.app, &ctx, &mut d, &[]);
        assert_eq!(h.app.session.doc.user_parameter_groups.group(id).unwrap().name, "motor");
        assert_eq!(d.new_name, "motor.gap");
        d.new_group = Some(id);
        d.adding = true;
        d.new_expr = "motor.width +".into();
        d.new_comment = "keep".into();
        redesign::run_group_action(&mut h.app, &mut d, &[], "parameters.group.delete", json!({"group":id}));
        assert!(h.app.session.doc.user_parameter_groups.group(id).is_ok());
        assert!(d.new_refused.is_some());
        h.app.run("parameters.group.delete", json!({"group":id})).unwrap();
        redesign::listed(&mut h.app, &mut d);
        assert_eq!(d.new_expr, "motor.width +");
        assert_eq!(d.new_comment, "keep");
    }

    #[test]
    fn grouped_text_draft_and_paste_use_their_destination() {
        let mut h = redesign_model();
        let id = h.app.run("parameters.group.create", json!({"name":"Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
        let mut d = h.app.params.take().unwrap();
        d.new_group = Some(id);
        d.adding = true;
        d.new_name = "tag".into();
        d.new_expr = "Servo".into();
        d.new_unit = UNITS.iter().position(|u| *u == "text").unwrap();
        assert!(commit_pending(&mut h.app, &mut d, &[], true, ui_kit::Action::Ok));
        assert_eq!(h.app.session.doc.text_param("tag").unwrap().text, "Servo");
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("tag"), Some(id));
        let edits = [(NAME, "pitch"), (UNIT, "mm"), (EXPRESSION, "8 mm")]
            .into_iter()
            .map(|(col, text)| ui_kit::Edit::Set { row: ui_kit::RowRef::New(0), col, text: text.into() })
            .collect();
        apply_grid(&mut h.app, &h.ctx, &mut d, &[], &format!("user-group:{id}"), ui_kit::GridOutput { edits, ..Default::default() });
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("pitch"), Some(id));
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.param("pitch").is_none());
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("tag"), Some(id));
    }

    #[test]
    fn user_group_header_keeps_its_collapse_state_after_rename() {
        let mut h = redesign_model();
        h.app.run("parameters.add", json!({"name": "span", "expression": "20 mm"})).unwrap();
        let group = h.app.run("parameters.group.create", json!({"name": "Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.group.assign", json!({"name": "span", "group": group})).unwrap();
        h.frames(4);
        let key = format!("user-group:{group}");
        let count = format!("dialog:table:parameters:group:{key}:count");
        assert_eq!(crate::scenario::count_of(&count), Some(1.0));
        h.step(&json!({"click": {"handle": format!("params:{key}")}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.params.as_ref().unwrap().bands.get(&key), Some(&false));
        h.app.run("parameters.group.rename", json!({"name": "PCB", "group": group})).unwrap();
        h.frames(3);
        let dialog = h.app.params.as_ref().unwrap();
        assert_eq!(dialog.user_groups[0].name, "PCB");
        assert_eq!(dialog.bands.get(&key), Some(&false));
    }

    #[test]
    fn one_table_has_ordered_counted_bands_that_collapse_independently() {
        let mut h = redesign_model();
        h.app.run("solid.box", json!({"length":40,"width":50,"height":60})).unwrap();
        h.app.run("parameters.add", json!({"name":"w","expression":"1 mm","favorite":true})).unwrap();
        h.app.run("parameters.add", json!({"name":"height","expression":"2 mm"})).unwrap();
        let group = h.app.run("parameters.group.create", json!({"name":"Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.group.assign", json!({"name":"height","group":group})).unwrap();
        h.frames(4);
        assert_eq!(crate::scenario::count_of("params:favorites:count"), Some(1.0));
        assert_eq!(crate::scenario::count_of("dialog:table:parameters:group:user:count"), Some(1.0));
        assert_eq!(crate::scenario::count_of(&format!("dialog:table:parameters:group:user-group:{group}:count")), Some(1.0));
        h.step(&json!({"click":{"handle":"dialog:table:parameters:group:user"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("param:w").is_none());
        assert!(crate::scenario::handle_at("param:height").is_some());
        h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
        h.frames(3);
        assert_eq!(crate::scenario::count_of("dialog:table:parameters:group:model:Box1:count"), Some(3.0));
        assert_eq!(crate::scenario::count_of("dialog:table:parameters:group:model:Box2:count"), Some(3.0));
        h.step(&json!({"click":{"handle":"dialog:table:parameters:group:model:Box1"}})).unwrap();
        h.frames(3);
        let row = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.iter().find(|r| r.group == "Box1").unwrap().name.clone();
        assert!(crate::scenario::handle_at(&format!("param:{row}")).is_some());
        h.app.params.as_mut().unwrap().filter = "w".into();
        h.frames(3);
        h.app.params.as_mut().unwrap().filter.clear();
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().bands["model:Box1"]);
        assert!(!h.app.params.as_ref().unwrap().bands["model:Box2"]);
        h.step(&json!({"click":{"handle":"params:view:named"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at("param:w").is_none(), "each band's state survives switching views");
        assert!(crate::scenario::handle_at("param:height").is_some());
    }

    #[test]
    fn model_groups_and_user_bands_fit_the_table_viewport() {
        for screen_width in [760, 900, 1100] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width": screen_width, "height": 1200}));
            h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
            h.app.run("solid.box", json!({"length": 40, "width": 50, "height": 60})).unwrap();
            h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
            h.app.run("parameters.favorite", json!({"name": "width", "favorite": true})).unwrap();
            h.app.start("parameters.change");
            h.frames(6);
            for filter in ["", "width", "Box1", "Box2"] {
                h.app.params.as_mut().unwrap().filter = filter.into();
                h.frames(6);
                let viewport = crate::scenario::rect_of("dialog:table:parameters:viewport").unwrap();
                let content = crate::scenario::count_of("dialog:table:parameters:content_width").unwrap();
                assert!(content <= f64::from(viewport.width().ceil()), "{filter} on {screen_width} screen: {content} outside {viewport:?}");
            }
        }
    }

    /// #5078: a long list scrolls in a bounded card; moving the card does not stretch it
    /// down to the bottom of the app. A short viewport still keeps the actions visible.
    #[test]
    fn a_long_parameter_list_keeps_its_height_when_moved() {
        for layout in ["floating", "docked"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.set", json!({"layout": layout}));
            h.call("ui.resize", json!({"width": 1600, "height": 1400}));
            for i in 0..60 {
                h.app.run("parameters.add", json!({"name": format!("p{i:02}"), "expression": "10 mm"})).unwrap();
            }
            h.step(&json!({"start": "parameters.change"})).unwrap();
            h.frames(6);
            let bounds = || crate::scenario::rect_of("dialog:header").unwrap().union(crate::scenario::rect_of("dialog:footer").unwrap());
            let before = bounds();
            let title = crate::scenario::handle_at("dialog:title").unwrap();
            h.step(&json!({"drag": [{"handle": "dialog:title"}, [title.x - 90.0, title.y + 120.0]]})).unwrap();
            h.frames(6);
            let moved = bounds();
            assert!((moved.top() - before.top() - 120.0).abs() < 2.0, "{layout}: the header moved: {before:?} -> {moved:?}");
            assert!((moved.height() - before.height()).abs() < 2.0, "{layout}: moving must preserve height: {before:?} -> {moved:?}");
            assert!(moved.bottom() < 1300.0, "{layout}: a long list must leave room below the card: {moved:?}");

            let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
            h.call("ui.scroll", json!({"x": viewport.center().x, "y": viewport.center().y, "delta": -100_000}));
            h.frames(40);
            let last = crate::scenario::handle_at("param:p59").unwrap();
            assert!(crate::scenario::rect_of("dialog:body:viewport").unwrap().contains(last), "{layout}: the last parameter remains reachable");
            assert!((bounds().height() - moved.height()).abs() < 2.0, "{layout}: scrolling must preserve height");

            h.call("ui.resize", json!({"width": 1600, "height": 600}));
            h.frames(6);
            let small = bounds();
            assert!(small.bottom() <= 600.0, "{layout}: the actions must remain on screen: {small:?}");
            assert!(small.contains(crate::scenario::handle_at("dialog:ok").unwrap()));
            assert!(crate::scenario::rect_of("dialog:body:viewport").unwrap().height() > 0.0);
        }
    }
    #[test]
    fn expanded_comment_opens_explicitly_wraps_and_saves_on_click_away() {
        let evidence = |h: &mut crate::scenario::Harness, name: &str| {
            let Some(directory) = std::env::var_os("SOLIDCRAFT_COMMENT_EVIDENCE") else { return };
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            crate::icons::clear_texture_cache(&h.ctx);
            let output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() }, |ui| {
                h.app.logic(ui.ctx());
                h.app.ui(ui);
            });
            let mut textures = std::collections::HashMap::from([(egui::TextureId::default(), h.ctx.fonts(|fonts| fonts.image()))]);
            crate::ui_kit::update_test_textures(&mut textures, &output.textures_delta);
            let dialog = crate::scenario::rect_of("dialog:header").unwrap().union(crate::scenario::rect_of("dialog:footer").unwrap());
            let dialog = crate::scenario::rect_of("param:comment:width:popup").map_or(dialog, |popup| dialog.union(popup));
            for (suffix, bounds) in [("", h.ctx.content_rect()), ("-dialog", dialog)] {
                let mut image = crate::ui_kit::test_raster(&h.ctx, output.shapes.clone(), h.ctx.pixels_per_point(), bounds, &textures);
                let background = solidcraft_theme::Tokens::get().dialog_body.to_array();
                for pixel in image.pixels_mut() {
                    let remaining = 1.0 - f32::from(pixel.0[3]) / 255.0;
                    for (dest, back) in pixel.0.iter_mut().zip(background) {
                        *dest = (f32::from(*dest) + f32::from(back) * remaining).round() as u8;
                    }
                }
                image.save(directory.join(format!("solidcraft-comment-{name}{suffix}.png"))).unwrap();
            }
        };
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        evidence(&mut h, "before");
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}, "shift":true})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none(), "Shift keeps the grid's selection gesture");
        h.step(&json!({"click":{"handle":"param:comment:width"}})).unwrap();
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none(), "ordinary editing stays compact");
        h.run(&json!([{"key":"A","cmd":true}, {"text":"Pending inline comment"}])).unwrap();
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        let popup = crate::scenario::rect_of("param:comment:width:popup").unwrap();
        let tokens = solidcraft_theme::Tokens::get();
        let font = egui::FontId::monospace(tokens.font_label);
        let width = h.ctx.fonts_mut(|fonts| fonts.layout_no_wrap("M".repeat(30), font.clone(), tokens.form_ink)).size().x;
        let line_height = h.ctx.fonts_mut(|fonts| fonts.row_height(&font));
        assert!(popup.width() >= width, "expanded comment fits thirty characters: {popup:?}");
        assert!(popup.height() >= line_height * 5.0, "expanded comment shows five lines: {popup:?}");
        assert!(h.ctx.content_rect().contains_rect(popup), "popup stays within the window: {popup:?}");
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, "Saved comment", "opening does not prematurely save the inline draft");
        assert_eq!(h.app.params.as_ref().unwrap().comments.get("width").map(String::as_str), Some("Pending inline comment"));

        let long = "A longer comment with enough words to wrap across several visible rows while editing the parameter";
        h.run(&json!([{"key":"A","cmd":true}, {"text":long}])).unwrap();
        h.frames(2);
        evidence(&mut h, "after");
        assert!(
            h.shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.job.text == long && text.galley.rows.len() > 1)),
            "the expanded text wraps"
        );
        h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none());
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, long);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, "Saved comment", "the entire edit is one undoable command");
    }

    #[test]
    fn expanded_comment_paste_stays_single_line_and_enter_commits() {
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.app.synthetic.push(egui::Event::Paste("Mounting\r\n尺寸\n🙂\rClearance".into()));
        h.frame();
        let draft = h.app.params.as_ref().unwrap().comments.get("width").cloned().unwrap();
        assert_eq!(draft, "Mounting 尺寸 🙂 Clearance");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none());
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, draft);
        assert!(h.app.params.is_some(), "Enter finishes the field without closing Parameters");
    }

    /// #28413: the expanded comment field lies over the rows, so the first Escape closes only
    /// it. Its typing stays in the cell, still in edit, and Parameters stays open with its other
    /// drafts. The next Escape is the cell's: it closes Parameters and discards (#21003).
    #[test]
    fn expanded_comment_escape_closes_the_field_first_and_the_next_escape_closes_parameters() {
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        let before = escape_state(&h);
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        h.run(&json!([{"key":"A","cmd":true}, {"text":"Expanded pending comment"}])).unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().comments.get("width").map(String::as_str), Some("Expanded pending comment"));
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_some());
        let editor = h.ctx.memory(|m| m.focused()).unwrap();
        escape_key(&mut h, true);
        escape_key(&mut h, false);
        h.frames(2);
        assert!(h.app.params.is_some(), "the expanded field owns the first Escape");
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none(), "the first Escape closes the expanded field");
        assert!(h.ctx.memory(|m| m.has_focus(editor)), "the cell stays in edit");
        assert_eq!(
            h.app.params.as_ref().unwrap().comments.get("width").map(String::as_str),
            Some("Expanded pending comment"),
            "the typing stays in the cell"
        );
        assert_eq!(escape_state(&h), before, "closing the expanded field saves nothing");
        escape_closed(&mut h, &before, "10 mm");
        h.frames(3);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none(), "reopening Parameters starts with the compact editor");
    }

    /// #28413: a long expression opens wide over the cells to its right while it is edited. The
    /// first Escape puts the field back into its column with its typing, and Parameters stays
    /// open; the next Escape closes Parameters and discards, as from any cell (#21003).
    #[test]
    fn wide_expression_escape_closes_the_field_first_and_the_next_escape_closes_parameters() {
        let long = "10 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm";
        let mut h = escape_dialog();
        let before = escape_state(&h);
        let cell = crate::scenario::rect_of("param:width").unwrap();
        escape_type(&mut h, "param:width", long);
        h.frames(2);
        let wide = crate::scenario::rect_of("param:width").unwrap();
        assert!(wide.width() > cell.width() * 1.5, "the edited formula opens wide: {wide:?} vs {cell:?}");
        assert_eq!(crate::expression_complete::open_state(&h.ctx), (false, false), "no suggestions are open to take the Escape");
        let editor = h.ctx.memory(|m| m.focused()).unwrap();
        escape_key(&mut h, true);
        escape_key(&mut h, false);
        h.frames(2);
        assert!(h.app.params.is_some(), "the wide field owns the first Escape");
        let compact = crate::scenario::rect_of("param:width").unwrap();
        assert!(compact.width() <= cell.width() + 0.5, "the first Escape puts the field back in its column: {compact:?} vs {cell:?}");
        assert!(h.ctx.memory(|m| m.has_focus(editor)), "the cell stays in edit");
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("width").map(String::as_str), Some(long), "the typing stays in the cell");
        assert_eq!(escape_state(&h), before, "closing the wide field applies nothing");
        escape_closed(&mut h, &before, "10 mm");
    }

    /// #28413 review: an Escape puts the wide field back in its column for that edit only. Once
    /// the edit ends, the next edit of the same cell opens wide again.
    #[test]
    fn a_wide_expression_closed_by_escape_opens_wide_again_in_the_next_edit() {
        let long = "10 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm + 1 mm";
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"width","expression":long})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        let cell = crate::scenario::rect_of("param:width").unwrap();
        h.step(&json!({"click":{"handle":"param:width"}})).unwrap();
        h.frames(2);
        let wide = crate::scenario::rect_of("param:width").unwrap();
        assert!(wide.width() > cell.width() * 1.5, "the edited formula opens wide: {wide:?} vs {cell:?}");
        escape_key(&mut h, true);
        escape_key(&mut h, false);
        h.frames(2);
        let compact = crate::scenario::rect_of("param:width").unwrap();
        assert!(h.app.params.is_some() && compact.width() <= cell.width() + 0.5, "Escape puts the field back in its column: {compact:?}");
        // Enter ends the edit; nothing was typed, so nothing is applied.
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.param("width").unwrap().expr, long);
        h.step(&json!({"click":{"handle":"param:width"}})).unwrap();
        h.frames(2);
        let again = crate::scenario::rect_of("param:width").unwrap();
        assert!(again.width() > cell.width() * 1.5, "the next edit opens wide again: {again:?} vs {cell:?}");
    }

    #[test]
    fn expanded_comment_scrolls_long_text_and_reopens_after_tab() {
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        let long = "A mounting clearance note with dimensions and installation details. ".repeat(40);
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        h.run(&json!([{"key":"A","cmd":true}, {"text":long}])).unwrap();
        h.frames(2);
        let (painted, text) = h
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == long && text.galley.rows.len() > 1 => Some((shape, text)),
                _ => None,
            })
            .unwrap();
        assert!(text.galley.size().y > painted.clip_rect.height(), "very long text scrolls within its editor");
        assert!(painted.clip_rect.height() < h.ctx.content_rect().height() / 2.0, "the editor leaves the dialog reachable");
        h.step(&json!({"key":"Tab"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none(), "Tab leaves the expanded editor");
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, long);
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_some());
        h.run(&json!([{"key":"A","cmd":true}, {"text":"Reopened"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, "Reopened");
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none());
    }

    #[test]
    fn expanded_comment_context_menu_keeps_draft_until_edit_finishes() {
        let mut h = escape_dialog();
        h.app.params.as_mut().unwrap().workbench.show_comments_col = true;
        h.frames(3);
        h.step(&json!({"click":{"handle":"param:comment:width:expand"}})).unwrap();
        h.frames(3);
        h.run(&json!([{"key":"A","cmd":true}, {"text":"Pending expanded comment"}])).unwrap();
        h.step(&json!({"click":{"handle":"param:comment:width:popup"},"button":"right"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("menu:text_select_all").is_some());
        h.step(&json!({"click":{"handle":"menu:text_select_all"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_some(), "the context menu returns to the expanded editor");
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, "Saved comment", "using the context menu does not commit the draft");
        h.run(&json!([{"text":"Replacement from menu selection"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.param("width").unwrap().comment, "Replacement from menu selection");
        assert!(crate::scenario::rect_of("param:comment:width:popup").is_none());
    }

    #[test]
    fn expanded_comment_draft_stays_in_row_until_click_away() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        h.step(&json!({"text":"width"})).unwrap();
        h.step(&json!({"click":{"handle":"param:new:expression"}})).unwrap();
        h.step(&json!({"text":"25 mm"})).unwrap();
        h.step(&json!({"click":{"handle":"param:new:comment:expand"}})).unwrap();
        h.frames(3);
        let popup = crate::scenario::rect_of("param:new:comment:popup").unwrap();
        let row = crate::scenario::rect_of("dialog:table:user:new").unwrap();
        let inside = egui::pos2(popup.center().x, popup.bottom() - 8.0);
        assert!(!row.contains(inside), "the click is below the compact draft row");
        assert!(h.app.session.doc.param("width").is_none(), "opening the expanded draft field stays in its row");
        h.step(&json!({"click":[inside.x, inside.y]})).unwrap();
        h.frames(2);
        assert!(h.app.session.doc.param("width").is_none(), "clicking inside the expanded editor keeps the parameter as a draft");
        h.step(&json!({"text":"Overall width"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
        h.frames(2);
        let parameter = h.app.session.doc.param("width").unwrap();
        assert_eq!(parameter.expr, "25 mm");
        assert_eq!(parameter.comment, "Overall width");
    }

    /// #9358: a formula longer than its column opens wide while it is edited, over the cells to
    /// its right, so all of it shows; Enter applies it and the field goes back into its column.
    /// A formula that fits stays in its cell.
    #[test]
    fn a_long_expression_opens_wide_while_edited_and_enter_applies_it() {
        let long = "width + width + width + width + width + width + width + width + width + width";
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name":"width","expression":"1 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"length","expression":long})).unwrap();
        h.step(&json!({"start":"parameters.change"})).unwrap();
        h.frames(3);
        let cell = crate::scenario::rect_of("param:length").unwrap();
        assert!(crate::scenario::rect_of("param:width").unwrap().width() <= cell.width() + 0.5);

        h.step(&json!({"click":{"handle":"param:length"}})).unwrap();
        h.frames(2);
        let wide = crate::scenario::rect_of("param:length").unwrap();
        assert!(wide.width() > cell.width() * 1.5, "the edited formula opens wide: {wide:?} vs {cell:?}");
        assert!((wide.left() - cell.left()).abs() < 1.0, "it opens from its own cell: {wide:?} vs {cell:?}");

        // The open field wraps, so the end of the text is Command+Down. Not Ctrl+End:
        // egui ignores that on macOS, and the typed tail would land where the click put the cursor.
        h.run(&json!([{"key":"ArrowDown","cmd":true,"ctrl":false}, {"text":" * 2"}, {"key":"Enter"}])).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.param("length").unwrap().expr, format!("{long} * 2"));
        let after = crate::scenario::rect_of("param:length").unwrap();
        assert!(after.width() <= cell.width() + 0.5, "applied, the field is back in its column: {after:?}");

        h.step(&json!({"click":{"handle":"param:width"}})).unwrap();
        h.frames(2);
        let short = crate::scenario::rect_of("param:width").unwrap();
        assert!(short.width() <= cell.width() + 0.5, "a formula that fits stays in its cell: {short:?} vs {cell:?}");
    }

    /// #25214: a driven dimension placed without a name is listed in the Dimensions view, and
    /// naming it there gives it a read-only parameter in one undo step. A blank, invalid or
    /// taken name leaves it unnamed, and listing it changes nothing in the design.
    #[test]
    fn unnamed_driven_dimension_is_listed_and_can_be_named() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]})).unwrap();
        h.app.run("sketch.constraint.coincident", json!({"a": "p1", "b": "origin"})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["l1"], "value": 30})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["l2"], "value": 40})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.start("parameters.change");
        h.frames(4);

        let all = rows(&mut h.app);
        let row = all.iter().find(|r| r.unnamed.is_some()).expect("the unnamed driven dimension is listed").clone();
        assert!(is_unnamed_key(&row.name) && row.read_only && !redesign::named(&row), "{row:?}");
        assert_eq!(row.group, "Sketch1");
        assert_eq!(row.unit, "mm");
        assert!((row.value.unwrap() - 50.0).abs() < 1e-6, "the 30 by 40 rectangle's diagonal: {:?}", row.value);
        assert!(row.measures.contains("Distance"), "{}", row.measures);
        assert_eq!(all.iter().filter(|r| r.unnamed.is_some()).count(), 1, "the driving dimensions are not listed as unnamed");

        for refused in ["", "  ", "1bad", "d99"] {
            assert!(redesign::validate_name(&h.app, &row.name, refused, true).is_err(), "{refused:?}");
        }
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let mut d = h.app.params.take().unwrap();
        d.redesign.start_name(&row, false);
        apply_grid(
            &mut h.app,
            &h.ctx,
            &mut d,
            &[&row],
            &row.group,
            ui_kit::GridOutput {
                edits: vec![ui_kit::Edit::Set { row: ui_kit::RowRef::Existing(row.name.clone()), col: NAME, text: "diag".into() }],
                ..Default::default()
            },
        );
        assert!(d.error.is_none(), "{:?}", d.error);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(h.app.session.doc.is_driven_param("diag"));
        let named = rows(&mut h.app);
        assert!(named.iter().all(|r| r.unnamed.is_none()), "nothing is left unnamed");
        let diag = named.iter().find(|r| r.name == "diag").expect("the name is listed");
        assert!(diag.read_only && diag.source == "driven" && redesign::named(diag));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(rows(&mut h.app).iter().any(|r| r.unnamed.is_some()), "undo leaves it unnamed and listed again");
    }

    /// #14426 + #21892: a named driven sketch dimension appears in Named (and moves to Dimensions
    /// if demoted to `dN`), keeps its Expression and Unit cells read-only under every column
    /// layout, reserves its name against renames/promotions, and renders read-only in Key view.
    #[test]
    fn driven_dimension_parameters_stay_read_only_across_named_and_dimensions_views() {
        use crate::ui_kit::GridSource as _;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1600, "height": 1200}));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 40]})).unwrap();
        h.app.run("sketch.constraint.coincident", json!({"a": "p1", "b": "origin"})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["l1"], "value": 30})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["l2"], "value": 40})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.start("parameters.change");
        h.frames(4);

        let all = rows(&mut h.app);
        let diag = all.iter().find(|r| r.name == "diag").expect("driven parameter listed").clone();
        assert_eq!(diag.source, "driven");
        assert!(diag.read_only);
        assert_eq!(diag.group, "Sketch1");
        assert!(diag.measures.contains("Distance"), "measures comes from the sketch constraint: {}", diag.measures);
        assert!(redesign::validate_name(&h.app, "d1", "diag", true).is_err(), "driven name is taken");

        let visible: Vec<&Row> = all.iter().collect();
        let shown = sections(&visible, ui_kit::Sort::Listed);
        assert!(shown.users.iter().any(|r| r.name == "diag"), "custom-named driven dimension belongs in Named");

        // Column remapping in Named (wide & narrow) and Dimensions keeps Expression and Unit read-only.
        for (view, narrow) in [(redesign::View::Named, false), (redesign::View::Named, true), (redesign::View::Dimensions, false)] {
            let mut d = ParamsDialog::new();
            d.redesign.view = view;
            d.redesign.narrow = narrow;
            let cols = redesign::column_order(&d);
            let columns = redesign::columns(120.0, 60.0, cols, 0);
            let row_slice = [&diag];
            let grid = ParamGrid {
                app: &mut h.app,
                d: &mut d,
                rows: &row_slice,
                salt: "user",
                columns: &columns,
                right: 800.0,
                live: Default::default(),
                cols,
                tree: None,
            };
            let expr_col = cols.iter().position(|c| *c == EXPRESSION).unwrap();
            assert_eq!(grid.kind(0, expr_col), Some(ui_kit::CellKind::ReadOnly));
            if let Some(unit_col) = cols.iter().position(|c| *c == UNIT) {
                assert_eq!(grid.kind(0, unit_col), Some(ui_kit::CellKind::ReadOnly));
            }
        }

        // Expression edits are ignored; comment edits still apply cleanly.
        let mut d = h.app.params.take().unwrap();
        apply_grid(
            &mut h.app,
            &h.ctx,
            &mut d,
            &[&diag],
            "user",
            ui_kit::GridOutput {
                edits: vec![
                    ui_kit::Edit::Set { row: ui_kit::RowRef::Existing("diag".into()), col: EXPRESSION, text: "99 mm".into() },
                    ui_kit::Edit::Set { row: ui_kit::RowRef::Existing("diag".into()), col: COMMENT, text: "diagonal".into() },
                ],
                ..Default::default()
            },
        );
        assert!(d.error.is_none(), "{:?}", d.error);
        assert_eq!(h.app.session.doc.param_comments.get("diag").map(String::as_str), Some("diagonal"));
        h.app.params = Some(d);

        // Starring a driven dimension puts it in Key parameters and compact mode keeps it read-only.
        h.app.run("parameters.favorite", json!({"name": "diag", "favorite": true})).unwrap();
        h.frames(4);
        h.step(&json!({"click": {"handle": "params:key:toggle"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::rect_of("params:key:diag").is_some(), "compact Key view shows the driven parameter");
        assert!(crate::scenario::rect_of("params:key:slider:diag").is_none(), "read-only driven parameter has no slider");
        assert!(!h.app.params.as_ref().unwrap().redesign.compact.as_ref().unwrap().contains_key("diag"));

        // Demoting a driven dimension moves it to Dimensions under its owning sketch group.
        let mut d = h.app.params.take().unwrap();
        let all = rows(&mut h.app);
        let diag_row = all.iter().find(|r| r.name == "diag").unwrap();
        redesign::demote(&mut h.app, &mut d, diag_row, &all).unwrap();
        assert!(d.redesign.view == redesign::View::Dimensions);
        let after = rows(&mut h.app);
        let demoted = after.iter().find(|r| r.source == "driven").expect("demoted driven parameter");
        assert!(demoted.read_only && demoted.group == "Sketch1");
        let after_visible: Vec<&Row> = after.iter().collect();
        let after_sections = sections(&after_visible, ui_kit::Sort::Listed);
        assert!(after_sections.groups.iter().any(|(g, m)| *g == "Sketch1" && m.iter().any(|r| r.name == demoted.name)));
    }

    /// #24011: opening Fillet and focusing its default `2 mm` Radius box after a viewport click,
    /// and changing selection/visibility/active component without changing the document, must not
    /// rebuild the full parameter completion list.
    #[test]
    fn fillet_pick_and_view_changes_do_not_rebuild_parameter_completions() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "wall", "expression": "3 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"})).unwrap();
        h.app.run("component.create", json!({"name": "Sub"})).unwrap();
        h.settle();
        let _ = publish_count::take();

        // Open Fillet (whose Radius box holds `2 mm`) and pick an edge via a real viewport click.
        h.step(&json!({"start": "solid.fillet"})).unwrap();
        h.settle();
        h.step(&json!({"click": {"world": [20.0, 0.0, 20.0]}})).unwrap();
        h.frames(3);
        let picked = h.app.dialog.as_ref().map_or(0, |d| d.inputs.first().map_or(0, |i| i.items.len()));
        assert_eq!(picked, 1, "viewport click must pick the top-front edge for Fillet");
        assert_eq!(
            publish_count::take(),
            0,
            "picking an edge for Fillet and focusing its default `2 mm` Radius box must not rebuild parameter completions"
        );

        // Moving the caret inside an existing expression (`2 * i |` -> Left exposes `i`, which is
        // not a registered unit) on a cold cache must populate completions before dialogs run so
        // next-frame Tab accepts `inner` and produces the valid expression `2 * inner `.
        h.app.run("parameters.add", json!({"name": "inner", "expression": "4 mm"})).unwrap();
        if let Some(d) = h.app.dialog.as_mut() {
            if let crate::dialogs::Kind::Fillet { radius, .. } = &mut d.kind {
                *radius = "2 * i ".to_string();
            }
            d.restore_value_focus = true;
        }
        h.frames(2);
        h.step(&json!({"key": "End"})).unwrap();
        h.ctx.data_mut(|d| d.remove_temp::<Cache>(cache_id()));
        let _ = publish_count::take();
        h.step(&json!({"key": "ArrowLeft"})).unwrap();
        assert_eq!(publish_count::take(), 1, "caret movement inside a focused expression builds completions on a cold cache");
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(1);
        let after_caret = h.app.dialog.as_ref().and_then(|d| match &d.kind {
            crate::dialogs::Kind::Fillet { radius, .. } => Some(radius.clone()),
            _ => None,
        });
        assert_eq!(after_caret.as_deref(), Some("2 * inner "), "next-frame Tab after ArrowLeft on a cold cache must accept `inner`");

        // Reset the cache and verify typing a prefix into a cold-cache Radius box and pressing Tab
        // on the very next frame completes `wall` (no dropped first completion on cold cache, #24011).
        h.ctx.data_mut(|d| d.remove_temp::<Cache>(cache_id()));
        if let Some(d) = h.app.dialog.as_mut() {
            if let crate::dialogs::Kind::Fillet { radius, .. } = &mut d.kind {
                radius.clear();
            }
            d.restore_value_focus = true;
        }
        h.frames(2);
        let _ = publish_count::take();
        h.step(&json!({"text": "wa"})).unwrap();
        assert_eq!(publish_count::take(), 1, "typing an identifier builds completions once");
        assert!(suggestions(&h.ctx, "wa").iter().any(|s| s.text == "wall"));
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(1);
        let radius = h.app.dialog.as_ref().and_then(|d| match &d.kind {
            crate::dialogs::Kind::Fillet { radius, .. } => Some(radius.as_str()),
            _ => None,
        });
        assert_eq!(radius, Some("wall"), "next-frame Tab must accept the first completion even from a cold cache");

        // Bumping session.revision via active component / visibility changes must keep the cached list.
        h.app.run("component.activate", json!({"component": "Sub"})).unwrap();
        h.frames(3);
        h.app.run("browser.visibility", json!({"items": ["Block"], "visible": false})).unwrap();
        h.frames(3);
        assert_eq!(publish_count::take(), 0, "activation and visibility changes must not invalidate the parameter completion cache");

        // Changing the document's parameters must invalidate the cache on the next completion request.
        h.app.run("parameters.add", json!({"name": "width_new", "expression": "5 mm"})).unwrap();
        h.frames(3);
        assert_eq!(publish_count::take(), 1, "document edit invalidates completion cache for an active query");
        assert!(suggestions(&h.ctx, "width_n").iter().any(|s| s.text == "width_new"));
    }

    /// #28157: clearing an existing parameter's Expression cell while typing or committing must
    /// not error with `expression: empty expression`; it keeps the parameter's current expression.
    #[test]
    fn clearing_parameter_expression_does_not_error_and_keeps_current_value() {
        for live in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.parameters_apply_live = live;
            h.app.run("parameters.add", json!({"name": "width", "expression": "25 mm"})).unwrap();
            h.step(&json!({"start": "parameters.change"})).unwrap();
            h.frames(3);

            // Start editing `width`'s Expression cell, type a previewed value, then clear it.
            let cell = crate::scenario::rect_of("param:width").expect("param:width cell rect");
            h.step(&json!({"click": [cell.center().x, cell.center().y]})).unwrap();
            h.frames(2);
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": "50 mm"})).unwrap();
            h.frames(2);
            if live {
                assert_eq!(
                    h.app.params.as_ref().unwrap().preview.as_ref().map(|(n, e)| (n.as_str(), e.as_str())),
                    Some(("width", "50 mm")),
                    "live mode previews typed valid value"
                );
            }
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"key": "Backspace"})).unwrap();
            h.frames(2);
            assert!(
                h.app.params.as_ref().unwrap().error.is_none(),
                "live={live}: clearing expression while typing must not set dialog error: {:?}",
                h.app.params.as_ref().unwrap().error
            );
            assert!(h.app.params.as_ref().unwrap().preview.is_none(), "live={live}: clearing expression must discard any stale live preview");

            // Pressing Enter on the emptied cell keeps the current expression without error.
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            let d = h.app.params.as_ref().unwrap();
            assert!(d.error.is_none(), "live={live}: committing cleared expression must not error: {:?}", d.error);
            assert!(!d.editing.contains_key("width"), "live={live}: cleared expression must not remain as an empty draft");
            let current = rows(&mut h.app).into_iter().find(|r| r.name == "width").expect("width row");
            assert_eq!(current.expression, "25 mm", "live={live}: parameter keeps its prior expression");

            // Text parameters still accept clearing to empty text in both live and held modes.
            h.app.run("parameters.add", json!({"name": "label", "expression": "hello", "unit": "text"})).unwrap();
            h.frames(3);
            let label_cell = crate::scenario::rect_of("param:label").expect("param:label cell rect");
            h.step(&json!({"click": [label_cell.center().x, label_cell.center().y]})).unwrap();
            h.frames(2);
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"key": "Backspace"})).unwrap();
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            if !live {
                let all = rows(&mut h.app);
                let mut d = h.app.params.take().unwrap();
                assert!(apply_held(&mut h.app, &mut d, &all), "held mode applies cleared text parameter");
                h.app.params = Some(d);
            }
            let label = rows(&mut h.app).into_iter().find(|r| r.name == "label").expect("label row");
            assert_eq!(label.text.as_deref(), Some(""), "live={live}: text parameter can still be cleared to empty text");

            // Also verify switching views while a cell is cleared does not error or block switching.
            let cell = crate::scenario::rect_of("param:width").expect("param:width cell rect");
            h.step(&json!({"click": [cell.center().x, cell.center().y]})).unwrap();
            h.frames(2);
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"key": "Backspace"})).unwrap();
            h.frames(2);
            let all = rows(&mut h.app);
            let mut d = h.app.params.take().unwrap();
            let switched = redesign::finish_view_edit(&mut h.app, &h.ctx, &mut d, &all);
            assert!(switched, "live={live}: switching views with cleared expression must succeed");
            assert!(d.error.is_none(), "live={live}: switching views with cleared expression must not error: {:?}", d.error);
            assert!(!d.editing.contains_key("width"), "live={live}: switching views drops empty draft");
            h.app.params = Some(d);
        }
    }

    #[test]
    fn pasting_rows_into_a_custom_group_assigns_them_in_one_undo_step() {
        let mut h = crate::scenario::Harness::new();
        let id = h.app.run("parameters.group.create", json!({"name": "Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
        let mut d = ParamsDialog::new();
        let edits = [(NAME, "pitch"), (UNIT, "mm"), (EXPRESSION, "8 mm")]
            .into_iter()
            .map(|(col, text)| ui_kit::Edit::Set { row: ui_kit::RowRef::New(0), col, text: text.into() })
            .collect();
        apply_grid(&mut h.app, &h.ctx, &mut d, &[], &format!("user-group:{id}"), ui_kit::GridOutput { edits, ..Default::default() });
        assert!(d.error.is_none(), "{:?}", d.error);
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("pitch"), Some(id));
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.param("pitch").is_none());
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("pitch"), None);
    }

    #[test]
    fn group_destination_menus_keep_user_group_names_literal_in_german() {
        fn texts_in(shapes: &[egui::epaint::ClippedShape], rect: egui::Rect) -> Vec<String> {
            fn collect(shape: &egui::Shape, rect: egui::Rect, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(text) if rect.contains(text.pos) => out.push(text.galley.text().to_owned()),
                    egui::Shape::Vec(children) => {
                        for child in children {
                            collect(child, rect, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for clipped in shapes {
                collect(&clipped.shape, rect, &mut out);
            }
            out
        }

        crate::i18n::install();
        let german_delete = solidcraft_ui_text::Locale::for_language("de").label("Delete").to_owned();
        assert_ne!(german_delete, "Delete", "the German catalog translates Delete");

        for (width, expect_narrow) in [(1200, false), (520, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.language = "de".into();
            h.call("ui.resize", json!({"width": width, "height": 900}));
            h.app.run("parameters.add", json!({"name": "width", "expression": "10 mm"})).unwrap();
            let group = h.app.run("parameters.group.create", json!({"name": "Delete"})).unwrap()["group"]["id"].as_u64().unwrap();
            h.app.start("parameters.change");
            h.frames(6);
            assert_eq!(h.app.params.as_ref().unwrap().redesign.narrow, expect_narrow, "width={width}");

            h.step(&json!({"click": {"handle": "param:menu:width"}})).unwrap();
            h.frames(3);
            let delete_rect = crate::scenario::rect_of("menu:delete").expect("delete menu row");
            let delete_texts = texts_in(&h.shapes, delete_rect);
            assert_eq!(
                delete_texts.last().map(String::as_str),
                Some(german_delete.as_str()),
                "width={width}: action row stays translated: {delete_texts:?}"
            );

            h.step(&json!({"click": {"handle": "menu:parameter-groups"}})).unwrap();
            h.frames(3);
            let group_rect = crate::scenario::rect_of(&format!("menu:assign-group:{group}")).expect("group destination row");
            let group_texts = texts_in(&h.shapes, group_rect);
            assert_eq!(group_texts.last().map(String::as_str), Some("Delete"), "width={width}: user group name must stay literal: {group_texts:?}");
            assert!(!group_texts.contains(&german_delete), "width={width}: user group name must not be translated: {group_texts:?}");
        }
    }

    #[test]
    fn group_move_menu_keeps_user_group_names_literal_in_german() {
        fn texts_in(shapes: &[egui::epaint::ClippedShape], rect: egui::Rect) -> Vec<String> {
            fn collect(shape: &egui::Shape, rect: egui::Rect, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Text(text) if rect.contains(text.pos) => out.push(text.galley.text().to_owned()),
                    egui::Shape::Vec(children) => {
                        for child in children {
                            collect(child, rect, out);
                        }
                    }
                    _ => {}
                }
            }
            let mut out = Vec::new();
            for clipped in shapes {
                collect(&clipped.shape, rect, &mut out);
            }
            out
        }

        crate::i18n::install();
        let german_delete = solidcraft_ui_text::Locale::for_language("de").label("Delete").to_owned();
        assert_ne!(german_delete, "Delete", "the German catalog translates Delete");

        for (width, expect_narrow) in [(1200, false), (520, true)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.language = "de".into();
            h.call("ui.resize", json!({"width": width, "height": 900}));
            let target = h.app.run("parameters.group.create", json!({"name": "Delete"})).unwrap()["group"]["id"].as_u64().unwrap();
            let source = h.app.run("parameters.group.create", json!({"name": "Mount"})).unwrap()["group"]["id"].as_u64().unwrap();
            h.app.start("parameters.change");
            h.frames(6);
            assert_eq!(h.app.params.as_ref().unwrap().redesign.narrow, expect_narrow, "width={width}");

            h.step(&json!({"click": {"handle": format!("params:user-group:{source}")}, "button": "right"})).unwrap();
            h.frames(3);
            h.step(&json!({"click": {"handle": "menu:parent"}})).unwrap();
            h.frames(3);
            let dest_rect = crate::scenario::rect_of(&format!("menu:parent:{target}")).expect("move destination row");
            let dest_texts = texts_in(&h.shapes, dest_rect);
            assert_eq!(dest_texts.last().map(String::as_str), Some("Delete"), "width={width}: move destination must stay literal: {dest_texts:?}");
            assert!(!dest_texts.contains(&german_delete), "width={width}: move destination must not be translated: {dest_texts:?}");
        }
    }

    #[test]
    fn refusing_draft_destination_change_expands_collapsed_ancestors() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1200, "height": 900}));
        let parent = h.app.run("parameters.group.create", json!({"name": "Outer"})).unwrap()["group"]["id"].as_u64().unwrap();
        let child = h.app.run("parameters.group.create", json!({"name": "Inner", "parent": parent})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.start("parameters.change");
        h.frames(4);

        // Hold an unfinished draft inside `Inner`, collapse `Outer`, then click Add parameter in User Parameters.
        {
            let d = h.app.params.as_mut().unwrap();
            d.adding = true;
            d.new_group = Some(child);
            d.new_name = "draft_gap".into();
            d.bands.insert(format!("user-group:{parent}"), false);
            d.bands.insert(format!("user-group:{child}"), false);
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.frames(3);

        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.new_group, Some(child), "existing draft destination must stay unchanged");
        assert_eq!(d.new_name, "draft_gap", "existing draft text must stay unchanged");
        assert_eq!(d.bands.get(&format!("user-group:{parent}")).copied(), Some(true), "collapsed parent ancestor must expand");
        assert_eq!(d.bands.get(&format!("user-group:{child}")).copied(), Some(true), "draft group must expand");
    }

    #[test]
    fn namespace_rename_rekeys_all_drafts_before_rewriting_literal_text() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1200, "height": 900}));
        let ns = h.app.run("parameters.group.create", json!({"name": "a", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "a.n", "expression": "10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "a.tag", "expression": "init", "unit": "text", "favorite": true})).unwrap();
        h.app.run("parameters.add", json!({"name": "a.note", "expression": "'N=' + number(a.n, 0)", "unit": "text"})).unwrap();
        h.app.run("parameters.add", json!({"name": "span", "expression": "a.n * 2", "favorite": true})).unwrap();
        h.app.start("parameters.change");
        h.frames(4);

        {
            let d = h.app.params.as_mut().unwrap();
            d.editing.insert("a.tag".into(), "a.n".into());
            d.applied.insert("a.tag".into(), ("a.n".into(), "a.n".into()));
            d.redesign.compact = Some(std::collections::BTreeMap::from([("a.tag".into(), "a.n".into()), ("span".into(), "a.n * 2".into())]));
            d.editing.insert("a.note".into(), "'Val ' + number(a.n, 0)".into());
            d.editing.insert("span".into(), "a.n + 1 mm".into());
        }

        // Rename namespace `a` -> `b` through the dialog's group-action path.
        h.step(&json!({"click": {"handle": format!("params:user-group:{ns}")}, "button": "right"})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "menu:rename"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:user-group:name"}})).unwrap();
        h.call("ui.key", json!({"key": "A", "cmd": true}));
        h.call("ui.text", json!({"text": "b"}));
        h.call("ui.key", json!({"key": "Enter"}));
        h.frames(4);

        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.editing.get("b.tag").map(String::as_str), Some("a.n"), "literal text draft must stay unchanged");
        assert_eq!(d.applied.get("b.tag"), Some(&("a.n".into(), "a.n".into())), "literal applied draft must stay unchanged");
        assert_eq!(
            d.redesign.compact.as_ref().and_then(|m| m.get("b.tag")).map(String::as_str),
            Some("a.n"),
            "literal compact original must stay unchanged"
        );
        assert_eq!(d.editing.get("b.note").map(String::as_str), Some("'Val ' + number(b.n, 0)"), "built text draft must rewrite");
        assert_eq!(d.editing.get("span").map(String::as_str), Some("b.n + 1 mm"), "numeric draft must rewrite");
        assert_eq!(
            d.redesign.compact.as_ref().and_then(|m| m.get("span")).map(String::as_str),
            Some("b.n * 2"),
            "numeric compact original must rewrite"
        );

        // Also verify in-flight `applying` drafts directly across a batch rename (`b` -> `c`).
        h.app.run("parameters.group.rename", json!({"group": ns, "name": "c"})).unwrap();
        let mut d = h.app.params.take().unwrap();
        d.adding = true;
        d.new_group = Some(ns);
        d.new_expr = "b.n +".into();
        d.redesign.anchor = Some("b.n".into());
        d.applying.insert("b.tag".into(), "b.n".into());
        d.applying.insert("b.note".into(), "'Val ' + number(b.n, 0)".into());
        d.applying.insert("span".into(), "b.n * 3".into());
        let pairs = vec![("b.n".into(), "c.n".into()), ("b.tag".into(), "c.tag".into()), ("b.note".into(), "c.note".into())];
        redesign::reconcile_renamed_drafts(&h.app, &mut d, &pairs, false);
        assert_eq!(d.new_expr, "c.n +");
        assert_eq!(d.redesign.anchor.as_deref(), Some("c.n"));
        d.new_unit = UNITS.iter().position(|u| *u == "text").unwrap();
        for (draft, expected) in [("b.n", "b.n"), ("'Label ' + b.n", "'Label ' + c.n")] {
            d.new_expr = draft.into();
            redesign::reconcile_renamed_drafts(&h.app, &mut d, &pairs, false);
            assert_eq!(d.new_expr, expected);
        }
        assert_eq!(d.applying.get("c.tag").map(String::as_str), Some("b.n"), "literal applying draft must stay unchanged");
        assert_eq!(d.applying.get("c.note").map(String::as_str), Some("'Val ' + number(c.n, 0)"), "built applying draft must rewrite");
        assert_eq!(d.applying.get("span").map(String::as_str), Some("c.n * 3"), "numeric applying draft must rewrite");
        h.app.params = Some(d);
    }

    #[test]
    fn namespace_rename_reconciles_qualified_bound_add_draft_and_preserves_bare_leaf() {
        let mut h = redesign_model();
        let ns = h.app.run("parameters.group.create", json!({"name": "a", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let mut d = h.app.params.take().unwrap();
        let _ = redesign::listed(&mut h.app, &mut d);

        // Explicitly qualified draft inside a bound namespace follows the parent rename.
        d.adding = true;
        d.new_group = Some(ns);
        d.new_name = "a.gap".into();
        d.new_expr = "5 mm".into();
        redesign::run_group_action(&mut h.app, &mut d, &[], "parameters.group.rename", json!({"group": ns, "name": "b"}));
        assert_eq!(d.new_name, "b.gap");
        add_parameter(&mut h.app, &d, "mm").unwrap();
        assert_eq!(h.app.session.doc.param("b.gap").unwrap().expr, "5 mm");

        // Bare leaf drafts stay bare and resolve against the renamed namespace on submit.
        let _ = redesign::listed(&mut h.app, &mut d);
        d.adding = true;
        d.new_group = Some(ns);
        d.new_name = "leaf".into();
        d.new_expr = "6 mm".into();
        redesign::run_group_action(&mut h.app, &mut d, &[], "parameters.group.rename", json!({"group": ns, "name": "c"}));
        assert_eq!(d.new_name, "leaf");
        assert_eq!(draft_name(&h.app, d.new_group, &d.new_name), "c.leaf");
        h.app.params = Some(d);
    }

    #[test]
    fn cancelling_group_prompt_while_busy_clears_queued_group_action() {
        for how in ["escape", "cancel", "close"] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.call("ui.resize", json!({"width": 1200, "height": 900}));
            let ns = h.app.run("parameters.group.create", json!({"name": "a", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
            h.app.run("parameters.add", json!({"name": "a.w", "expression": "10 mm"})).unwrap();
            h.app.start("parameters.change");
            h.frames(4);

            // Open the rename prompt, enter a new name, simulate an in-flight worker, and submit Save.
            h.step(&json!({"click": {"handle": format!("params:user-group:{ns}")}, "button": "right"})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": "menu:rename"}})).unwrap();
            h.frames(2);
            h.step(&json!({"click": {"handle": "params:user-group:name"}})).unwrap();
            h.call("ui.key", json!({"key": "A", "cmd": true}));
            h.call("ui.text", json!({"text": "b"}));
            let (job, hold) = crate::deferred::Deferred::held("parameters.change");
            h.app.deferred = Some(job);
            h.app.params.as_mut().unwrap().applying.insert("a.w".into(), "12 mm".into());
            h.call("ui.key", json!({"key": "Enter"}));
            h.frames(2);

            {
                let d = h.app.params.as_ref().unwrap();
                assert!(d.group_name.is_some(), "{how}: prompt stays open while worker is busy");
                assert!(d.group_action.is_some(), "{how}: rename action is queued");
            }

            match how {
                "escape" => {
                    h.call("ui.key", json!({"key": "Escape"}));
                }
                "cancel" => {
                    h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
                }
                _ => {
                    assert_eq!(how, "close");
                    h.step(&json!({"click": {"handle": "dialog:close"}})).unwrap();
                }
            }
            h.frames(2);

            {
                let d = h.app.params.as_mut().unwrap();
                assert!(d.group_name.is_none(), "{how}: prompt closes on cancel");
                assert!(d.group_action.is_none(), "{how}: queued action cleared on cancel");
                d.applying.clear();
            }
            h.app.deferred = None;
            drop(hold);
            h.frames(3);
            assert_eq!(
                h.app.session.doc.user_parameter_groups.group(ns).unwrap().name,
                "a",
                "{how}: cancelled rename must not execute once worker settles"
            );
        }
    }

    fn gen3_sheet() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("parameters.add", json!({"name": "wide", "expression": "25 mm", "unit": "mm", "favorite": true})).unwrap();
        h.app.run("parameters.add", json!({"name": "span", "expression": "wide + 2 mm", "unit": "mm"})).unwrap();
        h.app.start("parameters.change");
        h.frames(6);
        h
    }

    #[test]
    fn gen3_adaptive_right_bottom_hidden_inspector_and_900pt_budget() {
        use crate::scenario::{count_of, handle_at, rect_of};
        let mut h = gen3_sheet();
        assert_eq!(count_of("params:groups:count"), Some(2.0));
        assert_eq!(count_of("params:favorites:count"), Some(1.0));
        assert!(rect_of("params:wb:inspector").is_none(), "inspector stays hidden before explicit selection");
        let card = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).unwrap();
        assert!(card.width() <= 900.0, "default opening width must stay <= 900 pt: {card:?}");
        assert!(rect_of("dialog:column:parameters:Comment").is_none(), "Comment stays in Inspector at 880 pt so Name & Expression stay unclipped");
        assert!(rect_of("params:search:mode").is_some(), "Unified search mode selector is visible");
        assert!(rect_of("params:io:menu").is_some(), "Consolidated Import / Export menu is visible");
        assert!(rect_of("params:tree:reorder").is_none(), "Standalone Reorder button removed from toolbar");
        assert!(rect_of("params:tree:delete").is_none(), "Standalone Delete button removed from toolbar");

        // Selecting a row at default 880 pt opens the Right-docked inspector without exceeding 900 pt.
        h.step(&json!({"click": {"handle": "params:inspect:span"}})).unwrap();
        h.frames(5);
        let body = rect_of("dialog:body:viewport").unwrap();
        let inspector = rect_of("params:wb:inspector").unwrap();
        let sheet = rect_of("params:wb:sheet").unwrap();
        assert!(body.expand(2.0).contains_rect(inspector), "{body:?} {inspector:?}");
        assert!(inspector.left() >= sheet.right() - 1.0, "wide/880pt docks inspector on the Right: {sheet:?} vs {inspector:?}");
        assert!(rect_of("params:wb:inspector_slider").is_none(), "formula must not expose literal slider");
        assert!(rect_of("dialog:column:parameters:Comment").is_none(), "Comment stays in Right inspector at 880 pt");

        // Collapsible Properties drawer starts folded and reveals Copy Path when opened.
        assert!(rect_of("params:wb:copy_path").is_none(), "Properties drawer starts collapsed");
        h.step(&json!({"click": {"handle": "params:wb:properties_toggle"}})).unwrap();
        h.frames(3);
        assert!(rect_of("params:wb:copy_path").is_some(), "expanding Properties reveals Copy Path");
        h.step(&json!({"click": {"handle": "params:wb:properties_toggle"}})).unwrap();
        h.frames(3);

        // Editing Comment in inspector writes directly to document.
        h.run(&json!([{"click": {"handle": "params:wb:comment"}}, {"text": "plate span"}, {"key": "Enter"}])).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.param("span").unwrap().comment, "plate span");

        // Closing inspector releases space back to the table.
        h.step(&json!({"click": {"handle": "params:wb:close"}})).unwrap();
        h.frames(4);
        assert!(rect_of("params:wb:inspector").is_none());
        assert!(rect_of("dialog:column:parameters:Comment").is_none());

        // Selecting a literal parameter shows the literal numeric slider; resizing narrow docks Bottom.
        h.step(&json!({"click": {"handle": "param:name:wide"}})).unwrap();
        h.frames(22);
        assert!(rect_of("params:wb:inspector_slider").is_some());
        h.ctx.data_mut(|m| m.insert_persisted(egui::Id::unique("sc_params_width"), 520.0_f32));
        h.frames(5);
        let inspector_narrow = rect_of("params:wb:inspector").unwrap();
        let sheet_narrow = rect_of("params:wb:sheet").unwrap();
        assert!(
            inspector_narrow.top() >= sheet_narrow.bottom() - 1.0,
            "narrow width docks inspector on Bottom: {sheet_narrow:?} vs {inspector_narrow:?}"
        );

        // Switching to Favorites tab shows only favorites cleanly.
        h.step(&json!({"click": {"handle": "params:view:favorites"}})).unwrap();
        h.frames(3);
        assert!(handle_at("param:favorite:wide").is_some());
        assert!(rect_of("params:wb:inspector").is_none());
    }

    #[test]
    fn gen3_inspector_clickable_reads_and_used_by_navigate_and_expand_collapsed_groups() {
        use crate::scenario::{handle_at, rect_of};
        let mut h = gen3_sheet();
        let servo = h.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "servo.width", "expression": "25 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "servo.clearance", "expression": "1 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "mount_span", "expression": "servo.width + 2 * servo.clearance"})).unwrap();
        h.frames(4);

        // Collapse `servo.` so `servo.width` is hidden.
        h.step(&json!({"click": {"handle": format!("params:user-group:{servo}")}})).unwrap();
        h.frames(3);
        assert!(handle_at("param:servo.width").is_none());

        // Inspect `mount_span` and click its read-only dependency chip `servo.width`.
        h.step(&json!({"click": {"handle": "params:inspect:mount_span"}})).unwrap();
        h.frames(4);
        assert!(rect_of("params:wb:dep:servo.width").is_some());
        h.step(&json!({"click": {"handle": "params:wb:dep:servo.width"}})).unwrap();
        h.frames(4);
        assert!(handle_at("param:servo.width").is_some(), "clicking dependency chip auto-expands collapsed ancestor group");
        assert_eq!(h.app.params.as_ref().unwrap().workbench.inspected.as_deref(), Some("servo.width"));

        // Click `Used by` chip `mount_span` to navigate back.
        assert!(rect_of("params:wb:used_by:mount_span").is_some());
        h.step(&json!({"click": {"handle": "params:wb:used_by:mount_span"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.params.as_ref().unwrap().workbench.inspected.as_deref(), Some("mount_span"));
    }

    #[test]
    fn gen3_literal_slider_obeys_apply_and_undo() {
        let mut h = gen3_sheet();
        h.app.preferences.parameters_apply_live = false;
        h.frames(4);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": "params:inspect:wide"}})).unwrap();
        h.frames(4);
        h.step(&json!({"click": {"handle": "params:wb:inspector_slider"}})).unwrap();
        h.frames(3);
        let held = h.app.params.as_ref().unwrap().editing.get("wide").expect("held slider edit").clone();
        assert_ne!(held, "25 mm");
        assert_eq!(expression(&h, "wide"), "25 mm");
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"click": {"handle": "dialog:Apply"}})).unwrap();
        h.frames(3);
        assert_eq!(expression(&h, "wide"), held);
        assert_eq!(expression(&h, "span"), "wide + 2 mm");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(4);
        assert_eq!(expression(&h, "wide"), "25 mm");
    }

    #[test]
    fn gen3_quick_add_leaf_rename_duplicate_and_group_sibling_reorder() {
        let mut h = gen3_sheet();
        let g1 = h.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let g2 = h.app.run("parameters.group.create", json!({"name": "pcb", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.frames(5);

        // Inline group header `+` button opens the blank draft row inside `servo.`.
        h.step(&json!({"click": {"handle": format!("params:group:quick_add:{g1}")}})).unwrap();
        h.frames(4);
        h.run(&json!([{"text": "width"}, {"key": "Enter"}, {"text": "25 mm"}, {"key": "Enter"}])).unwrap();
        h.frames(4);
        assert!(h.app.session.doc.param("servo.width").is_some());
        h.app.params.as_mut().unwrap().clear_add();
        h.frames(3);

        // Duplicate `servo.width` via helper -> preserves namespace, expression, unit in one undo step.
        let all = rows(&mut h.app);
        let sw = all.iter().find(|r| r.name == "servo.width").unwrap().clone();
        let mut d = h.app.params.take().unwrap();
        params::actions::duplicate_parameter(&mut h.app, &mut d, &sw);
        assert!(d.error.is_none());
        assert!(h.app.session.doc.param("servo.width_copy").is_some());
        h.app.params = Some(d);
        h.frames(4);

        // Sibling group reorder via inline `…` menu -> `Move group up` on `pcb.` moves `pcb` before `servo`.
        h.step(&json!({"click": {"handle": format!("params:group:menu:{g2}")}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": format!("params:group:up:{g2}")}})).unwrap();
        h.frames(4);
        let order: Vec<_> = h.app.session.doc.user_parameter_groups.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(order, ["pcb", "servo"]);
        h.app.run("edit.undo", json!({})).unwrap();
        let order_after_undo: Vec<_> = h.app.session.doc.user_parameter_groups.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(order_after_undo, ["servo", "pcb"]);
    }

    #[test]
    fn gen3_global_tags_inspector_filter_and_or_and_manage() {
        use crate::scenario::{count_of, handle_at, rect_of};
        let mut h = gen3_sheet();
        h.app.run("parameters.tags.set", json!({"name": "wide", "tags": ["Mechanical", "Critical"]})).unwrap();
        h.app.run("parameters.tags.set", json!({"name": "span", "tags": ["Mechanical"]})).unwrap();
        h.frames(5);

        // Unified search bar replaces the standalone Tags dropdown.
        assert!(rect_of("params:search:mode").is_some());
        assert!(rect_of("params:tags:filter").is_none());

        // Search `t:critical` narrows to `wide`.
        h.app.params.as_mut().unwrap().filter = "t:critical".into();
        h.frames(4);
        assert_eq!(count_of("params:groups:count"), Some(1.0));
        assert!(handle_at("param:wide").is_some());
        assert!(handle_at("param:span").is_none());
        h.app.params.as_mut().unwrap().filter.clear();
        h.frames(4);

        // Multi-tag AND vs OR semantics.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.tag_filters.insert("mechanical".into());
            d.workbench.tag_filters.insert("critical".into());
            d.workbench.tag_match_all = true;
        }
        h.frames(4);
        assert_eq!(count_of("params:groups:count"), Some(1.0), "AND mode requires both Mechanical and Critical");
        h.step(&json!({"click": {"handle": "params:tags:mode"}})).unwrap();
        h.frames(4);
        assert_eq!(count_of("params:groups:count"), Some(2.0), "OR mode matches either Mechanical or Critical");
        h.app.params.as_mut().unwrap().workbench.tag_filters.clear();
        h.frames(4);

        // Inspector adds and removes a tag directly.
        h.step(&json!({"click": {"handle": "params:inspect:span"}})).unwrap();
        h.frames(4);
        h.run(&json!([{"click": {"handle": "params:wb:tag_input"}}, {"text": "Tolerance"}, {"key": "Enter"}])).unwrap();
        h.frames(4);
        assert_eq!(h.app.session.doc.parameter_tags.get("span"), &["Mechanical", "Tolerance"]);
        h.step(&json!({"click": {"handle": "params:tag:remove:span:Tolerance"}})).unwrap();
        h.frames(4);
        assert_eq!(h.app.session.doc.parameter_tags.get("span"), &["Mechanical"]);
    }

    #[test]
    fn gen3_opt_in_flat_dotted_import_confirm_cancel_and_structured_v3() {
        let mut h = gen3_sheet();
        let flat_path = h.dir.join("flat_dotted.json");
        std::fs::write(
            &flat_path,
            r#"[
                {"name": "servo.width", "expression": "25 mm", "unit": "mm"},
                {"name": "servo.mounting.hole", "expression": "3.8 mm", "unit": "mm"}
            ]"#,
        )
        .unwrap();

        // Pre-flight triggers native ui_kit::Confirm because `servo` and `servo.mounting` do not exist.
        params::import_flow::begin_import_from_path(&mut h.app, flat_path.to_string_lossy().into_owned());
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().workbench.pending_import.is_some());

        // Cancel aborts with zero document mutations and displays a clear notice.
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().workbench.pending_import.is_none());
        assert!(h.app.session.doc.param("servo.width").is_none());
        assert!(h.app.session.doc.user_parameter_groups.groups().is_empty());
        assert_eq!(h.app.params.as_ref().unwrap().notice.as_deref(), Some(tr!("parameters.import.cancelled")));

        // Confirm atomically creates both namespaces and imports all parameters in one undo step.
        let undo = h.app.session.undo.len();
        params::import_flow::begin_import_from_path(&mut h.app, flat_path.to_string_lossy().into_owned());
        h.frames(4);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().workbench.pending_import.is_none());
        assert!(h.app.params.as_ref().unwrap().error.is_none());
        assert_eq!(h.app.session.doc.param("servo.width").unwrap().expr, "25 mm");
        assert_eq!(h.app.session.doc.param("servo.mounting.hole").unwrap().expr, "3.8 mm");
        assert_eq!(h.app.session.undo.len(), undo + 1, "group hydration + import is one undo step");

        // Undo reverts both groups and parameters cleanly.
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.param("servo.width").is_none());
        assert!(h.app.session.doc.user_parameter_groups.groups().is_empty());

        // StructuredV3 imports directly with zero confirmation prompt.
        let v3_path = h.dir.join("structured_v3.json");
        std::fs::write(
            &v3_path,
            r#"{
                "schema": "solidcraft.parameters/v3",
                "groups": [{"name": "pcb", "namespace": true}],
                "parameters": [{"name": "pcb.width", "expression": "40 mm", "unit": "mm", "tags": ["Electrical"]}]
            }"#,
        )
        .unwrap();
        params::import_flow::begin_import_from_path(&mut h.app, v3_path.to_string_lossy().into_owned());
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().workbench.pending_import.is_none());
        assert_eq!(h.app.session.doc.param("pcb.width").unwrap().expr, "40 mm");
        assert_eq!(h.app.session.doc.parameter_tags.get("pcb.width"), &["Electrical"]);
    }

    #[test]
    fn gen3_saved_text_kind_badges_filters_and_reads() {
        let mut h = gen3_sheet();
        let words = "'Drawing ' + part.rev";
        h.app.run("parameters.add", json!({"name": "note", "expression": words, "unit": "text"})).unwrap();
        h.app.run("parameters.group.create", json!({"name": "part", "namespace": true})).unwrap();
        h.app.run("parameters.add", json!({"name": "part.rev", "expression": "A", "unit": "text"})).unwrap();
        h.app.run("parameters.add", json!({"name": "part.label", "expression": words, "unit": "text"})).unwrap();
        let all = rows(&mut h.app);
        let note = all.iter().find(|r| r.name == "note").unwrap();
        let label = all.iter().find(|r| r.name == "part.label").unwrap();
        assert_eq!(params::model::kind_text(note), "T");
        assert_eq!(params::model::kind_text(label), "fxT");
        let doc = &h.app.session.doc;
        assert!(params::model::reads(doc, note, &note.expression).is_empty());
        assert_eq!(params::model::reads(doc, label, &label.expression), ["part.rev"]);
        assert!(params::model::reads(doc, label, "plain text").is_empty());
        let d = h.app.params.as_mut().unwrap();
        d.workbench.chip = params::FilterChip::Formulas;
        assert!(params::model::matches_row(d, label));
        assert!(!params::model::matches_row(d, note));
        d.workbench.chip = params::FilterChip::All;
        d.filter = "fx:".into();
        assert!(params::model::matches_row(d, label));
        assert!(!params::model::matches_row(d, note));
    }

    #[test]
    fn gen3_display_index_scales_to_5000_parameters_with_zero_steady_frame_rebuilds() {
        let mut rows = Vec::with_capacity(5_000);
        let mut group_paths = std::collections::BTreeMap::new();
        for g in 1..=50_u64 {
            group_paths.insert(g, format!("assy_{g}"));
        }
        for i in 0..5_000_usize {
            let g = (i % 50) as u64 + 1;
            let is_formula = i % 3 == 0;
            let tags = if i % 10 == 0 {
                vec!["Mechanical".to_owned(), "Critical".to_owned()]
            } else if i % 5 == 0 {
                vec!["Mechanical".to_owned()]
            } else {
                Vec::new()
            };
            rows.push(Row {
                name: format!("assy_{g}.dim_{i}"),
                expression: if is_formula { format!("assy_{g}.dim_0 + 1 mm") } else { "10 mm".into() },
                unit: "mm".into(),
                value: Some(10.0),
                source: "user".into(),
                user_group: Some(g),
                favorite: i % 25 == 0,
                tags,
                ..Row::default()
            });
        }

        let mut index = params::model::DisplayIndex::default();
        let key = ("bench-doc".to_owned(), 1_u64);
        let empty_tags = std::collections::BTreeSet::new();

        // Initial build + 60 steady frames must rebuild base & filter caches only ONCE.
        for _ in 0..60 {
            index.ensure(None, &key, &rows, &group_paths, "", params::SearchMode::Name, &[], params::FilterChip::All, &empty_tags, true);
        }
        assert_eq!(index.base_rebuilds, 1);
        assert_eq!(index.filter_rebuilds, 1);
        assert_eq!(index.tab_counts(), [200, 5_000, 0]);
        assert_eq!(index.doc_tags(), &[("Mechanical".to_owned(), 1_000), ("Critical".to_owned(), 500)]);

        // Multi-tag AND + qualifier filter rebuilds only the filter layer, zero base rebuilds.
        let tags_and = std::collections::BTreeSet::from(["mechanical".to_owned(), "critical".to_owned()]);
        index.ensure(None, &key, &rows, &group_paths, "fx: g:assy_1", params::SearchMode::Name, &[], params::FilterChip::All, &tags_and, true);
        assert_eq!(index.base_rebuilds, 1);
        assert_eq!(index.filter_rebuilds, 2);
        let matched = index.visible_rows(&rows);
        assert!(!matched.is_empty() && matched.iter().all(|r| r.tags.iter().any(|t| t == "Critical")));
    }

    #[test]
    fn gen3_import_confirm_uses_reviewed_bytes_not_later_disk_edit() {
        let mut h = gen3_sheet();
        let path = h.dir.join("toctou.json");
        std::fs::write(&path, r#"[{"name": "servo.width", "expression": "25 mm", "unit": "mm"}]"#).unwrap();

        params::import_flow::begin_import_from_path(&mut h.app, path.to_string_lossy().into_owned());
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().workbench.pending_import.is_some());

        // Overwrite the file on disk while the confirmation dialog is open.
        std::fs::write(&path, r#"[{"name": "evil.width", "expression": "999 mm", "unit": "mm"}]"#).unwrap();
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(4);

        assert_eq!(h.app.session.doc.param("servo.width").unwrap().expr, "25 mm");
        assert!(h.app.session.doc.param("evil.width").is_none(), "confirm must apply exact reviewed payload, never re-read disk");
    }

    #[test]
    fn gen3_search_unicode_case_and_camelcase_word_matching() {
        let mut h = gen3_sheet();
        h.app.run("parameters.group.create", json!({"name": "servoMount", "namespace": true})).unwrap();
        h.app.run("parameters.add", json!({"name": "servoMount.boltHole", "expression": "4 mm", "comment": "ÉTAGE mounting"})).unwrap();
        let all = rows(&mut h.app);
        let row = all.iter().find(|r| r.name == "servoMount.boltHole").unwrap();
        let d = h.app.params.as_mut().unwrap();

        d.filter = "étage".into();
        assert!(params::model::matches_row(d, row), "Unicode case-insensitive comment search must match");
        d.filter = "semoho".into();
        assert!(params::model::matches_row(d, row), "camelCase word boundaries must stay intact across qualified names");
        d.filter = "nomatch".into();
        assert!(!params::model::matches_row(d, row));
    }

    #[test]
    fn gen3_band_tree_meta_linear_pass_matches_nested_siblings() {
        let make = |depth, key: &str| NamedBand { depth, key: key.into(), label: key.into(), rows: Vec::new() };
        let bands = vec![make(0, "user"), make(0, "servo"), make(1, "mounting"), make(2, "holes"), make(1, "wiring"), make(0, "pcb")];
        let meta = params::tree_presenter::band_tree_meta(&bands);
        assert_eq!(meta.len(), 6);
        assert!(!meta[0].has_child_band_below && meta[0].ancestor_continuing.is_empty());
        assert!(meta[1].has_child_band_below && meta[1].ancestor_continuing.is_empty());
        assert!(meta[2].has_child_band_below && meta[2].ancestor_continuing == vec![true]);
        assert!(!meta[3].has_child_band_below && meta[3].ancestor_continuing == vec![true, false]);
        assert!(!meta[4].has_child_band_below && meta[4].ancestor_continuing == vec![false]);
        assert!(!meta[5].has_child_band_below && meta[5].ancestor_continuing.is_empty());
    }

    #[test]
    fn gen3_compact_mode_resets_when_last_favorite_unstarred() {
        let mut h = gen3_sheet();
        h.step(&json!({"click": {"handle": "params:key:toggle"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.as_ref().unwrap().redesign.compact.is_some());
        h.app.run("parameters.favorite", json!({"name": "wide", "favorite": false})).unwrap();
        h.frames(4);
        assert!(
            h.app.params.as_ref().unwrap().redesign.compact.is_none(),
            "compact mode must clear once no favorites remain and the toggle disappears"
        );
    }

    #[test]
    fn gen3_select_visible_excludes_collapsed_component_rows() {
        let mut h = gen3_sheet();
        h.app.run("component.create", json!({"name": "Arm"})).unwrap();
        h.app.run("component.activate", json!({"component": "Arm"})).unwrap();
        let comp = h.app.session.doc.components.iter().find(|c| c.name == "Arm").expect("Arm component").id;
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        h.app.preferences.params_group_by_component = true;
        h.step(&json!({"click": {"handle": "params:view:dimensions"}})).unwrap();
        h.frames(5);

        let all = rows(&mut h.app);
        let comp_dim = all.iter().find(|r| r.component == comp).expect("component box dimension").name.clone();
        let comp_group = all.iter().find(|r| r.name == comp_dim).unwrap().group.clone();
        {
            let d = h.app.params.as_mut().unwrap();
            d.bands.insert(format!("model:{comp_group}"), true);
            d.bands.insert(format!("component:{comp}"), false);
        }
        let d = h.app.params.as_ref().unwrap();
        let visible_rows: Vec<&Row> = all.iter().collect();
        let sections = params::model::filtered_sections(&visible_rows, d);
        let vis_dims = params::tree_presenter::visible_dimension_names(&h.app, d, &sections);
        assert!(!vis_dims.contains(comp_dim.as_str()), "collapsed component folder must exclude its dimensions");

        h.app.params.as_mut().unwrap().bands.insert(format!("component:{comp}"), true);
        let d = h.app.params.as_ref().unwrap();
        let vis_dims_open = params::tree_presenter::visible_dimension_names(&h.app, d, &sections);
        assert!(vis_dims_open.contains(comp_dim.as_str()), "expanded component folder includes its dimensions");
    }

    #[test]
    fn gen3_paste_past_last_row_in_user_group_creates_new_parameter() {
        let mut h = gen3_sheet();
        let gid = h.app.run("parameters.group.create", json!({"name": "mech", "namespace": false})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "p1", "expression": "10 mm"})).unwrap();
        h.app.run("parameters.group.assign", json!({"name": "p1", "group": gid})).unwrap();
        h.app.params.as_mut().unwrap().redesign.ranges = true;
        h.frames(5);

        let salt = format!("user-group:{gid}");
        h.run(&json!([{"click": {"handle": format!("grid:{salt}:p1:value")}}, {"key": "ArrowLeft"}, {"key": "ArrowLeft"}])).unwrap();
        h.app.synthetic.push(egui::Event::Paste("p1\t12 mm\tignored\tmm\r\np2\t15 mm\tignored\tmm\r\n".into()));
        h.frames(4);

        assert_eq!(h.app.session.doc.param("p1").unwrap().expr, "12 mm");
        assert_eq!(h.app.session.doc.param("p2").unwrap().expr, "15 mm");
        assert_eq!(h.app.session.doc.user_parameter_groups.membership("p2"), Some(gid));
    }

    #[test]
    fn gen3_move_param_command_uses_atomic_rename_across_namespaces() {
        let mut h = gen3_sheet();
        let ns = h.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let org = h.app.run("parameters.group.create", json!({"name": "Enclosure", "namespace": false})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "servo.width", "expression": "25 mm"})).unwrap();
        h.frames(4);

        let all = h.app.params.as_ref().unwrap().listed.as_ref().unwrap().1.clone();
        let flat = all.iter().find(|r| r.name == "wide").unwrap();
        let namespaced = all.iter().find(|r| r.name == "servo.width").unwrap();
        let d = h.app.params.as_ref().unwrap();

        assert_eq!(
            params::tree_presenter::move_param_command(d, flat, Some(ns)),
            Some(("parameters.rename", json!({"name": "wide", "new_name": "servo.wide"})))
        );
        assert_eq!(
            params::tree_presenter::move_param_command(d, flat, Some(org)),
            Some(("parameters.group.assign", json!({"name": "wide", "group": org})))
        );
        assert_eq!(
            params::tree_presenter::move_param_command(d, namespaced, None),
            Some(("parameters.rename", json!({"name": "servo.width", "new_name": "width"})))
        );
        assert_eq!(
            params::tree_presenter::move_param_command(d, namespaced, Some(org)),
            None,
            "namespaced parameters must leave their namespace before entering an organizational folder"
        );
    }

    #[test]
    fn gen3_draft_refusal_restores_pre_filter_snapshot_before_revealing_group() {
        let mut h = gen3_sheet();
        let g1 = h.app.run("parameters.group.create", json!({"name": "g1", "namespace": false})).unwrap()["group"]["id"].as_u64().unwrap();
        h.frames(4);
        {
            let d = h.app.params.as_mut().unwrap();
            d.adding = true;
            d.new_group = Some(g1);
            d.new_name = "draft1".into();
            d.filter = "wide".into();
            let mut snapshot = std::collections::HashMap::new();
            snapshot.insert(format!("user-group:{g1}"), false);
            d.workbench.unfiltered = Some(snapshot);
        }
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:table:user:add"}})).unwrap();
        h.frames(4);
        let d = h.app.params.as_ref().unwrap();
        assert!(d.filter.is_empty());
        assert!(d.workbench.unfiltered.is_none());
        assert_eq!(d.bands.get(&format!("user-group:{g1}")), Some(&true), "draft group must remain expanded after filter clears");
    }

    #[test]
    fn gen3_tag_bulk_remove_normalizes_and_manage_modal_preserves_failed_enter_rename() {
        let mut h = gen3_sheet();
        h.app.run("parameters.tags.set", json!({"name": "wide", "tags": ["High Priority"]})).unwrap();
        h.app.run("parameters.tags.set", json!({"name": "span", "tags": ["High Priority"]})).unwrap();
        h.frames(4);

        // Bulk remove with extra internal spaces normalizes and removes `High Priority` from both.
        {
            let d = h.app.params.as_mut().unwrap();
            d.redesign.selected.insert("wide".into());
            d.redesign.selected.insert("span".into());
            d.workbench.bulk_tag_input = "  high   priority  ".into();
        }
        h.step(&json!({"click": {"handle": "params:header:actions"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:tags:bulk_remove"}})).unwrap();
        h.frames(4);
        assert!(h.app.session.doc.parameter_tags.get("wide").is_empty());
        assert!(h.app.session.doc.parameter_tags.get("span").is_empty());

        // Tag Manager modal: invalid Enter rename keeps modal open + preserves draft; valid Enter
        // rename updates active tag filter to normalized canonical form without closing modal.
        h.app.run("parameters.tags.set", json!({"name": "wide", "tags": ["Critical"]})).unwrap();
        h.frames(4);
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.tag_filters.insert("critical".into());
            d.workbench.manage_tags_open = true;
            d.workbench.manage_tags_rename = Some(("Critical".into(), "x".repeat(60)));
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "params:tags:rename_input:Critical"}})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        {
            let d = h.app.params.as_ref().unwrap();
            assert!(d.workbench.manage_tags_open, "failed Enter rename must keep Tag Manager open");
            assert!(d.workbench.manage_tags_rename.is_some(), "failed Enter rename must preserve user draft");
            assert!(d.error.is_some());
        }
        h.app.params.as_mut().unwrap().workbench.manage_tags_rename = Some(("Critical".into(), "High   Priority".into()));
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:tags:rename_input:Critical"}})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        let d = h.app.params.as_ref().unwrap();
        assert!(d.workbench.manage_tags_open, "inline Enter rename keeps Tag Manager open");
        assert!(d.error.is_none());
        assert!(
            d.workbench.tag_filters.contains("high priority"),
            "active tag filter must store normalized canonical tag: {:?}",
            d.workbench.tag_filters
        );
    }

    #[test]
    fn gen3_duplicate_preserves_quoted_text_param_and_switches_from_favorites() {
        let mut h = gen3_sheet();
        h.app.run("parameters.add", json!({"name": "quoted", "expression": "'\"A\"'", "unit": "text", "favorite": true})).unwrap();
        assert_eq!(h.app.session.doc.text_param("quoted").unwrap().text, "\"A\"");
        h.step(&json!({"click": {"handle": "params:view:favorites"}})).unwrap();
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().workbench.favorites);

        let all = rows(&mut h.app);
        let q = all.iter().find(|r| r.name == "quoted").unwrap().clone();
        let mut d = h.app.params.take().unwrap();
        params::actions::duplicate_parameter(&mut h.app, &mut d, &q);
        assert!(d.error.is_none());
        assert!(!d.workbench.favorites, "duplicating from Favorites switches to Groups so the new row is visible");
        assert_eq!(d.workbench.focus_created.as_deref(), Some("quoted_copy"));
        assert_eq!(
            h.app.session.doc.text_param("quoted_copy").unwrap().text,
            "\"A\"",
            "duplicating a literal quoted text parameter must preserve outer quotes"
        );
        h.app.params = Some(d);
    }

    #[test]
    fn gen3_responsive_widths_heights_hysteresis_and_dpi_scales() {
        use params::layout::{LayoutTier, resolve_tier};

        // Hysteresis prevents frame-to-frame oscillation when dragging near either breakpoint.
        assert_eq!(resolve_tier(850.0, None), LayoutTier::Wide);
        assert_eq!(resolve_tier(800.0, Some(LayoutTier::Wide)), LayoutTier::Wide);
        assert_eq!(resolve_tier(790.0, Some(LayoutTier::Wide)), LayoutTier::Medium);
        assert_eq!(resolve_tier(805.0, Some(LayoutTier::Medium)), LayoutTier::Medium);
        assert_eq!(resolve_tier(820.0, Some(LayoutTier::Medium)), LayoutTier::Wide);
        assert_eq!(resolve_tier(585.0, Some(LayoutTier::Medium)), LayoutTier::Medium);
        assert_eq!(resolve_tier(575.0, Some(LayoutTier::Medium)), LayoutTier::Narrow);
        assert_eq!(resolve_tier(595.0, Some(LayoutTier::Narrow)), LayoutTier::Narrow);
        assert_eq!(resolve_tier(610.0, Some(LayoutTier::Narrow)), LayoutTier::Medium);

        // Representative dialog/viewport widths (480..1600) and short height (480) stay inside viewport.
        let mut h = gen3_sheet();
        for (w, height) in [(480, 720), (640, 720), (800, 600), (1024, 720), (1280, 480), (1600, 900)] {
            h.call("ui.resize", json!({"width": w, "height": height}));
            h.frames(4);
            let card = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).expect("dialog rect");
            let content = h.ctx.content_rect();
            assert!(
                card.left() >= content.left() - 2.0 && card.right() <= content.right() + 2.0,
                "{w}x{height}: card {card:?} escaped horizontal bounds {content:?}"
            );
            assert!(crate::scenario::rect_of("dialog:Filter").is_some(), "{w}x{height}: search input stays reachable");
            assert!(crate::scenario::rect_of("params:search:mode").is_some(), "{w}x{height}: mode selector stays reachable");
            assert!(crate::scenario::rect_of("params:header:actions").is_some(), "{w}x{height}: overflow menu stays reachable");
        }

        // High-DPI scaling (100%, 125%, 150%, 200%) keeps logical layout stable and unclipped.
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            h.ctx.set_pixels_per_point(scale);
            h.frames(3);
            let card = h.ctx.memory(|m| m.area_rect(egui::Id::unique("sc_params_dialog"))).expect("dialog rect");
            assert!(card.width() <= 900.0, "scale {scale}: default width must stay <= 900 pt: {card:?}");
            assert!(crate::scenario::rect_of("dialog:Filter").is_some(), "scale {scale}: search visible");
        }
        h.ctx.set_pixels_per_point(1.0);
    }

    #[test]
    fn gen3_narrow_defaults_inspector_collapsed_maximizes_rows_and_restores_default_size() {
        use crate::scenario::{handle_at, rect_of};
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 480, "height": 760}));
        for i in 1..=12 {
            h.app.run("parameters.add", json!({"name": format!("p_{i}"), "expression": format!("{i} mm")})).unwrap();
        }
        h.app.start("parameters.change");
        h.frames(5);

        // First open at narrow width collapses the inspector by default so many rows fit.
        assert!(!h.app.params.as_ref().unwrap().workbench.inspector_enabled, "narrow layout defaults inspector collapsed on first use");
        let visible_rows = (1..=12).filter(|i| handle_at(&format!("param:p_{i}")).is_some()).count();
        assert!(visible_rows >= 8, "narrow collapsed-inspector layout should show >= 8 rows, saw {visible_rows}");

        // Explicit toggle persists user preference and opens bottom-docked inspector with splitter.
        h.step(&json!({"click": {"handle": "params:wb:inspector_toggle"}})).unwrap();
        h.frames(5);
        assert!(h.app.params.as_ref().unwrap().workbench.inspector_enabled);
        assert!(rect_of("params:wb:inspector").is_some(), "toggling inspector opens it on narrow viewport");
        assert!(rect_of("params:wb:splitter_bottom").is_some(), "bottom inspector exposes resizable horizontal splitter");

        // Restore default size clears persisted width/height/splitter customizations.
        h.ctx.data_mut(|m| m.insert_persisted(egui::Id::unique("sc_params_width"), 610.0_f32));
        params::layout::set_right_width(&h.ctx, Some(310.0));
        params::layout::set_bottom_height(&h.ctx, Some(220.0));
        h.step(&json!({"click": {"handle": "params:header:actions"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:view:restore_size"}})).unwrap();
        h.frames(4);
        assert!(SIZE.width(&h.ctx).is_none());
        assert!(params::layout::persisted_right_width(&h.ctx).is_none());
        assert!(params::layout::persisted_bottom_height(&h.ctx).is_none());
    }

    #[test]
    fn gen3_unified_search_modes_chips_syntax_highlighting_and_restore() {
        use crate::scenario::{count_of, handle_at, rect_of};
        let mut h = gen3_sheet();
        let servo = h.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let pcb = h.app.run("parameters.group.create", json!({"name": "pcb", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "servo.width", "expression": "25 mm", "comment": "Servo width"})).unwrap();
        h.app.run("parameters.add", json!({"name": "servo.height", "expression": "40 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "pcb.width", "expression": "servo.width + 5 mm", "unit": "mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "angle_deg", "expression": "45 deg", "unit": "deg"})).unwrap();
        h.app.run("parameters.tags.set", json!({"name": "servo.width", "tags": ["Critical", "Mechanical"]})).unwrap();
        h.app.run("parameters.tags.set", json!({"name": "pcb.width", "tags": ["Critical", "Electrical"]})).unwrap();
        h.frames(5);

        // Collapse `servo.` before searching so we can verify search auto-expands and clear restores it.
        h.step(&json!({"click": {"handle": format!("params:user-group:{servo}")}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.params.as_ref().unwrap().bands.get(&format!("user-group:{servo}")), Some(&false));

        // Combine chips: Tag: Critical + Group: servo + text "width" -> finds only `servo.width` and expands `servo.`.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.tag_filters.insert("critical".into());
            d.workbench.search_filters.push(params::SearchFilter::Group("servo".into()));
            d.filter = "width".into();
        }
        h.frames(4);
        assert_eq!(count_of("params:groups:count"), Some(1.0));
        assert!(handle_at("param:servo.width").is_some());
        assert!(handle_at("param:pcb.width").is_none());
        assert!(rect_of("params:search:clear_all").is_some());

        // Clear all restores All omni-search mode, removes chips, and restores pre-search collapsed state on `servo.`.
        h.step(&json!({"click": {"handle": "params:search:clear_all"}})).unwrap();
        h.frames(4);
        let d = h.app.params.as_ref().unwrap();
        assert_eq!(d.workbench.search_mode, params::SearchMode::All);
        assert!(d.filter.is_empty() && d.workbench.tag_filters.is_empty() && d.workbench.search_filters.is_empty());
        assert_eq!(d.bands.get(&format!("user-group:{servo}")), Some(&false), "clearing search restores prior collapse state");
        assert_eq!(count_of("params:groups:count"), Some(6.0));

        // Mode & advanced syntax verification: Dependencies, Used by, Unit, Value, Type, Unused.
        let checks: &[(&str, usize)] = &[
            ("dep:servo.width", 1),
            ("used_by:pcb.width", 1),
            ("unit:deg", 1),
            ("val:30.0000", 1),
            ("type:formula", 2),
            ("tag:Critical group:pcb", 1),
        ];
        for &(query, expected) in checks {
            h.app.params.as_mut().unwrap().filter = query.into();
            h.frames(3);
            assert_eq!(count_of("params:groups:count"), Some(expected as f64), "query `{query}` expected {expected}");
        }

        // Empty-result state exposes Clear all action.
        h.app.params.as_mut().unwrap().filter = "definitely_no_match_xyz".into();
        h.frames(3);
        assert_eq!(count_of("params:groups:count"), Some(0.0));
        assert!(rect_of("params:search:empty_clear").is_some());
        h.step(&json!({"click": {"handle": "params:search:empty_clear"}})).unwrap();
        h.frames(3);
        assert_eq!(count_of("params:groups:count"), Some(6.0));
        let _ = pcb;

        // UTF-8-safe match highlighting spans.
        let spans = params::model::highlight_spans("servo.Étage_width", &["étage".into(), "width".into()]);
        assert_eq!(spans.len(), 2);
        assert_eq!(&"servo.Étage_width"[spans[0].0..spans[0].1], "Étage");
        assert_eq!(&"servo.Étage_width"[spans[1].0..spans[1].1], "width");
    }

    #[test]
    fn gen3_contextual_add_parameter_in_groups_under_filters_and_escape_cancel() {
        let mut h = gen3_sheet();
        let servo = h.app.run("parameters.group.create", json!({"name": "servo", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        h.app.run("parameters.add", json!({"name": "servo.width", "expression": "25 mm"})).unwrap();
        h.frames(4);

        // Collapse `servo.` and apply a search filter that matches `servo.width`.
        h.app.params.as_mut().unwrap().bands.insert(format!("user-group:{servo}"), false);
        h.app.params.as_mut().unwrap().filter = "servo".into();
        h.frames(4);

        // Clicking `+ Add Parameter` on `servo.` expands it, opens draft inheriting namespace;
        // clicking its discard button cancels only the draft while keeping the dialog open.
        h.step(&json!({"click": {"handle": format!("params:group:quick_add:{servo}")}})).unwrap();
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().adding);
        assert_eq!(h.app.params.as_ref().unwrap().new_group, Some(servo));
        h.step(&json!({"text": "draft_only"})).unwrap();
        h.step(&json!({"click": {"handle": "param:new:delete"}})).unwrap();
        h.frames(3);
        assert!(h.app.params.is_some(), "discarding draft row keeps Parameters dialog open");
        assert!(!h.app.params.as_ref().unwrap().adding, "draft row is cleanly discarded");
        assert!(h.app.session.doc.param("servo.draft_only").is_none());

        // Clicking `+ Add Parameter` again and confirming via Enter creates the namespaced parameter.
        h.step(&json!({"click": {"handle": format!("params:group:quick_add:{servo}")}})).unwrap();
        h.frames(4);
        h.run(&json!([{"text": "height"}, {"key": "Enter"}, {"text": "32 mm"}, {"key": "Enter"}])).unwrap();
        h.frames(4);
        assert_eq!(h.app.session.doc.param("servo.height").unwrap().expr, "32 mm");
    }

    #[test]
    fn gen3_active_edit_survives_continuous_live_resize() {
        let mut h = gen3_sheet();
        h.app.preferences.parameters_apply_live = false;
        h.frames(4);
        h.step(&json!({"click": {"handle": "param:wide"}})).unwrap();
        h.frames(2);
        h.run(&json!([{"key": "A", "cmd": true}, {"text": "42 mm"}])).unwrap();
        h.frames(2);
        for w in [1100, 780, 520, 960, 1280] {
            h.call("ui.resize", json!({"width": w, "height": 720}));
            h.frames(2);
        }
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("wide").map(String::as_str), Some("42 mm"));
    }

    #[test]
    fn gen3_visual_declutter_no_kind_column_and_unobtrusive_tags() {
        use crate::scenario::rect_of;
        let mut h = gen3_sheet();
        let cols = redesign::column_order(h.app.params.as_ref().unwrap());
        assert_eq!(cols, &[STAR, NAME, EXPRESSION, VALUE, UNIT, redesign::USED, ACTIONS]);

        let all = rows(&mut h.app);
        let wide = all.iter().find(|r| r.name == "wide").unwrap();
        let span = all.iter().find(|r| r.name == "span").unwrap();
        assert_eq!(params::model::expression_badge(wide), None, "literal values carry no persistent # badge");
        assert_eq!(params::model::expression_badge(span), Some(("fx", false)), "formulas carry subtle fx badge");

        // In a tag-free document, opening the inspector keeps tags unobtrusive behind `+ Add tag`.
        h.step(&json!({"click": {"handle": "params:inspect:span"}})).unwrap();
        h.frames(4);
        assert!(rect_of("params:wb:tag_reveal").is_some(), "tag-free doc shows quiet + Add tag link");
        assert!(rect_of("params:wb:tag_input").is_none(), "full tag editor hidden until opted in");
        h.step(&json!({"click": {"handle": "params:wb:tag_reveal"}})).unwrap();
        h.frames(3);
        assert!(rect_of("params:wb:tag_input").is_some(), "clicking + Add tag reveals tag editor");
    }

    #[test]
    fn gen3_1_1_name_mode_isolation_group_id_subtrees_and_recursive_counts() {
        use crate::scenario::{count_of, handle_at};
        let mut h = gen3_sheet();
        let lite = h.app.run("parameters.group.create", json!({"name": "lite", "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let lite_pcb =
            h.app.run("parameters.group.create", json!({"name": "pcb", "parent": lite, "namespace": true})).unwrap()["group"]["id"].as_u64().unwrap();
        let legacy = h.app.run("parameters.group.create", json!({"name": "Original (Legacy)"})).unwrap()["group"]["id"].as_u64().unwrap();
        let legacy_lite =
            h.app.run("parameters.group.create", json!({"name": "Lite PCB", "parent": legacy})).unwrap()["group"]["id"].as_u64().unwrap();
        let empty_group = h.app.run("parameters.group.create", json!({"name": "EmptyHolder"})).unwrap()["group"]["id"].as_u64().unwrap();

        h.app.run("parameters.add", json!({"name": "lite.pcb.width", "expression": "18 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "sensor_span", "expression": "lite.pcb.width + 4 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "legacy_board_w", "expression": "18 mm"})).unwrap();
        h.app.run("parameters.group.assign", json!({"name": "legacy_board_w", "group": legacy_lite})).unwrap();
        h.frames(5);

        // 1. Recursive group counters report descendant totals on parent groups even when direct count is 0.
        assert_eq!(count_of(&format!("dialog:table:parameters:group:user-group:{lite}:count")), Some(1.0));
        assert_eq!(count_of(&format!("dialog:table:parameters:group:user-group:{lite_pcb}:count")), Some(1.0));
        assert_eq!(count_of(&format!("dialog:table:parameters:group:user-group:{legacy}:count")), Some(1.0));

        // 2. Default `All` omni-search matches across expressions, while explicit `Name` mode isolates to names only.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.search_mode = params::SearchMode::All;
            d.filter = "lite.pcb".into();
        }
        h.frames(3);
        assert!(handle_at("param:lite.pcb.width").is_some());
        assert!(handle_at("param:sensor_span").is_some(), "All mode matches expression references (#9706)");
        assert!(!h.app.params.as_ref().unwrap().workbench.index.expr_highlights().is_empty());

        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.search_mode = params::SearchMode::Name;
        }
        h.frames(3);
        assert!(handle_at("param:lite.pcb.width").is_some());
        assert!(handle_at("param:sensor_span").is_none(), "Name mode must not match expression text");
        assert!(h.app.params.as_ref().unwrap().workbench.index.expr_highlights().is_empty(), "Name mode must not highlight expressions");

        // 3. `GroupId` subtree filter isolates `lite` from `Original (Legacy) / Lite PCB`, expands collapsed parent, and survives rename.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.clear_filters(&mut d.filter);
            d.bands.insert(format!("user-group:{lite}"), false);
            d.bands.insert(format!("user-group:{lite_pcb}"), false);
            params::search_bar::expand_filtered_group_subtree(d, lite);
            d.workbench.search_filters.push(params::SearchFilter::GroupId(lite));
        }
        h.frames(4);
        assert!(handle_at("param:lite.pcb.width").is_some(), "selecting parent GroupId expands subtree and shows descendant rows");
        assert!(handle_at("param:legacy_board_w").is_none(), "GroupId(lite) must not collide with Original (Legacy) / Lite PCB");

        // Empty group filtered by GroupId remains visible as a group header rather than vanishing.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.search_filters.clear();
            d.workbench.search_filters.push(params::SearchFilter::GroupId(empty_group));
        }
        h.frames(4);
        assert!(handle_at(&format!("params:user-group:{empty_group}")).is_some(), "explicitly filtered empty group band remains visible");
    }

    #[test]
    fn gen3_1_1_coderabbit_remediation_ui_regressions() {
        let mut h = gen3_sheet();

        // Compact tables (520..684 pt) honor the explicit Show comments column opt-in.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.compact_table = true;
            d.workbench.show_comments_col = false;
            assert_eq!(redesign::column_order(d), &[STAR, NAME, EXPRESSION, VALUE, UNIT, ACTIONS]);
            d.workbench.show_comments_col = true;
            assert_eq!(redesign::column_order(d), &[STAR, NAME, EXPRESSION, VALUE, UNIT, COMMENT, ACTIONS]);
            d.workbench.compact_table = false;
            d.workbench.show_comments_col = false;
        }

        // Tag drafts stay bound to their owning parameter across navigation, duplication, and ownership sync.
        let all = rows(&mut h.app);
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.inspected = Some("span".into());
            d.workbench.tag_input = "Unfinished".into();
            d.workbench.tag_input_for = Some("span".into());
            params::actions::navigate_to_parameter(d, &all, &h.app.session.doc.components, "wide");
            assert_eq!(d.workbench.inspected.as_deref(), Some("wide"));
            assert!(d.workbench.tag_input.is_empty(), "chip navigation must clear previous parameter's tag draft");
            d.workbench.tag_input = "DupDraft".into();
            d.workbench.tag_input_for = Some("wide".into());
        }
        let wide_row = all.iter().find(|r| r.name == "wide").unwrap();
        let mut d = h.app.params.take().unwrap();
        params::actions::duplicate_parameter(&mut h.app, &mut d, wide_row);
        assert!(d.workbench.tag_input.is_empty(), "duplication must clear previous parameter's tag draft");
        d.workbench.tag_input = "Stale".into();
        d.workbench.tag_input_for = Some("other".into());
        d.workbench.sync_tag_draft("wide");
        assert!(d.workbench.tag_input.is_empty());
        assert_eq!(d.workbench.tag_input_for.as_deref(), Some("wide"));
        d.workbench.focus_created = None;
        h.app.params = Some(d);

        // Plain Enter committing an Inspector comment consumes Enter and keeps the Parameters dialog open.
        h.frames(4);
        h.step(&json!({"click": {"handle": "params:inspect:wide"}})).unwrap();
        h.frames(4);
        h.run(&json!([{"click": {"handle": "params:wb:comment"}}, {"text": "keep open"}, {"key": "Enter"}])).unwrap();
        h.frames(3);
        assert!(h.app.params.is_some(), "Enter committing Inspector comment must not submit/close Parameters dialog");
        assert_eq!(h.app.session.doc.param("wide").unwrap().comment, "keep open");

        // Rapid duplicate ArrowDown / ArrowUp / Enter after dismiss_popup_after_commit (count == 0) must not panic.
        let editor_id = egui::Id::new("zero_count_popup_test_editor");
        let popup_id = editor_id.with("suggest");
        h.ctx.memory_mut(|m| m.request_focus(editor_id));
        let key_event = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        params::search_bar::dismiss_popup_after_commit(&h.ctx, editor_id, popup_id, "");
        let raw_down = egui::RawInput {
            screen_rect: Some(h.ctx.content_rect()),
            focused: true,
            events: vec![key_event(egui::Key::ArrowDown), key_event(egui::Key::ArrowDown), key_event(egui::Key::Enter)],
            ..Default::default()
        };
        let _ = h.ctx.run_ui(raw_down, |ui| {
            params::search_bar::prepare_popup_input(ui, editor_id);
        });
        params::search_bar::dismiss_popup_after_commit(&h.ctx, editor_id, popup_id, "");
        let raw_up = egui::RawInput {
            screen_rect: Some(h.ctx.content_rect()),
            focused: true,
            events: vec![key_event(egui::Key::ArrowUp), key_event(egui::Key::ArrowUp)],
            ..Default::default()
        };
        let _ = h.ctx.run_ui(raw_up, |ui| {
            params::search_bar::prepare_popup_input(ui, editor_id);
        });

        // Tag Manager renders a bounded vertical ScrollArea so large tag lists fit within the viewport.
        for i in 0..30 {
            let p = format!("tp_{i:02}");
            h.app.run("parameters.add", json!({"name": p, "expression": "5 mm"})).unwrap();
            h.app.run("parameters.tags.set", json!({"name": p, "tags": [format!("Tag_{i:02}")]})).unwrap();
        }
        h.app.params.as_mut().unwrap().workbench.manage_tags_open = true;
        h.frames(4);
        assert!(h.app.params.as_ref().unwrap().workbench.manage_tags_open);
        let modal = crate::scenario::rect_of("dialog:window").expect("Tag Manager modal must publish dialog:window");
        assert!(
            modal.height() <= h.ctx.content_rect().height(),
            "scrollable Tag Manager modal must stay within viewport: {modal:?} vs {:?}",
            h.ctx.content_rect()
        );
        h.app.params.as_mut().unwrap().workbench.manage_tags_open = false;
    }

    #[test]
    fn gen3_1_1_component_nav_tag_whitespace_and_inspector_live_flush() {
        let mut h = gen3_sheet();
        h.app.run("parameters.tags.set", json!({"name": "wide", "tags": ["High Priority"]})).unwrap();
        h.frames(4);

        // Tags-mode search collapses internal whitespace so `High   Priority` matches `High Priority`.
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.search_mode = params::SearchMode::Tags;
            d.filter = "  High   Priority  ".into();
        }
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:Filter"}})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(3);
        assert!(
            h.app.params.as_ref().unwrap().workbench.tag_filters.contains("high priority"),
            "Tags-mode Enter must normalize internal whitespace: {:?}",
            h.app.params.as_ref().unwrap().workbench.tag_filters
        );
        h.app.params.as_mut().unwrap().workbench.tag_filters.clear();
        h.frames(3);

        // Navigating to a dimension inside a collapsed nested component expands its ancestor chain.
        let parent_comp = h.app.run("component.create", json!({"name": "Base"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": parent_comp})).unwrap();
        let child_comp = h.app.run("component.create", json!({"name": "Sub"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component": child_comp})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30})).unwrap();
        h.frames(4);
        let all = rows(&mut h.app);
        let comp_dim = all.iter().find(|r| r.component == child_comp && !redesign::named(r)).expect("child component dimension");
        {
            let d = h.app.params.as_mut().unwrap();
            d.bands.insert(format!("component:{parent_comp}"), false);
            d.bands.insert(format!("component:{child_comp}"), false);
            d.bands.insert(format!("model:{}", comp_dim.group), false);
            params::actions::navigate_to_parameter(d, &all, &h.app.session.doc.components, &comp_dim.name);
            assert_eq!(d.bands.get(&format!("component:{parent_comp}")), Some(&true));
            assert_eq!(d.bands.get(&format!("component:{child_comp}")), Some(&true));
            assert_eq!(d.bands.get(&format!("model:{}", comp_dim.group)), Some(&true));
        }

        // Hiding the Inspector in live mode flushes uncommitted Inspector drafts; held mode keeps them held.
        h.step(&json!({"click": {"handle": "params:view:groups"}})).unwrap();
        h.frames(4);
        h.app.preferences.parameters_apply_live = true;
        {
            let d = h.app.params.as_mut().unwrap();
            d.redesign.selected.insert("wide".into());
            d.workbench.inspector_enabled = true;
            d.workbench.inspected = Some("wide".into());
            d.editing.insert("wide".into(), "33 mm".into());
        }
        h.step(&json!({"click": {"handle": "params:wb:inspector_toggle"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.param("wide").unwrap().expr, "33 mm", "hiding Inspector in live mode must flush draft");

        h.app.preferences.parameters_apply_live = false;
        {
            let d = h.app.params.as_mut().unwrap();
            d.redesign.selected.insert("wide".into());
            d.workbench.inspector_enabled = true;
            d.workbench.inspected = Some("wide".into());
            d.editing.insert("wide".into(), "44 mm".into());
        }
        h.step(&json!({"click": {"handle": "params:wb:inspector_toggle"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.doc.param("wide").unwrap().expr, "33 mm", "held mode must keep Inspector draft held until Apply/OK");
        assert_eq!(h.app.params.as_ref().unwrap().editing.get("wide").map(String::as_str), Some("44 mm"));
    }

    #[test]
    fn gen3_1_1_hidden_inspector_restores_scroll_after_search() {
        let mut h = gen3_sheet();
        for i in 0..30 {
            h.app.run("parameters.add", json!({"name": format!("row_{i:02}"), "expression": format!("{} mm", i + 1)})).unwrap();
        }
        {
            let d = h.app.params.as_mut().unwrap();
            d.workbench.inspector_enabled = false;
            d.workbench.inspected = None;
        }
        h.ctx.data_mut(|data| {
            data.insert_persisted(egui::Id::unique("sc_params_height"), 240.0_f32);
        });
        h.frames(6);
        let viewport = crate::scenario::rect_of("dialog:body:viewport").unwrap();
        h.call("ui.scroll", json!({"x": viewport.center().x, "y": viewport.center().y, "delta": -400}));
        h.frames(20);
        let scrolled = crate::scenario::count_of("dialog:body:scroll_y").unwrap_or(0.0);
        assert!(scrolled > 0.0, "expected Hidden-inspector panel body to scroll, got {scrolled}");
        assert!((h.app.params.as_ref().unwrap().workbench.last_scroll_y - scrolled as f32).abs() < 1.0);

        // Filter down to a single row, then clear search: Panel scroll offset must restore.
        h.app.params.as_mut().unwrap().filter = "row_01".into();
        h.frames(4);
        h.app.params.as_mut().unwrap().filter.clear();
        h.frames(6);
        let restored = crate::scenario::count_of("dialog:body:scroll_y").unwrap_or(0.0);
        assert!(
            restored > 0.0 && (restored - scrolled).abs() < 2.0,
            "clearing search with Hidden inspector must restore scroll offset: before={scrolled}, after={restored}"
        );
    }
}
