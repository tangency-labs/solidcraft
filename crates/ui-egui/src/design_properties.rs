//! The Design Properties window (#1015): the design's project, part number, revision, author,
//! organization, description, material, finish (with a list of common finishes to pick from; a
//! design that is one part carries them itself, #20114) and licence, and a read-only list of the data other tools keep in
//! the design, and how hard its saves compress the saved model (#19988). OK applies the edited
//! fields through one `document.metadata.set` (one undo step);
//! Cancel and the close button change nothing. File → Design Properties…, the Browser's
//! Document Settings, the root component's menu and `ui.start` of `document.metadata` or
//! `document.metadata.set` open it. The same window edits a component's part properties
//! (#39114), with the fields its Bill of Materials row edits, through one
//! `component.metadata.set`: the component's Browser menu opens it. [`show_object`] draws the
//! Properties card (mass, volume, area,
//! centre of mass, bounding box, counts, and for a component its first moments and moment of
//! inertia: #8095) of the body or component a menu or Inspect → Measure → Properties asked
//! about; both are `ui_kit::Window` cards. While the card is open, [`overlay`] marks the centre
//! of mass in the view with the principal axes standing out of it.

use cad_geom::circle_points::chorded_circle;
use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::sync::Arc;

use cad_values::Vec3;
use egui::{Align2, FontId, Stroke};
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::metadata::{ALSO_EXPORT, ALSO_EXPORT_FORMATS, CACHE_LEVEL, DESCRIPTION, FINISH, Owner, keys};
use solidcraft_engine::doc::progress::Progress;

use solidcraft_engine::geom::inertia;

use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;
use crate::viewport::Proj;

/// Longest preview of another tool's value in the list.
const PREVIEW_CHARS: usize = 80;
/// Rows of other tools' data shown before the list scrolls.
const OTHERS_ROWS: f32 = 6.0;

/// What is being typed; the properties themselves live in the document.
pub struct DesignProperties {
    /// Whose properties the window edits.
    pub target: Target,
    /// Each edited field's text when the window opened: the design properties in
    /// `keys(Owner::Design)` order, or a component's part properties in
    /// [`crate::bom_panel::edit_keys`] order.
    pub opened: Vec<String>,
    /// The fields as edited.
    pub fields: Vec<String>,
    /// The design's own saved-model level when the window opened; `None` when it has none and
    /// saves as Preferences says.
    pub opened_level: Option<u8>,
    /// The level as picked.
    pub level: Option<u8>,
    /// Which of [`ALSO_EXPORT_FORMATS`] every save of the design also writes beside it, when the
    /// window opened (Also save as STL, 3MF and STEP, the design's own `also_export`).
    pub opened_also: [bool; 3],
    /// Those as ticked.
    pub also: [bool; 3],
    /// The last refusal from `document.metadata.set` or `component.metadata.set`.
    pub error: Option<String>,
    /// What the fields, the level and the formats were when OK was refused: `error` stays only
    /// while they still are.
    refused: Option<(Vec<String>, Option<u8>, [bool; 3])>,
}

/// Whose properties the window edits: the design's, or one component's part properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Design,
    Component { id: u64, name: String },
}

impl DesignProperties {
    pub fn new(app: &SolveApp) -> Self {
        let m = &app.session.doc.metadata;
        let opened: Vec<String> = keys(Owner::Design).map(|k| m.text(k.name).unwrap_or_default().to_string()).collect();
        let opened_level = m.cache_level();
        let saved = m.also_export();
        let opened_also = ALSO_EXPORT_FORMATS.map(|f| saved.contains(&f));
        DesignProperties {
            target: Target::Design,
            fields: opened.clone(),
            opened,
            opened_level,
            level: opened_level,
            opened_also,
            also: opened_also,
            error: None,
            refused: None,
        }
    }

    /// Whether the window edits a component's part properties instead of the design's.
    pub fn edits_component(&self) -> bool {
        matches!(&self.target, Target::Component { .. })
    }

    /// Show why OK was refused, for as long as the fields stay as they are.
    fn refuse(&mut self, error: String) {
        self.refused = Some((self.fields.clone(), self.level, self.also));
        self.error = Some(error);
    }

    /// The fields that differ from what the window opened with, as `document.metadata.set` or
    /// `component.metadata.set` takes them (empty text removes the key, and so does no level).
    pub fn changes(&self) -> Map<String, Value> {
        if self.edits_component() {
            return crate::bom_panel::edit_keys()
                .zip(self.opened.iter().zip(&self.fields))
                .filter(|(_, (was, now))| was != now)
                .map(|(key, (_, now))| (key.to_string(), Value::String(now.clone())))
                .collect();
        }
        let mut values: Map<String, Value> = keys(Owner::Design)
            .zip(self.opened.iter().zip(&self.fields))
            .filter(|(_, (was, now))| was != now)
            .map(|(k, (_, now))| (k.name.to_string(), Value::String(now.clone())))
            .collect();
        if self.level != self.opened_level {
            values.insert(CACHE_LEVEL.to_string(), self.level.map_or(Value::Null, Value::from));
        }
        if self.also != self.opened_also {
            // An empty list removes the key: saves write only the design again.
            let formats = ALSO_EXPORT_FORMATS.iter().zip(self.also).filter(|(_, on)| *on).map(|(f, _)| Value::from(*f)).collect();
            values.insert(ALSO_EXPORT.to_string(), Value::Array(formats));
        }
        values
    }
}

/// Open the window (a fresh copy of the design's properties).
pub fn open(app: &mut SolveApp) {
    app.design_properties = Some(DesignProperties::new(app));
}

/// Open a component's own part properties: its part number, description, revision, material and
/// finish, the fields its Bill of Materials row edits (#39114).
pub fn open_component(app: &mut SolveApp, id: u64) {
    let Some(component) = app.session.doc.components.iter().find(|c| c.id == id) else { return };
    let name = component.name.clone();
    let opened: Vec<String> = crate::bom_panel::edit_keys().map(|key| component.metadata.text(key).unwrap_or_default().to_string()).collect();
    app.design_properties = Some(DesignProperties {
        target: Target::Component { id, name },
        fields: opened.clone(),
        opened,
        opened_level: None,
        level: None,
        opened_also: [false; 3],
        also: [false; 3],
        error: None,
        refused: None,
    });
}

/// Apply the edits; the window stays open with the reason when they are refused.
fn apply(app: &mut SolveApp, d: &mut DesignProperties) -> bool {
    let values = d.changes();
    if values.is_empty() {
        return true;
    }
    let result = if let Target::Component { id, .. } = &d.target {
        let mut params = values;
        params.insert("component".into(), Value::from(*id));
        app.run("component.metadata.set", Value::Object(params))
    } else {
        app.run("document.metadata.set", serde_json::json!({ "values": values }))
    };
    match result {
        Ok(_) => true,
        Err(e) => {
            d.refuse(e);
            false
        }
    }
}

/// A short one-line view of a value another tool keeps.
fn preview(v: &Value) -> String {
    let text = serde_json::to_string(v).unwrap_or_default();
    if text.chars().count() <= PREVIEW_CHARS { text } else { format!("{}…", text.chars().take(PREVIEW_CHARS).collect::<String>()) }
}

/// The "Saved model compression" row (#19988): the design's own level by the names Preferences
/// gives the levels, or "Default (…)" naming the Preferences choice a design without one saves
/// with. A level a script set that has no name is listed as "Level N" while the design has it.
fn compression_row(app: &SolveApp, ui: &mut egui::Ui, d: &mut DesignProperties) {
    use crate::prefs::SavedModelCompression as Choice;
    let name = |choice: Choice| match choice {
        Choice::Fastest => tr!(app, "prefs.saved_model_compression.fastest").to_string(),
        Choice::Balanced => tr!(app, "prefs.saved_model_compression.balanced").to_string(),
        Choice::Smallest => tr!(app, "prefs.saved_model_compression.smallest").to_string(),
    };
    let follows = name(app.preferences.saved_model_compression);
    let mut levels: Vec<Option<u8>> = vec![None];
    let mut options = vec![tr!("ui.design_properties.compression_default", choice = &follows).to_string()];
    for choice in Choice::ALL {
        levels.push(Some(choice.level()));
        options.push(name(choice));
    }
    for level in [d.opened_level, d.level].into_iter().flatten() {
        if !levels.contains(&Some(level)) {
            levels.push(Some(level));
            options.push(tr!("ui.design_properties.compression_level", level = &level.to_string()).to_string());
        }
    }
    let was = levels.iter().position(|level| *level == d.level).unwrap_or(0);
    let mut selected = was;
    let labels: Vec<&str> = options.iter().map(String::as_str).collect();
    let label = tr!(app, "prefs.saved_model_compression").to_string();
    let tip = tr!(app, "ui.design_properties.compression_tip").to_string();
    ui_kit::row(ui, &label, |ui| ui_kit::dropdown(ui, "sc_design_properties_compression", &mut selected, &labels)).on_hover_text(tip);
    if selected != was {
        d.level = levels.get(selected).copied().flatten();
    }
}

/// Also save as STL, 3MF and STEP: one checkbox each, for this design only, off until ticked.
/// OK saves them in the design (`also_export`) with the other properties; every later save of
/// the design to its file also writes those formats beside it (`crate::also_export`).
fn also_save_rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut DesignProperties) {
    let tip = tr!(app, "ui.design_properties.also_save_tip").to_string();
    let labels = [
        ("design_properties:also_save_stl", tr!(app, "ui.design_properties.also_save_stl")),
        ("design_properties:also_save_3mf", tr!(app, "ui.design_properties.also_save_3mf")),
        ("design_properties:also_save_step", tr!(app, "ui.design_properties.also_save_step")),
    ];
    for ((handle, label), on) in labels.into_iter().zip(d.also.iter_mut()) {
        let response = ui_kit::checkbox(ui, label, on).backing_on_hover_text(&tip);
        crate::scenario::publish_target(handle, response.rect);
    }
}

/// Draw the window when it is open. Called once per frame.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut d) = app.design_properties.take() else { return };
    // A refused OK's message is about the fields it ran with (#641): once they change, it goes.
    if d.refused.as_ref().is_some_and(|(fields, level, also)| *fields != d.fields || *level != d.level || *also != d.also) {
        d.error = None;
        d.refused = None;
    }
    // A component deleted while its window is open closes it.
    if let Target::Component { id, .. } = &d.target
        && !app.session.doc.components.iter().any(|c| c.id == *id)
    {
        return;
    }
    let metadata = app.session.doc.metadata.clone();
    let component = d.edits_component();
    let title = match &d.target {
        Target::Design => solidcraft_ui_text::tr_label("Design Properties").to_string(),
        Target::Component { name, .. } => tr!(app, "ui.part_properties.title", name = name).to_string(),
    };
    let window_id = match &d.target {
        Target::Design => egui::Id::unique("sc_design_properties"),
        Target::Component { id, .. } => egui::Id::unique(("sc_part_properties", *id)),
    };
    let window = ui_kit::Window::new(window_id, "settings", &title).fields();
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let window = window.placed(pivot, at);
    let (closed, action) = window.show(ctx, true, |ui| {
        if component {
            for (i, key) in crate::bom_panel::edit_keys().enumerate() {
                let label = crate::bom_panel::field_label(key);
                let Some(field) = d.fields.get_mut(i) else { continue };
                if key == FINISH {
                    ui_kit::row(ui, label, |ui| {
                        crate::finish_field::editor(ui, "part_properties", field, &mut app.preferences.own_finishes, ui_kit::scrollable_text_field)
                    });
                } else {
                    ui_kit::row(ui, label, |ui| ui_kit::scrollable_text_field(ui, field, ""));
                }
            }
        } else {
            ui_kit::text(ui, tr!(app, "ui.design_properties.whole_design"), ui_kit::Text::Note("design-properties-whole-design"));
            if app.session.active_component != 0
                && let Some(active) = app.session.doc.components.iter().find(|c| c.id == app.session.active_component)
            {
                let hint = tr!(app, "ui.design_properties.active_component", name = &active.name);
                ui_kit::text(ui, &hint, ui_kit::Text::Note("design-properties-active-component"));
            }
            for (i, k) in keys(Owner::Design).enumerate() {
                let (key, label) = (k.name, solidcraft_ui_text::tr_by_id(k.label));
                let Some(field) = d.fields.get_mut(i) else { continue };
                if key == DESCRIPTION {
                    ui_kit::multiline_text_field(ui, label, egui::Id::unique(("sc_design_properties", key)), field);
                } else if key == FINISH {
                    ui_kit::row(ui, label, |ui| {
                        crate::finish_field::editor(ui, "design_properties", field, &mut app.preferences.own_finishes, ui_kit::scrollable_text_field)
                    });
                } else {
                    ui_kit::row(ui, label, |ui| ui_kit::scrollable_text_field(ui, field, ""));
                }
                // Saved by another tool as something other than text: kept unless typed over.
                if metadata.get(key).is_some() && metadata.text(key).is_none() && d.opened.get(i).is_some_and(String::is_empty) {
                    ui_kit::caption(ui, label, tr!("ui.design_properties.not_text"));
                }
            }
            ui_kit::text(ui, tr!("ui.design_properties.exports"), ui_kit::Text::Note("exports"));
            compression_row(app, ui, &mut d);
            also_save_rows(app, ui, &mut d);
            let others: Vec<(&String, &Value)> = metadata.others().collect();
            if !others.is_empty() {
                let heading = format!("{} ({})", tr!("ui.design_properties.others"), others.len());
                ui_kit::section(ui, "sc_design_properties_others", &heading, false, |ui| {
                    ui_kit::text(ui, tr!("ui.design_properties.others_note"), ui_kit::Text::Note("others"));
                    egui::ScrollArea::vertical().max_height(ui_kit::row_height() * OTHERS_ROWS).show(ui, |ui| {
                        for (key, value) in others {
                            ui_kit::row(ui, key, |ui| ui_kit::text(ui, &preview(value), ui_kit::Text::Cell));
                        }
                    });
                });
            }
        }
        if let Some(error) = &d.error {
            ui_kit::text(ui, error, ui_kit::Text::Report("error", true));
        }
    });
    if closed || action == ui_kit::Action::Cancel || (action == ui_kit::Action::Ok && apply(app, &mut d)) {
        return;
    }
    app.design_properties = Some(d);
}

/// Open the Properties window on `command`'s reply (`component.properties`,
/// `occurrence.properties` or `inspect.measure`), titled with the reply's name, else `fallback`.
/// A refusal goes to the status line.
pub fn open_object(app: &mut SolveApp, command: &str, params: &Value, fallback: String) {
    close_object(app);
    app.menu.props_follows = Some(app.session.selection.clone());
    app.menu.props_of = Some(Asked { command: command.to_string(), params: params.clone(), fallback: fallback.clone(), design: design(app) });
    // A large assembly takes seconds to measure, which froze the window (#5203): measured on a
    // copy beside it, the card shows when done. Headless and in tests (no wait set), here.
    // The worker reports how many bodies it has measured, and stops when the card closes (#8706).
    let progress = Arc::new(Progress::default());
    // Tests hold the reply until let go (`apply_gate`), so a window thread held up under load
    // cannot find the measurement already in where the card should still be measuring.
    #[cfg(test)]
    let gate = app.apply_gate.clone();
    let hold = move || {
        #[cfg(test)]
        if let Some(gate) = gate
            && let Ok(gate) = gate.lock()
        {
            let _ = gate.recv();
        }
    };
    if let Some(wait) = app.apply_off_thread
        && let Some(rx) = measure_beside(app.session.scratch(), command, params, progress.clone(), hold)
    {
        match rx.recv_timeout(wait) {
            Ok(reply) => opened(app, reply, fallback),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => app.menu.props_measuring = Some(Measuring { fallback, rx, progress }),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => app.set_status(tr!(app, "ui.properties.measuring_failed").to_string(), true),
        }
        return;
    }
    let reply = app.session.execute(command, params).map_err(|e| e.to_string());
    opened(app, reply, fallback);
}

/// Close the Properties card, and drop a measurement still running for it.
pub fn close_object(app: &mut SolveApp) {
    app.menu.props = None;
    app.menu.props_measuring = None;
    app.menu.props_follows = None;
    app.menu.props_of = None;
    app.menu.props_axis = AxisFocus::default();
}

/// The principal axis pointed out in the Properties window and in the view at once (#45711), by its
/// place (from 0): the one whose row, moment or line is under the pointer, else the one whose value
/// or number has the keyboard focus, else the one kept by a click on its number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AxisFocus {
    row: Option<usize>,
    line: Option<usize>,
    /// The line under the pointer in the views drawn so far this frame, from the one view that has
    /// the pointer; `line` follows it when all are drawn ([`views_drawn`]).
    line_now: Option<usize>,
    focus: Option<usize>,
    kept: Option<usize>,
}

impl AxisFocus {
    fn lit(self) -> Option<usize> {
        self.row.or(self.line).or(self.focus).or(self.kept)
    }
}

/// After the window drew all its views: the axis whose line is under the pointer is the one a view
/// found this frame, so none stays when the pointer left them all or its view closed.
pub(crate) fn views_drawn(app: &mut SolveApp, ctx: &egui::Context) {
    let axis = &mut app.menu.props_axis;
    let now = axis.line_now.take();
    if axis.line != now {
        // The views drawn before the one with the pointer show the change in the next frame.
        axis.line = now;
        ctx.request_repaint();
    }
}

/// Esc lets go of the axis kept in the Properties window before it closes the window. Whether it
/// took the key.
pub(crate) fn let_go_of_axis_on_escape(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let kept = app.menu.props.is_some() && app.menu.props_axis.kept.is_some();
    if !kept || app.tool.is_some() || app.dialog.is_some() || ui_kit::Menu::any_open(ctx) {
        return false;
    }
    let taken = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if taken {
        app.menu.props_axis.kept = None;
    }
    taken
}

/// The principal axes of what the window measured, and which of them the body does not single out.
struct Principal {
    axes: [Vec3; 3],
    /// Whether the moments of the first two, and of the last two, are equal.
    equal: [bool; 2],
}

impl Principal {
    fn of(v: &Value) -> Option<Principal> {
        let three = |key: &str| v["total"][key].as_array().filter(|a| a.len() == 3);
        let axes: Vec<Vec3> = three("principal_axes")?.iter().filter_map(point).collect();
        let moments: Vec<f64> = three("principal_moments_g_mm2")?.iter().filter_map(Value::as_f64).collect();
        let equal = inertia::equal_moments(&moments.try_into().ok()?, inertia::EQUAL_MEASURED);
        Some(Principal { axes: axes.try_into().ok()?, equal })
    }

    /// Whether the `n`th axis is the only one for its moment. With equal moments the reply still
    /// names an axis for each, picked from all those the moments share.
    fn is_unique(&self, n: usize) -> bool {
        match n {
            0 => !self.equal[0],
            1 => self.equal == [false; 2],
            _ => !self.equal[1],
        }
    }

    /// The unique axis across which two equal moments share a plane.
    fn across(&self) -> Option<usize> {
        match self.equal {
            [true, false] => Some(2),
            [false, true] => Some(0),
            _ => None,
        }
    }

    /// Whether the view has anything to show for the axes: nothing when all three moments are equal.
    fn is_shown(&self) -> bool {
        self.equal != [true; 2]
    }

    /// Whether pointing at the `lit` axis points at the `n`th too: itself, and those that share its
    /// moment.
    fn together(&self, n: usize, lit: Option<usize>) -> bool {
        lit.is_some_and(|lit| lit == n || !self.is_unique(lit) && !self.is_unique(n))
    }

    /// What the `n`th axis' row says instead of a vector when its direction is not unique.
    fn any_direction(&self, n: usize) -> Option<String> {
        match self.across() {
            _ if self.is_unique(n) => None,
            Some(across) => Some(tr!("ui.properties.axis_any_across", number = &(across + 1).to_string())),
            None => Some(tr!("ui.properties.axis_any").to_string()),
        }
    }
}

/// What the Properties window measured, and the design it measured.
pub struct Asked {
    command: String,
    params: Value,
    fallback: String,
    design: (String, usize, u64),
}

/// The design as the quick readout keys its measurement: the document, its address and the
/// model's revision (selecting or hiding an item leaves it).
fn design(app: &SolveApp) -> (String, usize, u64) {
    (app.session.document_id.clone(), Arc::as_ptr(&app.session.doc) as usize, app.session.model_revision())
}

/// The open window follows the design too: a parameter edited, undo, a script or an agent
/// changing what it measured measures it again, so the card never shows the design as it was.
fn follow_design(app: &mut SolveApp) {
    // Closed, or refused: nothing is shown to follow it.
    if app.menu.props.is_none() && app.menu.props_measuring.is_none() {
        return;
    }
    let Some(asked) = app.menu.props_of.as_ref().filter(|asked| asked.design != design(app)) else { return };
    let (command, params, fallback) = (asked.command.clone(), asked.params.clone(), asked.fallback.clone());
    // A deleted component's window closes: the number it was asked by could else be read as
    // the name of another component.
    let gone = |id: u64| id != 0 && !app.session.doc.components.iter().any(|c| c.id == id);
    if command == "component.properties" && params["component"].as_u64().is_some_and(gone) {
        close_object(app);
        return;
    }
    open_object(app, &command, &params, fallback);
}

/// What Properties measures for `selection`: the one placement selected, several placements
/// together (each in a row of its own, #32005), or the bodies when only bodies are selected.
/// Nothing for an empty selection or one of faces, edges or sketches, nor for placements of
/// which one is inside another (its bodies would count twice).
fn selected_object(selection: &[solidcraft_engine::Sel]) -> Option<(&'static str, Value, String)> {
    use solidcraft_engine::Sel;
    if let [Sel::Occurrence { path }] = selection
        && !path.is_empty()
    {
        return Some(("occurrence.properties", json!({"occurrence": path.last(), "path": path}), String::new()));
    }
    let placements: Option<Vec<&Vec<u64>>> =
        selection.iter().map(|s| if let Sel::Occurrence { path } = s { Some(path).filter(|p| !p.is_empty()) } else { None }).collect();
    if let Some([first, rest @ ..]) = placements.as_deref()
        && !rest.is_empty()
    {
        let nested = placements.iter().flatten().any(|a| placements.iter().flatten().any(|b| a.len() > b.len() && a.starts_with(b)));
        if nested {
            return None;
        }
        let fallback = tr!("properties.placements_count", count = &selection.len().to_string());
        return Some(("occurrence.properties", json!({"occurrence": first.last(), "path": first, "with": rest}), fallback));
    }
    let bodies: Vec<&str> = selection.iter().map(|s| if let Sel::Body { name } = s { Some(name.as_str()) } else { None }).collect::<Option<_>>()?;
    let fallback = match bodies.as_slice() {
        [] => return None,
        [one] => one.to_string(),
        many => format!("{} bodies", many.len()),
    };
    Some(("inspect.measure", json!({ "bodies": bodies }), fallback))
}

/// The open Properties window follows the selection: selecting another placement, or other
/// bodies, shows theirs, so two parts are compared without reopening it. A selection with
/// nothing to measure leaves the window as it is.
fn follow_selection(app: &mut SolveApp) {
    let Some(seen) = &app.menu.props_follows else { return };
    if *seen == app.session.selection {
        return;
    }
    match selected_object(&app.session.selection) {
        Some((command, params, fallback)) => open_object(app, command, &params, fallback),
        None => app.menu.props_follows = Some(app.session.selection.clone()),
    }
}

/// A Properties measurement running beside the window (#5203): the card's title when the reply
/// has no name, the reply to come, and how far the worker is (#8706).
pub struct Measuring {
    fallback: String,
    rx: std::sync::mpsc::Receiver<Result<Value, String>>,
    /// The worker's progress; cancelling it stops the measuring at its next body.
    progress: Arc<Progress>,
}

impl Measuring {
    /// Bodies measured so far and how many there are (none before the worker counts them).
    pub fn bodies(&self) -> Option<(usize, usize)> {
        self.progress.work().filter(|(stage, _, _)| *stage == "measuring").map(|(_, done, total)| (done, total))
    }
}

impl Drop for Measuring {
    /// A card closed (or a design switched away from) stops its measuring, which on a large
    /// assembly would otherwise run on for minutes (#8706).
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

/// Show `reply` in the card, titled with its name (else `fallback`); a refusal goes to the
/// status line.
fn opened(app: &mut SolveApp, reply: Result<Value, String>, fallback: String) {
    match reply {
        Ok(v) => {
            // Several placements measured together are titled by their count, not the first's name.
            let several = v["placements"].as_array().is_some_and(|rows| rows.len() > 1) && !fallback.is_empty();
            let title = v["name"].as_str().filter(|_| !several).map(str::to_string).unwrap_or(fallback);
            app.menu.props = Some((title, v));
        }
        Err(e) => {
            // No window came up: there is nothing to follow the selection (#24463).
            app.menu.props_follows = None;
            app.set_status(e, true);
        }
    }
}

/// Run `command` on `copy` on a worker, watched by `progress`; the reply comes on the returned
/// channel once `hold` returns (which only tests make wait).
#[cfg(not(target_arch = "wasm32"))]
fn measure_beside(
    mut copy: solidcraft_engine::Session,
    command: &str,
    params: &Value,
    progress: Arc<Progress>,
    hold: impl FnOnce() + Send + 'static,
) -> Option<std::sync::mpsc::Receiver<Result<Value, String>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (command, params) = (command.to_string(), params.clone());
    std::thread::Builder::new()
        .name("properties".into())
        .spawn(move || {
            let reply = solidcraft_engine::doc::progress::watch(progress, || copy.execute(&command, &params));
            hold();
            let _ = tx.send(reply.map_err(|e| e.to_string()));
        })
        .ok()?;
    Some(rx)
}

/// No threads on the web: measured here.
#[cfg(target_arch = "wasm32")]
fn measure_beside(
    _copy: solidcraft_engine::Session,
    _command: &str,
    _params: &Value,
    _progress: Arc<Progress>,
    _hold: impl FnOnce() + Send + 'static,
) -> Option<std::sync::mpsc::Receiver<Result<Value, String>>> {
    None
}

/// While a measurement runs beside the window: a card saying so (Close drops it), and the
/// Properties card in its place once the reply is in.
fn show_measuring(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut m) = app.menu.props_measuring.take() else { return };
    match m.rx.try_recv() {
        Ok(reply) => return opened(app, reply, std::mem::take(&mut m.fallback)),
        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
            app.menu.props_follows = None;
            return app.set_status(tr!(app, "ui.properties.measuring_failed").to_string(), true);
        }
        Err(std::sync::mpsc::TryRecvError::Empty) => {}
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    // How far it is, once the worker has counted the bodies (#8706).
    let bodies = m.bodies();
    let heading = tr!(app, "ui.properties").to_string();
    let text = match bodies {
        Some((done, total)) => tr!("ui.properties.measuring_bodies", done = &done.to_string(), total = &total.to_string()),
        None => tr!(app, "ui.properties.measuring").to_string(),
    };
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_props"), "settings", &heading).actions("", "ui.close", None).show(ctx, true, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui_kit::text(ui, &text, ui_kit::Text::Note("measuring"));
            });
            if let Some((done, total)) = bodies.filter(|(_, total)| *total > 0) {
                ui_kit::progress(ui, "properties_measuring", done as f32 / total as f32);
            }
        });
    if closed || action == ui_kit::Action::Cancel {
        // Closed while measuring: it stays closed at the next selection (#24463).
        app.menu.props_follows = None;
    } else {
        app.menu.props_measuring = Some(m);
    }
}

/// The window on the several placements selected, measured together (#32005); `clicked` (a
/// path of occurrence ids, the Browser row whose menu asked) must be one of them. Whether it
/// opened: not for one placement, a selection of other things, or one placement inside another.
pub(crate) fn open_selected_placements(app: &mut SolveApp, clicked: Option<&Value>) -> bool {
    use solidcraft_engine::Sel;
    let selection = &app.session.selection;
    if !matches!(selection.as_slice(), [Sel::Occurrence { .. }, Sel::Occurrence { .. }, ..]) {
        return false;
    }
    let holds = |path: &Value| selection.iter().any(|s| matches!(s, Sel::Occurrence { path: p } if json!(p) == *path));
    if clicked.is_some_and(|path| !holds(path)) {
        return false;
    }
    let Some((command, params, fallback)) = selected_object(selection) else { return false };
    open_object(app, command, &params, fallback);
    true
}

/// Inspect → Measure → Properties (#8095): the window of the one selected placement, or of the
/// several selected together (#32005), else of the active component (at the root, the whole
/// design).
pub fn open_selected(app: &mut SolveApp) {
    if open_selected_placements(app, None) {
        return;
    }
    let (command, params) = match app.session.selection.as_slice() {
        [solidcraft_engine::Sel::Occurrence { path }] if !path.is_empty() => {
            ("occurrence.properties", json!({"occurrence": path.last(), "path": path}))
        }
        // Named, so the card stays this component's when another one is activated.
        _ => ("component.properties", json!({"component": app.session.active_component})),
    };
    open_object(app, command, &params, String::new());
}

/// A reply's 3 × 3 tensor, row by row.
fn tensor(v: &Value) -> Option<[[f64; 3]; 3]> {
    let row = |r: &Value| -> Option<[f64; 3]> { Some([r.get(0)?.as_f64()?, r.get(1)?.as_f64()?, r.get(2)?.as_f64()?]) };
    Some([row(v.get(0)?)?, row(v.get(1)?)?, row(v.get(2)?)?])
}

fn point(v: &Value) -> Option<Vec3> {
    Some(Vec3::new(v.get(0)?.as_f64()?, v.get(1)?.as_f64()?, v.get(2)?.as_f64()?))
}

/// `x` with the length decimals, or with more where those would leave fewer than three
/// significant digits; never a signed zero.
fn number_text(app: &SolveApp, x: f64) -> String {
    let decimals = i32::from(app.preferences.length_decimals.min(8));
    let lead = if x == 0.0 || !x.is_finite() { 0 } else { x.abs().det_log10().floor() as i32 };
    let digits = decimals.max(2 - lead).clamp(0, 12);
    let x = if x.abs() < 0.5 * 10f64.det_powi(-digits) { 0.0 } else { x };
    format!("{x:.*}", digits as usize)
}

/// The tensor the window shows (#8095): in g × the design's length unit squared, with the
/// products of inertia that are round-off against the largest entry as zero.
fn shown_tensor(app: &SolveApp, total: &Value) -> Option<[[f64; 3]; 3]> {
    let k = crate::prefs::unit_scale(&app.session.doc.units).0;
    let i = tensor(&total["inertia_g_mm2"])?.map(|r| r.map(|x| x * k * k));
    let largest = i.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs()));
    Some(i.map(|r| r.map(|x| if x.abs() <= 1e-9 * largest { 0.0 } else { x })))
}

/// What Copy matrix puts on the clipboard: the shown tensor's rows at full precision, the values
/// tab-separated, so it pastes as a 3 × 3 grid into a spreadsheet and splits easily in code.
fn tensor_text(t: &[[f64; 3]; 3]) -> String {
    t.iter().map(|r| r.map(|x| x.to_string()).join("\t")).collect::<Vec<_>>().join("\n")
}

/// What an inertia cell reads as: its entry's name from the row's label ("Ixx, Ixy, Ixz") and its
/// value, or the row's label and the cell's place when the label does not name each cell (the
/// principal moments).
fn cell_name(label: &str, cells: usize, i: usize, value: &str) -> String {
    let names: Vec<&str> = label.split(',').map(str::trim).collect();
    match names.get(i) {
        Some(name) if names.len() == cells => format!("{name}: {value}"),
        _ => format!("{label} {}: {value}", i + 1),
    }
}

/// A row under Moment of inertia.
struct InertiaRow {
    label: String,
    cells: Vec<String>,
    marks: Marks,
}

/// Which principal axis an [`InertiaRow`] is about (#45711).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marks {
    /// None: the tensor.
    None,
    /// Each cell one: the principal moments.
    Cells,
    /// The whole row one: its direction, or that it has none of its own.
    Row(usize),
}

/// The rows under Moment of inertia (#8095): label and cells, the tensor's three first.
fn inertia_rows(app: &SolveApp, v: &Value) -> Vec<InertiaRow> {
    let total = &v["total"];
    let k = crate::prefs::unit_scale(&app.session.doc.units).0;
    let Some(i) = shown_tensor(app, total) else {
        return Vec::new();
    };
    let mut rows: Vec<InertiaRow> = ["x", "y", "z"]
        .iter()
        .zip(i)
        .map(|(axis, r)| {
            let label = app.tr_by_id(&format!("ui.properties.inertia_{axis}")).to_string();
            InertiaRow { label, cells: r.map(|x| number_text(app, x)).to_vec(), marks: Marks::None }
        })
        .collect();
    let principal = Principal::of(v);
    if let Some(moments) = total["principal_moments_g_mm2"].as_array() {
        let cells = moments.iter().map(|m| number_text(app, m.as_f64().unwrap_or(f64::NAN) * k * k)).collect();
        let marks = if principal.is_some() { Marks::Cells } else { Marks::None };
        rows.push(InertiaRow { label: tr!(app, "ui.properties.principal_moments").to_string(), cells, marks });
    }
    for (n, axis) in principal.iter().flat_map(|p| p.axes.iter().enumerate()) {
        let vector = || [axis.x, axis.y, axis.z].map(|x| format!("{:.4}", if x.abs() < 5e-5 { 0.0 } else { x })).to_vec();
        let any = principal.as_ref().and_then(|p| p.any_direction(n));
        rows.push(InertiaRow { label: axis_label(n), cells: any.map_or_else(vector, |any| vec![any]), marks: Marks::Row(n) });
    }
    rows
}

/// The window's title: just Properties for the whole design (its name would only be the
/// file's), else with the name of the component, placement or bodies it measured.
fn window_title(title: &str, v: &Value) -> String {
    if v["component"].as_u64() == Some(0) { tr!("ui.properties").to_string() } else { tr!("properties.title", name = title) }
}

/// The centre of mass the window shows, its principal axes when it has them, and how long to
/// draw them: a third of the bounding box's diagonal.
fn centre_and_axes(v: &Value) -> Option<(Vec3, Vec<Vec3>, f64)> {
    let total = &v["total"];
    let bodies = v["bodies"].as_array();
    let geometry = if total["center_of_mass"].is_array() { total } else { bodies.filter(|b| b.len() == 1)?.first()? };
    let centre = point(&geometry["center_of_mass"])?;
    let axes = total["principal_axes"].as_array().into_iter().flatten().filter_map(point).collect();
    let reach = point(&geometry["bbox"]["max"]).zip(point(&geometry["bbox"]["min"])).map(|(a, b)| (a - b).len() / 3.0);
    Some((centre, axes, reach.filter(|r| r.is_finite() && *r > 0.0).unwrap_or(10.0)))
}

/// What the view writes at the tip of the `n`th principal axis (from 0): the name of the
/// window's row for it, so the line cannot be taken for a coordinate axis (#24488).
fn axis_label(n: usize) -> String {
    tr!("ui.properties.principal_axis", number = &(n + 1).to_string())
}

/// How far from a principal axis' line in the view the pointer still points at it, in points.
const LINE_REACH: f32 = 6.0;
/// The sides of the circle drawn for two equal moments.
const CIRCLE_SIDES: usize = 64;

/// The circle through the ends of the two axes that share the plane across the `across`th, on the
/// screen: any direction in it is as good as the two the reply names.
fn shared_circle(principal: &Principal, across: usize, centre: Vec3, reach: f64, proj: &Proj) -> Option<Vec<egui::Pos2>> {
    let [u, v] = [(across + 1) % 3, (across + 2) % 3].map(|n| principal.axes[n] * reach);
    chorded_circle(centre, u, v, CIRCLE_SIDES).into_iter().map(|p| proj.to_screen(p)).collect()
}

/// While the Properties window is open: its centre of mass, with each principal axis standing
/// out of it (#8095) in the principal axis colours, never the X, Y and Z ones, and named at its
/// tip as the window's row names it, "Principal axis 1" (#24488), beside the number the row has
/// (#45711). The axis pointed out in the window is drawn heavier and the others dimmed; pointing at
/// a line points out its row. Two equal moments have a circle instead of lines, and three nothing:
/// the body has no such axis of its own.
pub fn overlay(app: &mut SolveApp, painter: &egui::Painter, proj: &Proj) {
    let measured = app.menu.props.as_ref().and_then(|(_, v)| Some((centre_and_axes(v)?, Principal::of(v))));
    let Some(((centre, _, reach), principal)) = measured else { return };
    let Some(at) = proj.to_screen(centre) else { return };
    let ctx = painter.ctx().clone();
    let pointer = ctx.input(|i| (!i.pointer.any_down()).then(|| i.pointer.hover_pos()).flatten());
    let pointer = pointer.filter(|p| painter.clip_rect().contains(*p) && ctx.layer_id_at(*p) == Some(painter.layer_id()));
    let tk = solidcraft_theme::Tokens::view();
    if let Some(principal) = &principal {
        let circle = principal.across().and_then(|across| shared_circle(principal, across, centre, reach, proj));
        let tips = [0, 1, 2].map(|n| principal.is_unique(n).then(|| proj.to_screen(centre + principal.axes[n] * reach)).flatten());
        let mut line = app.menu.props_axis.line;
        // Only the view with the pointer says which line is under it.
        if let Some(p) = pointer {
            let away = |a: egui::Pos2, b: egui::Pos2| crate::viewport::seg_dist(p, a, b);
            let lines = tips.iter().enumerate().filter_map(|(n, tip)| Some((n, away(at, (*tip)?))));
            // Its sides, from the last corner back to the first too.
            let sides = |c: &[egui::Pos2]| c.iter().zip(c.iter().cycle().skip(1)).map(|(a, b)| away(*a, *b)).fold(f32::INFINITY, f32::min);
            let circles = circle.iter().zip(principal.across()).map(|(c, across)| ((across + 1) % 3, sides(c)));
            line = lines.chain(circles).filter(|(_, d)| *d <= LINE_REACH).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, _)| n);
            app.menu.props_axis.line_now = line;
        }
        let lit = AxisFocus { line, ..app.menu.props_axis }.lit();
        let look = |n: usize| {
            let (on, colour) = (principal.together(n, lit), tk.principal_axes()[n]);
            let colour = if lit.is_some() && !on { colour.gamma_multiply(0.6) } else { colour };
            (ui_kit::NumberMark { number: n + 1, colour, lit: on, kept: false }, Stroke::new(if on { 4.0 } else { 2.0 }, colour))
        };
        let named = |tip: egui::Pos2, text: String, colour| {
            let size = if lit.is_some() { tk.font_body } else { tk.font_small };
            painter.text(tip, Align2::LEFT_CENTER, text, FontId::proportional(size), colour)
        };
        let gap = egui::vec2(ui_kit::NumberMark::RADIUS + tk.space_4, 0.0);
        if let (Some(circle), Some(across)) = (circle, principal.across()) {
            let [first, second] = if across == 0 { [1, 2] } else { [0, 1] };
            let ((mark, stroke), (other, _)) = (look(first), look(second));
            // Their numbers side by side where the circle is furthest right, on no axis of their own.
            let right = circle.iter().copied().fold(at, |a, b| if b.x > a.x { b } else { a });
            painter.add(egui::Shape::closed_line(circle, stroke));
            mark.paint(painter, right, tk.panel);
            other.paint(painter, right + 2.0 * gap, tk.panel);
            let text = tr!("ui.properties.principal_axes_shared", first = &(first + 1).to_string(), second = &(second + 1).to_string());
            named(right + 3.0 * gap, text, mark.colour);
        }
        for (n, tip) in tips.into_iter().enumerate() {
            let Some(tip) = tip else { continue };
            let (mark, stroke) = look(n);
            painter.line_segment([at, tip], stroke);
            mark.paint(painter, tip, tk.panel);
            named(tip + gap, axis_label(n), mark.colour);
        }
    }
    painter.circle(at, 6.0, tk.panel.gamma_multiply(0.8), Stroke::new(1.6, tk.accent));
    painter.line_segment([at - egui::vec2(10.0, 0.0), at + egui::vec2(10.0, 0.0)], Stroke::new(1.2, tk.accent));
    painter.line_segment([at - egui::vec2(0.0, 10.0), at + egui::vec2(0.0, 10.0)], Stroke::new(1.2, tk.accent));
}

/// Each item once, in the order first seen, with how many times it came. A properties reply
/// names a body once per placement, so a part placed 200 times comes 200 times.
fn counted<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut out: Vec<(&str, usize)> = Vec::new();
    let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for item in items {
        match at.get(item).and_then(|&i| out.get_mut(i)) {
            Some((_, count)) => *count += 1,
            None => {
                at.insert(item, out.len());
                out.push((item, 1));
            }
        }
    }
    out
}

/// `text`, with ` ×count` after it when it came more than once.
fn with_count(text: &str, count: usize) -> String {
    if count > 1 { format!("{text} ×{count}") } else { text.to_string() }
}

/// A body a reply left out of every total because it could not be measured (#24263).
struct Unmeasured {
    name: String,
    /// How many placements of it the reply named.
    count: usize,
    /// Why, when the reply says.
    reason: Option<String>,
}

impl Unmeasured {
    /// As the window names it: `Sliver ×200 (nonpositive mass or volume)`.
    fn text(&self) -> String {
        let named = with_count(&self.name, self.count);
        match self.reason.as_deref().filter(|r| !r.trim().is_empty()) {
            Some(reason) => format!("{named} ({})", crate::i18n::tr_diagnostic(reason)),
            None => named,
        }
    }
}

/// The engine's words for a body it could not measure, in every such warning.
const NOT_MEASURED: &str = "could not be measured";

/// Why `component.properties` could not measure `name`, read from its warning
/// "body `name` could not be measured (reason): it adds no mass"; none when no warning says so.
fn reason_in_warnings<'w>(warnings: &[&'w str], name: &str) -> Option<&'w str> {
    let head = format!("body `{name}` {NOT_MEASURED} (");
    warnings.iter().copied().find_map(|w| w.strip_prefix(head.as_str())?.strip_suffix("): it adds no mass"))
}

/// The bodies a reply left out of every total because they could not be measured, each once:
/// `component.properties` and `occurrence.properties` name a body once per placement, its reason
/// in its warning; `inspect.measure` gives each body once as `{body, reason}`.
fn unmeasured_bodies(v: &Value, warnings: &[&str]) -> Vec<Unmeasured> {
    let entries: &[Value] = v["unmeasured_bodies"].as_array().map(Vec::as_slice).unwrap_or_default();
    let names = entries.iter().filter_map(|b| b.as_str().or_else(|| b["body"].as_str()));
    counted(names)
        .into_iter()
        .map(|(name, count)| {
            let given = entries.iter().find(|b| b["body"].as_str() == Some(name)).and_then(|b| b["reason"].as_str());
            let reason = given.or_else(|| reason_in_warnings(warnings, name)).map(str::to_string);
            Unmeasured { name: name.to_string(), count, reason }
        })
        .collect()
}

/// The reply's warnings the window shows, each once: not those that only say a listed body could
/// not be measured, which the list of such bodies already says, with its reason.
fn other_warnings(warnings: &[&str], unmeasured: &[Unmeasured]) -> Vec<String> {
    let about_unmeasured = |w: &str| w.contains(NOT_MEASURED) && unmeasured.iter().any(|u| !u.name.is_empty() && w.contains(u.name.as_str()));
    let others = warnings.iter().copied().filter(|w| !about_unmeasured(w));
    counted(others).into_iter().map(|(w, count)| with_count(&crate::i18n::tr_diagnostic(w), count)).collect()
}

/// Draw the Properties window of the body or component the menu asked about (mass, volume,
/// area, centre of mass, bounding box and counts; a component's first moments and moment of
/// inertia; an occurrence's position and rotation), when it is open. Bodies left out of the
/// totals, and the reply's warnings, are said under them. Close dismisses it.
pub fn show_object(app: &mut SolveApp, ctx: &egui::Context) {
    follow_selection(app);
    follow_design(app);
    show_measuring(app, ctx);
    let Some((title, v)) = app.menu.props.clone() else { return };
    let number = |x: &Value, k: &str| x.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
    let mut rows: Vec<(&str, String)> = Vec::new();
    let total = &v["total"];
    let bodies = v["bodies"].as_array().cloned().unwrap_or_default();
    let skipped = total["open_bodies_skipped"].as_u64().unwrap_or(0);
    if let [b] = bodies.as_slice()
        && b["closed"] == true
    {
        rows.push(("Material", b["material"].as_str().unwrap_or_default().to_string()));
        rows.push(("Density", format!("{:.3} g/cm³", number(b, "density_g_cm3"))));
    }
    if !bodies.is_empty() && skipped == bodies.len() as u64 {
        rows.push(("", solidcraft_ui_text::tr_label("Open surface — no volume").to_string()));
    } else {
        rows.push(("Mass", crate::prefs::show_mass(app, number(total, "mass_g"))));
        if let Some(mass) = v["physical_override"]["mass"].as_f64() {
            // The override is in kilograms; it shows as the Mass row does.
            rows.push(("Mass override", crate::prefs::show_mass(app, mass * 1000.0)));
        }
        rows.push(("Volume", crate::prefs::show_mm(app, number(total, "volume_mm3"), 3)));
    }
    if skipped > 0 && skipped < bodies.len() as u64 {
        rows.push(("Open bodies (no volume)", skipped.to_string()));
    }
    rows.push(("Area", crate::prefs::show_mm(app, number(total, "area_mm2"), 2)));
    let geometry = if total.get("center_of_mass").is_some() { Some(total) } else { bodies.first().filter(|_| bodies.len() == 1) };
    if let Some(b) = geometry {
        let unit = crate::prefs::unit_scale(&app.session.doc.units).1;
        if let Some(c) = b["center_of_mass"].as_array() {
            let c: Vec<String> = c.iter().map(|x| crate::prefs::show_mm_bare(app, x.as_f64().unwrap_or(f64::NAN))).collect();
            rows.push(("Center of mass", format!("({}) {unit}", c.join(", "))));
        }
        let (mn, mx) = (&b["bbox"]["min"], &b["bbox"]["max"]);
        if let (Some(a), Some(z)) = (mn.as_array(), mx.as_array()) {
            let d: Vec<String> =
                a.iter().zip(z).map(|(a, z)| crate::prefs::show_mm_bare(app, z.as_f64().unwrap_or(0.0) - a.as_f64().unwrap_or(0.0))).collect();
            rows.push(("Bounding box", format!("{} {unit}", d.join(" × "))));
        }
    }
    rows.push(("Faces / edges / vertices", format!("{} / {} / {}", total["faces"], total["edges"], total["vertices"])));
    // Several placements measured together (#32005): a row for each, its mass and volume, and
    // no Position and Rotation, which are one placement's.
    let together: Vec<(String, String)> = v["placements"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let name = row["name"].as_str().map(str::to_string).unwrap_or_else(|| row["occurrence"].to_string());
            (name, format!("{} · {}", crate::prefs::show_mass(app, number(row, "mass_g")), crate::prefs::show_mm(app, number(row, "volume_mm3"), 3)))
        })
        .collect();
    let together_title = tr!(app, "properties.placements").to_string();
    let placement = v.get("placement").filter(|_| together.is_empty()).cloned();
    let (k, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let first = point(&total["first_moment_g_mm"]).filter(|_| number(total, "mass_g") > 0.0).map(|m| {
        let m: Vec<String> = [m.x, m.y, m.z].iter().map(|x| number_text(app, x * k)).collect();
        format!("({}) g·{unit}", m.join(", "))
    });
    // #24263: a body that could not be measured is in none of the figures above, which then read
    // as the whole selection's unless the window says which bodies they leave out, and why.
    // A body is named once per placement in the reply: listed once here, with the count.
    let reply_warnings: Vec<&str> = v["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let unmeasured = unmeasured_bodies(&v, &reply_warnings);
    let unmeasured_text = (!unmeasured.is_empty()).then(|| {
        let named: Vec<String> = unmeasured.iter().map(Unmeasured::text).collect();
        tr!("ui.properties.unmeasured", bodies = &named.join(", "))
    });
    let warnings = other_warnings(&reply_warnings, &unmeasured);
    // The closed bodies whose mesh does not close, which leave the tensor unknown.
    let omitted: Vec<String> = counted(total["inertia_omitted_bodies"].as_array().into_iter().flatten().filter_map(Value::as_str))
        .into_iter()
        .map(|(name, count)| with_count(name, count))
        .collect();
    let omitted_text = (!omitted.is_empty()).then(|| tr!("ui.properties.inertia_omitted", bodies = &omitted.join(", ")));
    let inertia = inertia_rows(app, &v);
    let principal = Principal::of(&v);
    let mut axis = app.menu.props_axis;
    let mut pointed = Pointed::default();
    let note = tr!("ui.properties.inertia_note", unit = unit);
    // A component's closed bodies have mass, but a mesh that would not close gave no tensor.
    let unavailable = inertia.is_empty()
        && total["inertia_g_mm2"].is_null()
        && ((number(total, "mass_g") > 0.0 && total.get("first_moment_g_mm").is_some()) || omitted_text.is_some());
    let (first_label, section, unavailable_text) = (
        tr!(app, "ui.properties.first_moments").to_string(),
        tr!(app, "ui.properties.inertia").to_string(),
        tr!(app, "ui.properties.inertia_unavailable").to_string(),
    );
    let copy = shown_tensor(app, total).map(|t| tensor_text(&t));
    let copy_label = tr!(app, "ui.properties.copy_matrix").to_string();
    let copy_hint = tr!(app, "ui.properties.copy_value").to_string();
    let mut copied = false;
    let heading = window_title(&title, &v);
    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_props"), "settings", &heading).actions("", "ui.close", None).show(ctx, true, |ui| {
            // Each value copies itself as shown, unit and all, when clicked (#12218).
            for (label, value) in &rows {
                let label = solidcraft_ui_text::tr_label(label);
                let name = format!("{label}: {value}");
                ui_kit::row(ui, label, |ui| copied |= ui_kit::copy_cell(ui, value, &name, false, &copy_hint));
            }
            if let Some(text) = &unmeasured_text {
                ui_kit::text(ui, text, ui_kit::Text::Report("unmeasured_bodies", false));
            }
            for (n, warning) in warnings.iter().enumerate() {
                ui_kit::text(ui, warning, ui_kit::Text::Note(&format!("properties_warning_{n}")));
            }
            if let Some(placement) = &placement {
                copied |= show_placement(app, ui, placement, &copy_hint);
            }
            if let Some(first) = &first {
                let name = format!("{first_label}: {first}");
                ui_kit::row(ui, &first_label, |ui| copied |= ui_kit::copy_cell(ui, first, &name, false, &copy_hint));
            }
            if !together.is_empty() {
                ui_kit::section(ui, "sc_props_placements", &together_title, true, |ui| {
                    for (name, value) in &together {
                        let cell = format!("{name}: {value}");
                        ui_kit::row(ui, name, |ui| copied |= ui_kit::copy_cell(ui, value, &cell, false, &copy_hint));
                    }
                });
            }
            if !inertia.is_empty() || unavailable {
                ui_kit::section(ui, "sc_props_inertia", &section, true, |ui| {
                    if unavailable {
                        ui_kit::text(ui, &unavailable_text, ui_kit::Text::Note("inertia_unavailable"));
                        if let Some(text) = &omitted_text {
                            ui_kit::text(ui, text, ui_kit::Text::Note("inertia_omitted_bodies"));
                        }
                        return;
                    }
                    ui_kit::text(ui, &note, ui_kit::Text::Note("inertia_note"));
                    for (n, row) in inertia.iter().enumerate() {
                        copied |= inertia_row(ui, row, principal.as_ref(), &mut axis, &mut pointed, &copy_hint);
                        // Under the tensor's last row: copy it whole.
                        if n == 2
                            && let Some(text) = &copy
                        {
                            ui_kit::row(ui, "", |ui| {
                                let button = ui_kit::button(ui, &copy_label, ui_kit::Button::Small);
                                crate::scenario::publish_handle("properties:copy_inertia", button.rect.center());
                                if button.clicked() {
                                    ui.ctx().copy_text(text.clone());
                                }
                            });
                        }
                    }
                });
            }
        });
    if (axis.row, axis.focus) != (pointed.pointer, pointed.focus) {
        // The view draws the axis from it, and is drawn before the window.
        (axis.row, axis.focus) = (pointed.pointer, pointed.focus);
        ctx.request_repaint();
    }
    app.menu.props_axis = axis;
    if copied {
        app.set_status(tr!("ui.properties.value_copied"), false);
    }
    if closed || action == ui_kit::Action::Cancel {
        close_object(app);
    }
}

/// The principal axes the rows drawn so far point out: one by the pointer, one by the keyboard
/// focus. Apart, so a focused row drawn later does not take over from the one under the pointer.
#[derive(Default)]
struct Pointed {
    pointer: Option<usize>,
    focus: Option<usize>,
}

impl Pointed {
    /// `response` is a value or number of the `n`th axis.
    fn note(&mut self, response: &egui::Response, n: usize) {
        if response.hovered() {
            self.pointer = Some(n);
        }
        if response.has_focus() {
            self.focus = Some(n);
        }
    }
}

/// One row under Moment of inertia: its values, each of which copies itself, and the numbers of the
/// principal axes they are about (#45711). `pointed` becomes the axis whose value or number is under
/// the pointer or has the focus; a click on a number keeps its axis in `axis`, and another click
/// lets it go. Whether a value was copied.
fn inertia_row(
    ui: &mut egui::Ui,
    row: &InertiaRow,
    principal: Option<&Principal>,
    axis: &mut AxisFocus,
    pointed: &mut Pointed,
    copy_hint: &str,
) -> bool {
    let colours = solidcraft_theme::Tokens::get().principal_axes();
    let lit = axis.lit();
    let marked = principal.is_some_and(Principal::is_shown);
    let mut copied = false;
    let mut mark = |ui: &mut egui::Ui, n: usize, pointed: &mut Pointed| {
        let on = principal.is_some_and(|p| p.together(n, lit));
        let look = ui_kit::NumberMark { number: n + 1, colour: colours[n], lit: on, kept: axis.kept == Some(n) };
        let response = ui_kit::number_mark(ui, &look, &axis_label(n), tr!("ui.properties.axis_mark_tip"));
        if response.clicked() {
            axis.kept = (axis.kept != Some(n)).then_some(n);
        }
        pointed.note(&response, n);
    };
    // Each moment under the number of its axis: beside it, a long value would be cut off.
    if marked && row.marks == Marks::Cells {
        ui_kit::row(ui, tr!("ui.properties.principal_axes"), |ui| {
            ui.columns(row.cells.len(), |columns| {
                for (n, column) in columns.iter_mut().enumerate() {
                    mark(column, n, pointed);
                }
            });
        });
    }
    let count = row.cells.len();
    let area = ui_kit::row(ui, &row.label, |ui| {
        let area = ui.max_rect();
        ui.columns(count, |columns| {
            for (i, (column, cell)) in columns.iter_mut().zip(&row.cells).enumerate() {
                let about = match row.marks {
                    Marks::None => None,
                    Marks::Cells => Some(i),
                    Marks::Row(n) => Some(n),
                };
                // An axis' row starts with its number.
                let starts_with = about.filter(|_| marked && i == 0 && matches!(row.marks, Marks::Row(_)));
                column.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if let Some(n) = starts_with {
                        mark(ui, n, pointed);
                    }
                    if count == 1 {
                        ui_kit::text(ui, cell, ui_kit::Text::Cell);
                        return;
                    }
                    let name = cell_name(&row.label, count, i, cell);
                    let (response, was_copied) = ui_kit::copy_cell_response(ui, cell, &name, true, copy_hint);
                    copied |= was_copied;
                    if let Some(n) = about {
                        pointed.note(&response, n);
                    }
                });
            }
        });
        area
    });
    // The whole row of an axis points at it, its label too.
    if let Marks::Row(n) = row.marks
        && ui.rect_contains_pointer(egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), area.top()), area.max))
    {
        pointed.pointer = Some(n);
    }
    copied
}

/// Position and rotation of an occurrence, in its parent or in the world, and a copy of the
/// 3×4 matrix `occurrence.move` takes. Each value copies itself when clicked, as the rows above
/// do; whether one was copied.
fn show_placement(app: &SolveApp, ui: &mut egui::Ui, placement: &Value, copy_hint: &str) -> bool {
    let id = ui.make_persistent_id("sc_props_placement_frame");
    let mut frame = ui.data(|d| d.get_temp(id).unwrap_or(0usize)).min(1);
    let frames = [tr!(app, "ui.properties.frame_in_parent").to_string(), tr!(app, "ui.properties.frame_world").to_string()];
    ui_kit::row(ui, tr!(app, "ui.properties.frame"), |ui| {
        ui_kit::dropdown(ui, "sc_props_frame", &mut frame, &[frames[0].as_str(), frames[1].as_str()]);
    });
    ui.data_mut(|d| d.insert_temp(id, frame));
    let Some(pose) = placement.get(if frame == 0 { "in_parent" } else { "world" }) else { return false };
    let mut copied = false;
    let unit = crate::prefs::unit_scale(&app.session.doc.units).1;
    if let Some(p) = point(&pose["position"]) {
        let label = tr!(app, "ui.properties.position");
        let text = format!("({}) {unit}", [p.x, p.y, p.z].map(|x| crate::prefs::show_mm_bare(app, x)).join(", "));
        let name = format!("{label}: {text}");
        ui_kit::row(ui, label, |ui| copied |= ui_kit::copy_cell(ui, &text, &name, false, copy_hint));
    }
    if let (Some(axis), Some(angle)) = (point(&pose["axis"]), pose.get("angle_deg").and_then(Value::as_f64)) {
        let label = tr!(app, "ui.properties.rotation");
        let a = [axis.x, axis.y, axis.z].map(|x| number_text(app, x)).join(", ");
        let text = format!("{}° · ({a})", number_text(app, angle));
        let name = format!("{label}: {text}");
        ui_kit::row(ui, label, |ui| copied |= ui_kit::copy_cell(ui, &text, &name, false, copy_hint));
    }
    let Some(text) = matrix_copy(&pose["matrix"]) else { return copied };
    let copy_label = tr!(app, "ui.properties.copy_matrix").to_string();
    ui_kit::row(ui, "", |ui| {
        let button = ui_kit::button(ui, &copy_label, ui_kit::Button::Small);
        crate::scenario::publish_handle("properties:copy_placement", button.rect.center());
        if button.clicked() {
            ui.ctx().copy_text(text.clone());
        }
    });
    copied
}

/// The 3×4 matrix as `occurrence.move` takes it: three rows, translation in the last column.
fn matrix_copy(m: &Value) -> Option<String> {
    let rows = m.as_array().filter(|rows| rows.len() == 3)?;
    let mut out = Vec::with_capacity(3);
    for row in rows {
        let cells = row.as_array().filter(|cells| cells.len() == 4)?;
        let cells: Vec<String> = cells.iter().map(|n| n.as_f64().map(|x| x.to_string()).unwrap_or_else(|| "NaN".to_string())).collect();
        out.push(format!("[{}]", cells.join(", ")));
    }
    Some(format!("[{}]", out.join(", ")))
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath as _;
    use serde_json::json;
    use solidcraft_engine::geom::prelude::*;

    use crate::scenario::Harness;

    #[test]
    fn properties_note_a_mass_override_next_to_the_computed_mass() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Motor"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("component.physical_override", json!({"component": "Motor", "mass": 2.5})).unwrap();
        let measured = h.app.run("component.properties", json!({"component": "Motor"})).unwrap();
        h.app.menu.props = Some(("Motor".into(), measured));
        h.frames(2);
        assert!(h.widget("Mass").is_some());
        assert!(h.widget("Mass override").is_some());
    }

    #[test]
    fn open_surface_properties_show_area_without_volume_rows() {
        let mut h = Harness::new();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
            ("sketch.line", json!({"points": [[30, 0], [30, 40]], "ids": ["side"]})),
            ("sketch.finish", json!({})),
            ("surface.revolve", json!({"sketch": "Profile", "curves": ["side"], "axis": "y", "angle": "270 deg", "body_name": "OpenTube"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        let measured = h.app.run("inspect.measure", json!({"bodies": ["OpenTube"]})).unwrap();
        h.app.menu.props = Some(("OpenTube".into(), measured));
        h.frames(2);
        assert!(h.widget("Open surface — no volume").is_some());
        assert!(h.widget("Area").is_some());
        for label in ["Volume", "Density", "Mass", "Center of mass", "First moments", "Moment of inertia"] {
            assert!(h.widget(label).is_none(), "{label} must not be shown for an open surface");
        }
        assert!(h.widget("Open bodies (no volume)").is_none());
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Box"})).unwrap();
        let both = h.app.run("inspect.measure", json!({})).unwrap();
        h.app.menu.props = Some(("2 bodies".into(), both));
        h.frames(2);
        for label in ["Volume", "Mass", "Open bodies (no volume)"] {
            assert!(h.widget(label).is_some(), "{label} is shown for a solid with an open surface");
        }
    }

    #[test]
    fn the_mass_follows_the_mass_unit_and_decimals() {
        let defaults = crate::prefs::Prefs::default();
        assert_eq!((defaults.mass_unit.as_str(), defaults.mass_decimals), ("kg", 2), "kilograms at 2 decimals by default");
        let mut h = Harness::new();
        let measured = |grams: f64| json!({"bodies": [], "total": {"mass_g": grams, "volume_mm3": 1.0, "area_mm2": 1.0}});
        for (grams, unit, decimals, shown) in [
            (9420.0, "kg", 2, "9.42 kg"),
            (9420.0, "g", 1, "9420.0 g"),
            (9420.0, "lb", 2, "20.77 lb"),
            (1.29, "kg", 2, "0.0013 kg"),
            // A saved unit that isn't a mass unit: kilograms, at the decimals chosen. Too many
            // decimals: 8, as for a length.
            (9420.0, "mm", 3, "9.420 kg"),
            (9420.0, "kg", 40, "9.42000000 kg"),
        ] {
            (h.app.preferences.mass_unit, h.app.preferences.mass_decimals) = (unit.into(), decimals);
            h.app.menu.props = Some(("Plate".into(), measured(grams)));
            h.frames(2);
            assert!(h.widget(shown).is_some(), "{grams} g in {unit} at {decimals} places reads {shown}");
        }
        // A component's mass override (kilograms) follows the same setting.
        (h.app.preferences.mass_unit, h.app.preferences.mass_decimals) = ("g".into(), 1);
        let mut overridden = measured(9420.0);
        overridden["physical_override"] = json!({"mass": 2.5});
        h.app.menu.props = Some(("Motor".into(), overridden));
        h.frames(2);
        assert!(h.widget("2500.0 g").is_some(), "the 2.5 kg override in grams");
        assert_eq!(crate::prefs::show_mass(&h.app, f64::NAN), "—", "a mass that isn't a number");
    }

    #[test]
    fn active_form_refuses_the_properties_window_without_queuing_it() {
        let mut h = Harness::new();
        h.app.run("form.prototype.create", json!({"primitive":"box"})).unwrap();
        for command in ["document.metadata", "document.metadata.set"] {
            h.app.start(command);
            let (message, _, error) = h.app.status.as_ref().unwrap();
            assert!(*error);
            assert_eq!(message, tr!(h.app, "forms.context.finish_before_properties"));
            assert!(h.app.design_properties.is_none());
        }
        assert!(h.app.run("document.metadata", json!({})).unwrap()["metadata"].is_object());
        h.app.run("form.prototype.close", json!({})).unwrap();
        assert!(h.app.design_properties.is_none());
        h.app.start("document.metadata");
        assert!(h.app.design_properties.is_some());
    }

    #[test]
    fn the_window_edits_properties_in_one_undo_step_and_keeps_other_tools_data() {
        let mut h = Harness::new();
        h.app.run("document.metadata.set", json!({"values": {"author": "Jane", "com.acme.tool": {"id": 7}}})).unwrap();
        // A well-known key another tool saved as a number.
        h.app.session.doc_mut().metadata.0.insert("revision".into(), json!(3));
        let undo = h.app.session.undo.len();
        h.step(&json!({"start": "document.metadata.set"})).unwrap();
        assert!(h.app.design_properties.is_some(), "ui.start opens the window, it doesn't run the command");
        assert!(h.widget("Jane").is_some(), "the author's field");
        assert!(h.widget("Other tools' data (1)").is_some());
        let d = h.app.design_properties.as_mut().unwrap();
        assert_eq!(d.opened[2], "", "a number is not a revision");
        d.fields[0] = "ACME enclosures".into();
        d.fields[3] = String::new();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert!(h.app.design_properties.is_none());
        let m = &h.app.session.doc.metadata;
        assert_eq!(m.project(), Some("ACME enclosures"));
        assert_eq!(m.author(), None, "an emptied field removes the key");
        assert_eq!(m.get("revision"), Some(&json!(3)), "an untouched field keeps what another tool saved");
        assert_eq!(m.get("com.acme.tool"), Some(&json!({"id": 7})));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");

        // Cancel changes nothing; a refused value keeps the window open with the reason.
        h.step(&json!({"start": "document.metadata"})).unwrap();
        h.app.design_properties.as_mut().unwrap().fields[0] = "Other".into();
        h.frames(2);
        h.step(&json!({"widget": "Cancel"})).unwrap();
        assert!(h.app.design_properties.is_none());
        assert_eq!(h.app.session.doc.metadata.project(), Some("ACME enclosures"));
        h.step(&json!({"start": "document.metadata.set"})).unwrap();
        h.app.design_properties.as_mut().unwrap().fields[1] = "bad\u{7}".into();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        let d = h.app.design_properties.as_ref().expect("still open");
        assert!(d.error.as_deref().is_some_and(|e| e.contains("control character")), "{:?}", d.error);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        // Correcting the field takes the refusal away before OK is clicked again.
        h.app.design_properties.as_mut().unwrap().fields[1] = "PN-1".into();
        h.frames(2);
        let d = h.app.design_properties.as_ref().expect("still open");
        assert_eq!(d.error, None, "the message was about the control character, which is gone");
        // The message is about the fields OK ran with, as a dialog's is about its inputs (#641):
        // a change to another field takes it away too, and the next OK refuses again.
        h.app.design_properties.as_mut().unwrap().fields[1] = "bad\u{7}".into();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        let refused = h.app.design_properties.as_ref().expect("still open").error.clone();
        assert!(refused.as_deref().is_some_and(|e| e.contains("control character")), "{refused:?}");
        h.app.design_properties.as_mut().unwrap().fields[0] = "ACME".into();
        h.frames(2);
        let d = h.app.design_properties.as_ref().expect("still open");
        assert_eq!(d.error, None, "the fields differ from the refused ones");
        h.step(&json!({"widget": "OK"})).unwrap();
        let d = h.app.design_properties.as_ref().expect("still open: the part number is still refused");
        assert_eq!(d.error, refused, "the same reason again");
        assert_eq!(h.app.session.undo.len(), undo + 1, "nothing applied");
    }

    #[test]
    fn each_field_is_labelled_from_the_table_of_keys() {
        crate::i18n::install();
        use solidcraft_engine::doc::metadata::{KEYS, Owner, keys};
        let english = solidcraft_ui_text::Locale::for_language("en");
        for k in KEYS {
            assert_ne!(english.text(k.label), k.label, "`{}`'s label is in the English catalog", k.name);
        }
        let mut h = Harness::new();
        h.app.preferences.language = "en".into();
        // A key a newer SolidCraft might read: kept as another tool's data, never labelled as one of ours.
        h.app.session.doc_mut().metadata.0.insert("future_key".into(), json!("kept"));
        h.step(&json!({"start": "document.metadata"})).unwrap();
        h.frames(2);
        let labels: Vec<&str> = keys(Owner::Design).map(|k| english.text(k.label)).collect();
        assert_eq!(labels, ["Project", "Part number", "Revision", "Author", "Organization", "Description", "Material", "Finish", "License"]);
        for label in &labels {
            assert!(h.widget(label).is_some(), "{label}");
        }
        let d = h.app.design_properties.as_ref().unwrap();
        assert_eq!((d.opened.len(), d.fields.len()), (labels.len(), labels.len()), "a field for each key, none for others");
        assert!(h.widget("Other tools' data (1)").is_some(), "the unknown key is listed with other tools' data");
    }

    /// #8095: Inspect → Measure → Properties opens the window (it used to run the command and
    /// show nothing), with a component's first moments and moment of inertia; the view marks
    /// its centre of mass with three principal axes a third of the box's diagonal long.
    #[test]
    fn the_measure_panels_properties_button_opens_the_window_with_the_moment_of_inertia() {
        use cad_values::Vec3;
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        h.step(&json!({"start": "component.properties"})).unwrap();
        h.frames(2);
        let (_, v) = h.app.menu.props.clone().expect("the button opens the window");
        assert!(v["total"]["inertia_g_mm2"].is_array(), "{v}");
        for label in ["First moments", "Moment of inertia", "Ixx, Ixy, Ixz", "Izx, Izy, Izz", "Principal moments", "Principal axis 3"] {
            assert!(h.widget(label).is_some(), "{label}");
        }
        let (centre, axes, reach) = super::centre_and_axes(&v).unwrap();
        assert!((centre - Vec3::new(5.0, 10.0, 15.0)).len() < 1e-9, "{centre:?}");
        assert_eq!(axes, [Vec3::Z, Vec3::Y, Vec3::X * -1.0]);
        assert!((reach - 1400f64.sqrt() / 3.0).abs() < 1e-9, "{reach}");
        // #24488: each axis is named as its row and drawn in none of the X, Y and Z colours.
        assert_eq!(super::axis_label(2), "Principal axis 3");
        let tk = solidcraft_theme::Tokens::view();
        for colour in tk.principal_axes() {
            assert!(!tk.axes().contains(&colour), "{colour:?} is an X, Y or Z colour");
        }
        assert_eq!(super::window_title("Untitled", &v), "Properties", "the whole design's card has no file name in its title");

        // Copy matrix: the shown tensor, three tab-separated rows at full precision.
        // The card settles its size over a few frames: click where the button ends up.
        h.frames(3);
        let [x, y] = h.widget("Copy matrix").expect("the Copy matrix button");
        let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x": x, "y": y}));
        crate::control::handle(&mut h.app, &h.ctx, &request);
        let mut copied = Vec::new();
        for _ in 0..4 {
            h.frame();
            copied.extend(h.output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }));
        }
        let text = copied.last().expect("Copy matrix puts the tensor on the clipboard");
        let rows: Vec<Vec<f64>> = text.lines().map(|l| l.split('\t').map(|x| x.parse().unwrap()).collect()).collect();
        let want = super::shown_tensor(&h.app, &v["total"]).unwrap();
        assert_eq!(rows, want.map(|r| r.to_vec()).to_vec(), "{text}");
        let m = v["total"]["mass_g"].as_f64().unwrap();
        assert!((rows[0][0] - m * (400.0 + 900.0) / 12.0).abs() < 1e-6 * rows[0][0] && rows[0][1] == 0.0, "{text}");

        // #12218: a click on a value copies it as shown, and the status bar says so.
        let mass = crate::prefs::show_mass(&h.app, m);
        // It reads as what it is and its value.
        let [x, y] = h.widget(&format!("Mass: {mass}")).expect("the mass cell");
        let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x": x, "y": y}));
        crate::control::handle(&mut h.app, &h.ctx, &request);
        let mut copied = Vec::new();
        for _ in 0..4 {
            h.frame();
            copied.extend(h.output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }));
        }
        assert_eq!(copied.last(), Some(&mass), "the mass cell copies its text");
        assert_eq!(h.app.status.as_ref().map(|(text, ..)| text.as_str()), Some("Value copied"));
        h.step(&json!({"widget": "Close"})).unwrap();
        assert!(h.app.menu.props.is_none());

        // One selected placement: its own properties, by its path.
        let c = h.app.run("component.create", json!({"name": "Pin", "grounded": false})).unwrap();
        h.app.run("solid.cylinder", json!({"radius": 4, "height": 10, "base": [50, 0, 0]})).unwrap();
        let occurrence = c["occurrence"].as_u64().unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: vec![occurrence] }];
        h.step(&json!({"start": "component.properties"})).unwrap();
        let (title, v) = h.app.menu.props.clone().expect("the window opens on the placement");
        assert_eq!((title.as_str(), v["occurrence"].as_u64()), ("Pin:1", Some(occurrence)), "{v}");
        assert_eq!(super::window_title(&title, &v), "Properties: Pin:1", "a placement's card keeps its name");
        let (_, axes, _) = super::centre_and_axes(&v).unwrap();
        for (axis, want) in axes.iter().zip([Vec3::Z, Vec3::X, Vec3::Y]) {
            assert!((*axis - want).len() < 1e-9, "a round pin's axes are the world axes: {axes:?}");
        }
    }

    /// The Properties window of the one component `commands` make, placed by `to` when given.
    fn measured(commands: &[(&str, serde_json::Value)], to: Option<serde_json::Value>) -> Harness {
        let mut h = Harness::new();
        let made = h.app.run("component.create", json!({"name": "Part", "grounded": false})).unwrap();
        for (command, params) in commands {
            h.app.run(command, params.clone()).unwrap();
        }
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        if let Some(to) = to {
            h.app.run("occurrence.move", json!({"occurrence": made["occurrence"], "to_matrix": to})).unwrap();
        }
        h.app.run("view.fit", json!({})).ok();
        h.app.session.selection = vec![solidcraft_engine::Sel::Occurrence { path: vec![made["occurrence"].as_u64().unwrap()] }];
        h.step(&json!({"start": "component.properties"})).unwrap();
        h.frames(5);
        assert!(h.app.menu.props.is_some());
        h
    }

    fn at(h: &Harness, name: &str) -> egui::Pos2 {
        let [x, y] = h.widget(name).unwrap_or_else(|| panic!("no {name}"));
        egui::pos2(x as f32, y as f32)
    }

    fn point_at(h: &mut Harness, at: egui::Pos2) {
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frames(2);
    }

    fn click(h: &mut Harness, at: egui::Pos2) {
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            h.frame_with(vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }]);
        }
        h.frames(2);
    }

    fn escape(h: &mut Harness) {
        let key = egui::Key::Escape;
        h.frame_with(vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
        h.frames(2);
    }

    /// The heavy lines the view draws in the `n`th principal axis' colour, from end to end.
    fn heavy(h: &Harness, n: usize) -> Vec<[egui::Pos2; 2]> {
        let colour = solidcraft_theme::Tokens::view().principal_axes()[n];
        let lines =
            h.shapes.iter().filter_map(|s| if let egui::Shape::LineSegment { points, stroke } = &s.shape { Some((points, stroke)) } else { None });
        lines.filter(|(_, stroke)| stroke.width == 4.0 && stroke.color == colour).map(|(points, _)| *points).collect()
    }

    /// The circles the view draws for equal moments, by their stroke's width.
    fn circles(h: &Harness) -> Vec<f32> {
        let sides = |p: &egui::epaint::PathShape| p.closed && p.points.len() == super::CIRCLE_SIDES;
        h.shapes.iter().filter_map(|s| if let egui::Shape::Path(p) = &s.shape { sides(p).then_some(p.stroke.width) } else { None }).collect()
    }

    /// #45711: a principal moment, its axis' row and its line in the view point each other out, on
    /// a part with three different moments that is turned out of the world axes.
    #[test]
    fn a_principal_moment_points_out_its_axis_and_the_line_its_row() {
        use cad_values::Vec3;
        let (s, c) = 30f64.to_radians().det_sin_cos();
        let turned = json!([[c, -s, 0.0, 40.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]);
        let mut h = measured(&[("solid.box", json!({"length": 10, "width": 20, "height": 30}))], Some(turned));
        let (_, v) = h.app.menu.props.clone().unwrap();
        let principal = super::Principal::of(&v).unwrap();
        // The middle moment is about the part's width, which is 30° off the world's Y.
        assert!((principal.axes[1] - Vec3::new(-s, c, 0.0)).len() < 1e-9, "{:?}", principal.axes);
        assert_eq!((principal.equal, h.app.menu.props_axis), ([false; 2], super::AxisFocus::default()));
        assert!((0..3).all(|n| heavy(&h, n).is_empty()));

        // The part to the left of the window.
        h.call("ui.camera", json!({"target": [100.0, 11.0, 15.0], "yaw": 0.0, "pitch": 0.3, "distance": 150.0}));
        h.frames(3);
        let moment = at(&h, "Principal moments 2:");
        point_at(&mut h, moment);
        let lines = heavy(&h, 1);
        assert_eq!((h.app.menu.props_axis.lit(), lines.len()), (Some(1), 1));
        assert!(heavy(&h, 0).is_empty() && heavy(&h, 2).is_empty(), "the others stay as they are");
        let [from, to] = lines[0];
        let on_line = from + (to - from) * 0.7;

        // From the view: the row, by the line's own place.
        let away = at(&h, "Close");
        point_at(&mut h, away);
        assert_eq!(h.app.menu.props_axis.lit(), None);
        point_at(&mut h, on_line);
        assert_eq!((h.app.menu.props_axis.line, heavy(&h, 1).len()), (Some(1), 1), "{from:?} {to:?}");
        point_at(&mut h, on_line + egui::vec2(0.0, 200.0));
        assert_eq!(h.app.menu.props_axis.lit(), None);

        // A number of the vector points at its axis and still copies itself.
        let number = at(&h, "Principal axis 3 1:");
        point_at(&mut h, number);
        assert_eq!(h.app.menu.props_axis.lit(), Some(2));
        click(&mut h, number);
        assert_eq!(h.app.status.as_ref().map(|(text, ..)| text.as_str()), Some("Value copied"));
        assert_eq!(h.app.menu.props_axis.kept, None, "copying keeps nothing");
    }

    /// A click on an axis' number keeps it pointed out; another click, Esc, another selection and
    /// closing the window let it go. The design does not change.
    #[test]
    fn a_kept_axis_goes_with_escape_the_selection_and_the_window() {
        let mut h = measured(&[("solid.box", json!({"length": 10, "width": 20, "height": 30}))], None);
        let undo = h.app.session.undo.len();
        let part = h.app.session.selection.clone();
        let away = at(&h, "Close");
        let keep = |h: &mut Harness| {
            let mark = at(h, "Principal axis 2");
            click(h, mark);
            point_at(h, away);
            h.app.menu.props_axis.lit()
        };
        assert_eq!((keep(&mut h), heavy(&h, 1).len()), (Some(1), 1));
        assert_eq!(keep(&mut h), None, "a second click lets go");
        assert_eq!(keep(&mut h), Some(1));
        escape(&mut h);
        assert_eq!((h.app.menu.props_axis.kept, h.app.menu.props.is_some()), (None, true), "Esc lets go first");
        assert_eq!(keep(&mut h), Some(1));
        let body = h.app.session.model.state().bodies[0].name.clone();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: body }];
        h.frames(3);
        assert_eq!((h.app.menu.props_axis.kept, h.app.menu.props.is_some()), (None, true), "something else is measured");
        h.app.session.selection = part;
        h.frames(3);
        assert_eq!(keep(&mut h), Some(1));
        h.step(&json!({"widget": "Close"})).unwrap();
        assert_eq!((h.app.menu.props_axis, h.app.menu.props.is_none()), (super::AxisFocus::default(), true));
        assert_eq!(h.app.session.undo.len(), undo);
    }

    /// The keyboard points an axis out as the pointer does, and keeps it.
    #[test]
    fn the_focus_points_out_an_axis() {
        let mut h = measured(&[("solid.box", json!({"length": 10, "width": 20, "height": 30}))], None);
        let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        let last = at(&h, "Izz:");
        click(&mut h, last);
        h.app.menu.props_axis = super::AxisFocus::default();
        h.ctx.memory_mut(|m| m.surrender_focus(m.focused().unwrap_or(egui::Id::NULL)));
        let mut seen = Vec::new();
        for _ in 0..250 {
            h.frame_with(key(egui::Key::Tab));
            h.frame_with(vec![egui::Event::PointerGone]);
            h.frames(2);
            seen.extend(h.app.menu.props_axis.focus);
            seen.dedup();
            if seen.len() > 8 {
                break;
            }
        }
        // The three numbers, the three moments, then the three rows.
        assert!(seen.windows(9).any(|s| s == [0, 1, 2, 0, 1, 2, 0, 1, 2]), "{seen:?}");
    }

    /// The pointer wins over the keyboard focus, also over one on a row drawn after the one it is on.
    #[test]
    fn the_pointer_points_out_an_axis_before_the_focus() {
        let mut h = measured(&[("solid.box", json!({"length": 10, "width": 20, "height": 30}))], None);
        let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        let focused = |h: &Harness| {
            let tree = h.output.accesskit_update.as_ref().unwrap();
            tree.nodes.iter().any(|(id, n)| *id == tree.focus && n.label().is_some_and(|l| l.starts_with("Principal axis 3 3:")))
        };
        h.frame_with(vec![egui::Event::PointerGone]);
        for _ in 0..250 {
            h.frame_with(key(egui::Key::Tab));
            h.frames(2);
            if focused(&h) {
                break;
            }
        }
        assert_eq!((focused(&h), h.app.menu.props_axis.lit()), (true, Some(2)));
        for (name, n) in [("Principal moments 1:", 0), ("Principal axis 2 2:", 1)] {
            let value = at(&h, name);
            point_at(&mut h, value);
            assert_eq!((focused(&h), h.app.menu.props_axis.lit()), (true, Some(n)), "{name}");
            assert_eq!(heavy(&h, n).len(), 1, "{name}");
        }
        h.frame_with(vec![egui::Event::PointerGone]);
        h.frames(2);
        assert_eq!(h.app.menu.props_axis.lit(), Some(2), "the focus again");
    }

    /// With two views, the one under the pointer says which line is pointed at, whichever is drawn
    /// last; both show it. It goes when the pointer leaves the views and when its view closes.
    #[test]
    fn the_view_with_the_pointer_points_out_the_axis_in_every_view() {
        let mut h = measured(&[("solid.box", json!({"length": 10, "width": 20, "height": 30}))], None);
        assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        h.frames(4);
        let moment = at(&h, "Principal moments 2:");
        point_at(&mut h, moment);
        let lines = heavy(&h, 1);
        assert_eq!(lines.len(), 2, "one in each view");
        let card = h.app.viewport.cards[0].1;
        let on = lines.iter().map(|[from, to]| *from + (*to - *from) * 0.7).collect::<Vec<_>>();
        assert_eq!(on.iter().filter(|p| card.contains(**p)).count(), 1, "{on:?} {card:?}");
        for p in &on {
            point_at(&mut h, *p);
            assert_eq!((h.app.menu.props_axis.line, heavy(&h, 1).len()), (Some(1), 2), "at {p:?}");
            h.frame_with(vec![egui::Event::PointerGone]);
            assert_eq!(h.app.menu.props_axis.line, None, "gone from {p:?}");
            h.frames(2);
            assert!(heavy(&h, 1).is_empty());
        }
        let in_card = on.into_iter().find(|p| card.contains(*p)).unwrap();
        point_at(&mut h, in_card);
        assert_eq!(h.app.menu.props_axis.line, Some(1));
        crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::Single);
        h.frames(3);
        assert!(!crate::view_tiles::shown(&h.app));
        assert_eq!((h.app.menu.props_axis.lit(), heavy(&h, 1).len()), (None, 0), "its view is closed");
    }

    /// The circle for two equal moments is pointed at all the way round, its last side too.
    #[test]
    fn every_side_of_the_circle_points_out_the_equal_moments() {
        let mut h = measured(&[("solid.cylinder", json!({"radius": 4, "height": 40}))], None);
        // From above, close, and to the right of the window.
        let top = std::f64::consts::FRAC_PI_2;
        h.call("ui.camera", json!({"target": [-20.0, 0.0, 20.0], "yaw": 0.0, "pitch": top, "distance": 60.0}));
        h.frames(3);
        let sides = |p: &egui::epaint::PathShape| p.closed && p.points.len() == super::CIRCLE_SIDES;
        let corners = h.shapes.iter().find_map(|s| if let egui::Shape::Path(p) = &s.shape { sides(p).then(|| p.points.clone()) } else { None });
        let corners = corners.unwrap();
        for (a, b) in [(0, 1), (62, 63), (63, 0)] {
            let (a, b) = (corners[a], corners[b]);
            assert!(a.distance(b) > 2.5 * super::LINE_REACH, "only the side itself is in reach: {a:?} {b:?}");
            point_at(&mut h, a + (b - a) * 0.5);
            assert_eq!((h.app.menu.props_axis.line, circles(&h)), (Some(1), vec![4.0]), "{a:?} {b:?}");
        }
    }

    /// Two equal moments share a plane: a circle in the view and words in the rows, no axis picked
    /// out of it; the third is its own. A cube and a ball have no axis at all.
    #[test]
    fn equal_moments_claim_no_axis_of_their_own() {
        let mut h = measured(&[("solid.cylinder", json!({"radius": 4, "height": 40}))], None);
        let names = |h: &Harness| {
            let named = |s: &&egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Principal axis 1");
            h.shapes.iter().filter(named).count()
        };
        assert_eq!((circles(&h), names(&h)), (vec![2.0], 2), "the row and the view");
        let words = "Any direction across axis 1";
        assert_eq!(h.widgets(words).len(), 2, "axes 2 and 3");
        assert!(h.widget("Principal axis 1 3:").is_some() && h.widget("Principal axis 2 1:").is_none());
        for n in [2, 3] {
            let moment = at(&h, &format!("Principal moments {n}:"));
            point_at(&mut h, moment);
            assert_eq!(circles(&h), [4.0], "moment {n} points out the plane");
            assert!((0..3).all(|n| heavy(&h, n).is_empty()));
        }
        let moment = at(&h, "Principal moments 1:");
        point_at(&mut h, moment);
        assert_eq!((heavy(&h, 0).len(), circles(&h)), (1, vec![2.0]));
        // A flat disc: the equal ones come first.
        let h = measured(&[("solid.cylinder", json!({"radius": 40, "height": 4}))], None);
        assert_eq!(h.widgets("Any direction across axis 3").len(), 2);

        for solid in [("solid.box", json!({"length": 10, "width": 10, "height": 10})), ("solid.sphere", json!({"radius": 10}))] {
            let mut h = measured(std::slice::from_ref(&solid), None);
            assert_eq!(h.widgets("Any direction (equal moments)").len(), 3, "{}", solid.0);
            assert!(crate::scenario::rect_of("dialog:mark:Principal axis 1").is_none(), "nothing to keep in the view");
            let moment = at(&h, "Principal moments 1:");
            point_at(&mut h, moment);
            assert!(circles(&h).is_empty() && (0..3).all(|n| heavy(&h, n).is_empty()));
            assert_eq!(names(&h), 1, "the row alone, no name in the view");
        }
    }

    /// The open card follows the design: a parameter edited (or undo, a script, an agent) under it
    /// measures the body again, so it never shows the volume the body had.
    #[test]
    fn the_open_window_follows_a_design_change() {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name":"len","expression":"10 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": "len", "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Block".into() }];
        super::open_object(&mut h.app, "inspect.measure", &json!({"bodies": ["Block"]}), "Block".into());
        h.frames(2);
        let volume = |h: &Harness| h.app.menu.props.as_ref().and_then(|(_, v)| v["total"]["volume_mm3"].as_f64());
        assert!(volume(&h).is_some_and(|v| (v - 1000.0).abs() < 1e-6));
        h.app.run("parameters.change", json!({"name":"len","expression":"20 mm"})).unwrap();
        h.frames(3);
        assert!(volume(&h).is_some_and(|v| (v - 2000.0).abs() < 1e-6), "the body as it is now: {:?}", volume(&h));
    }

    /// With nothing selected the window is of the active component. It stays that component's
    /// when another one is activated, as the design changing measures it again.
    #[test]
    fn the_open_window_keeps_its_component_when_another_is_activated() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "X", "activate": true})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"})).unwrap();
        h.app.run("component.create", json!({"name": "Y", "parent": 0, "activate": false})).unwrap();
        super::open_selected(&mut h.app);
        h.frames(2);
        h.app.run("component.activate", json!({"component": "Y"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.menu.props.as_ref().map(|(title, _)| title.as_str()), Some("X"));
    }

    /// The window of a component since deleted closes, and does not show a component whose name
    /// is that number.
    #[test]
    fn the_open_window_closes_with_its_component() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "X", "activate": true})).unwrap();
        let x = h.app.session.active_component;
        h.app.run("component.create", json!({"name": x.to_string(), "parent": 0, "activate": false})).unwrap();
        super::open_selected(&mut h.app);
        h.frames(2);
        h.app.run("component.delete", json!({"component": "X"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.menu.props.as_ref().map(|(title, _)| title.as_str()), None);
    }

    /// #5203: Properties on a large assembly took seconds on the window thread, which froze it.
    /// Measured on a copy beside the window (here never waited for), the card says it is
    /// measuring and shows the reply once it is in; Close drops a measurement still running.
    #[test]
    fn properties_measure_beside_the_window_and_show_when_done() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        let here = h.app.session.execute("component.properties", &json!({})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        // The worker holds its reply until let go, so a window thread held up under load cannot
        // find it already in.
        let (finish, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        super::open_object(&mut h.app, "component.properties", &json!({}), String::new());
        assert!(h.app.menu.props.is_none(), "nothing is waited for on the window thread");
        let m = h.app.menu.props_measuring.take().expect("measuring beside the window");
        finish.send(()).unwrap();
        assert_eq!(m.rx.recv().unwrap().unwrap(), here, "the copy measures what the design here does");

        let (tx, rx) = std::sync::mpsc::channel();
        h.app.menu.props_measuring = Some(super::Measuring { fallback: String::new(), rx, progress: Default::default() });
        h.frames(2);
        assert!(h.widget("Measuring…").is_some() && h.app.menu.props.is_none());
        tx.send(Ok(here.clone())).unwrap();
        h.frames(2);
        assert_eq!(h.app.menu.props.as_ref().map(|(_, v)| v), Some(&here));
        assert!(h.widget("Moment of inertia").is_some());

        // #8706: while it measures, the card says how many bodies are done, and Close stops the
        // worker rather than leaving it to measure on for minutes.
        let (_tx, rx) = std::sync::mpsc::channel::<Result<serde_json::Value, String>>();
        super::close_object(&mut h.app);
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        h.app.menu.props_measuring = Some(super::Measuring { fallback: String::new(), rx, progress: progress.clone() });
        solidcraft_engine::doc::progress::watch(progress.clone(), || {
            if let Some(w) = solidcraft_engine::kernel::watch::current() {
                w.progress("measuring", 3, 10);
            }
        });
        h.frames(2);
        assert!(h.widget("Measuring… 3 of 10 bodies").is_some());
        h.step(&json!({"widget": "Close"})).unwrap();
        assert!(h.app.menu.props_measuring.is_none() && h.app.menu.props.is_none(), "Close drops the measurement");
        assert!(progress.is_cancelled(), "Close stops the worker");
    }

    /// #12721: Properties of an occurrence shows its position and rotation, in the parent or in
    /// the world, and copies the 3×4 matrix.
    #[test]
    fn occurrence_properties_show_position_and_rotation_in_the_parent_or_the_world() {
        let mut h = Harness::new();
        let arm = h.app.run("component.create", json!({"name": "arm", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        let bracket = h.app.run("component.create", json!({"name": "bracket", "parent": "arm"})).unwrap()["occurrence"].as_u64().unwrap();
        for (command, params) in [
            ("sketch.create", json!({"plane": "XY"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [40, 20]})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"distance": 8})),
            ("component.activate", json!({"component": 0})),
        ] {
            h.app.run(command, params).unwrap();
        }
        h.app.run("occurrence.move", json!({"occurrence": arm, "matrix": [[1, 0, 0, 116], [0, 1, 0, 235], [0, 0, 1, 1492]]})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": bracket, "matrix": [[0, 0, 1, 0], [0, 1, 0, -120], [-1, 0, 0, 0]]})).unwrap();
        let measured = h.app.run("occurrence.properties", json!({"occurrence": bracket, "path": [arm, bracket]})).unwrap();
        h.app.menu.props = Some(("bracket:1".into(), measured));
        h.frames(2);
        for label in ["Frame", "In parent", "Position", "Rotation"] {
            assert!(h.widget(label).is_some(), "{label}");
        }
        let parent = format!("({}) mm", [0.0, -120.0, 0.0].map(|x| crate::prefs::show_mm_bare(&h.app, x)).join(", "));
        assert!(h.widget(&parent).is_some(), "{parent}");
        // A quarter turn about +Y, the angle first.
        let n = |x: f64| super::number_text(&h.app, x);
        let turn = format!("{}° · ({}, {}, {})", n(90.0), n(0.0), n(1.0), n(0.0));
        assert!(h.widget(&turn).is_some(), "{turn}");
        let copy = crate::scenario::handle_at("properties:copy_placement").expect("copy");
        let (request, _reply) = crate::control::ControlRequest::new("ui.click", json!({"x": copy.x, "y": copy.y}));
        crate::control::handle(&mut h.app, &h.ctx, &request);
        let mut copied = Vec::new();
        for _ in 0..4 {
            h.frame();
            copied.extend(h.output.commands.iter().filter_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text.clone()),
                _ => None,
            }));
        }
        let text = copied.last().expect("Copy matrix puts the placement on the clipboard");
        assert!(text.contains("-120"), "{text}");
        h.step(&json!({"widget": "In parent"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "World"})).unwrap();
        h.frames(2);
        let world_at = format!("({}) mm", [116.0, 115.0, 1492.0].map(|x| crate::prefs::show_mm_bare(&h.app, x)).join(", "));
        assert!(h.widget(&world_at).is_some(), "{world_at}");
    }

    /// The open window follows the selection: another placement or other bodies show theirs;
    /// a face, or nothing, leaves it as it is; a closed window stays closed.
    #[test]
    fn the_open_window_follows_the_selection() {
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        let mut made = Vec::new();
        for (name, at) in [("left", 100.0), ("right", 300.0)] {
            let occurrence = h.app.run("component.create", json!({"name": name, "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
            h.app.run("solid.box", json!({"length": "10 mm", "width": "10 mm", "height": "10 mm", "body_name": name})).unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
            h.app.run("occurrence.move", json!({"occurrence": occurrence, "matrix": [[1, 0, 0, at], [0, 1, 0, 0], [0, 0, 1, 0]]})).unwrap();
            made.push(occurrence);
        }
        let shown_at = |h: &Harness| h.app.menu.props.as_ref().map(|(_, v)| v["placement"]["world"]["position"][0].as_f64());
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[0]] }];
        super::open_selected(&mut h.app);
        h.frames(2);
        assert_eq!(shown_at(&h), Some(Some(100.0)));
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[1]] }];
        h.frames(2);
        assert_eq!(shown_at(&h), Some(Some(300.0)), "the other placement's position");
        // Nothing to measure: the window keeps what it shows.
        h.app.session.selection.clear();
        h.frames(2);
        assert_eq!(shown_at(&h), Some(Some(300.0)));
        // Bodies: their measurement, under the body's name.
        h.app.session.selection = vec![Sel::Body { name: "left".into() }];
        h.frames(2);
        let (title, v) = h.app.menu.props.clone().unwrap();
        assert_eq!(title, "left");
        assert!(v.get("placement").is_none() && v["total"]["volume_mm3"].as_f64().is_some(), "{v}");
        // Closed, it does not come back with the next selection.
        super::close_object(&mut h.app);
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[0]] }];
        h.frames(2);
        assert!(h.app.menu.props.is_none());
    }

    /// #32005: several placements selected in the Browser are measured together. The window is
    /// titled by their count, has a row for each placement with its mass and volume, shows their
    /// total, and leaves out Position and Rotation, which are one placement's. A placement
    /// selected with one inside it has nothing to measure: the window stays as it was.
    #[test]
    fn several_selected_placements_show_a_row_each_and_their_total() {
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        let mut made = Vec::new();
        for (name, side, parent) in [("left", 10.0, None), ("right", 20.0, None), ("inner", 5.0, Some("right"))] {
            let mut p = json!({"name": name, "grounded": false});
            if let Some(parent) = parent {
                p["parent"] = json!(parent);
            }
            let occurrence = h.app.run("component.create", p).unwrap()["occurrence"].as_u64().unwrap();
            h.app.run("solid.box", json!({"length": side, "width": side, "height": side, "body_name": name})).unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
            made.push(occurrence);
        }
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[0]] }, Sel::Occurrence { path: vec![made[1]] }];
        super::open_selected(&mut h.app);
        h.frames(2);
        let (title, v) = h.app.menu.props.clone().expect("the window opens on two placements");
        assert_eq!(title, "2 placements");
        // 10³ + 20³ + 5³ (the placement inside `right` counts with it).
        assert!((v["total"]["volume_mm3"].as_f64().unwrap() - 9125.0).abs() < 1e-6, "{v}");
        assert!(h.widget("Properties: 2 placements").is_some() && h.widget("Placements").is_some());
        let row = |volume: f64, mass: &serde_json::Value| {
            format!("{} · {}", crate::prefs::show_mass(&h.app, mass.as_f64().unwrap()), crate::prefs::show_mm(&h.app, volume, 3))
        };
        for (volume, mass) in [(1000.0, &v["placements"][0]["mass_g"]), (8125.0, &v["placements"][1]["mass_g"])] {
            let text = row(volume, mass);
            assert!(h.widget(&text).is_some(), "{text}");
        }
        for label in ["Position", "Rotation"] {
            assert!(h.widget(label).is_none(), "{label}");
        }
        // The Browser's Properties on a row: all the selected placements when the row is one
        // of them, else that row alone (not opened here).
        super::close_object(&mut h.app);
        assert!(!super::open_selected_placements(&mut h.app, Some(&json!([made[1], made[2]]))));
        assert!(h.app.menu.props.is_none());
        assert!(super::open_selected_placements(&mut h.app, Some(&json!([made[1]]))));
        h.frames(2);
        assert!(h.app.menu.props.as_ref().is_some_and(|(title, _)| title == "2 placements"));
        // One placement again: its own card, with its position.
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[0]] }];
        h.frames(2);
        let (title, v) = h.app.menu.props.clone().unwrap();
        assert!(title.starts_with("left") && v.get("placements").is_none() && v.get("placement").is_some(), "{title}: {v}");
        // A placement with one inside it: nothing to measure, the window keeps what it shows.
        h.app.session.selection = vec![Sel::Occurrence { path: vec![made[1]] }, Sel::Occurrence { path: vec![made[1], made[2]] }];
        h.frames(2);
        assert!(h.app.menu.props.as_ref().is_some_and(|(title, _)| title.starts_with("left")));
    }

    /// The card closed while it still measures stays closed: the next selection does not open
    /// Properties again (#24463).
    #[test]
    fn a_card_closed_while_measuring_does_not_come_back_with_the_selection() {
        use solidcraft_engine::Sel;
        let mut h = Harness::new();
        let block = h.app.run("component.create", json!({"name": "Block"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "block"})).unwrap();
        for i in 1..12 {
            h.app.run("occurrence.copy", json!({"component": block, "translate": [20 * i, 0, 0]})).unwrap();
        }
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        // Held for the whole test: the card is still measuring when it is closed.
        let (_finish, gate) = std::sync::mpsc::channel::<()>();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let items = crate::context_menu::entries(&h.app, &crate::context_menu::Target::Component { id: 0 });
        let item = items.iter().find(|i| i.label == "Properties").expect("Properties item");
        crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        h.frames(2);
        assert!(h.app.menu.props_measuring.is_some() && h.app.menu.props_follows.is_some());
        let close = h.widget("Close").expect("the card's Close button");
        h.step(&json!({"click": close})).unwrap();
        h.frames(2);
        assert!(h.app.menu.props_measuring.is_none(), "Close drops the measuring card");
        assert!(h.app.menu.props_follows.is_none(), "and the window no longer follows the selection");
        h.app.session.selection = vec![Sel::Body { name: "block".into() }];
        h.frames(3);
        assert!(h.app.menu.props.is_none() && h.app.menu.props_measuring.is_none(), "closed, it stays closed");
    }

    /// #8706: Properties of an assembly from the Browser's menu returns at once with the card
    /// measuring on a copy, and the result (the same a script gets) fills it in.
    #[test]
    fn assembly_properties_from_the_menu_measure_off_the_window_thread() {
        let mut h = Harness::new();
        let block = h.app.run("component.create", json!({"name": "Block"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for i in 1..12 {
            h.app.run("occurrence.copy", json!({"component": block, "translate": [20 * i, 0, 0]})).unwrap();
        }
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        // Held until checked: under load the worker could otherwise finish before the menu returns.
        let (finish, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let items = crate::context_menu::entries(&h.app, &crate::context_menu::Target::Component { id: 0 });
        let item = items.iter().find(|i| i.label == "Properties").expect("Properties item");
        crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(h.app.menu.props_measuring.is_some(), "the menu returns at once, the card measuring");
        assert!(h.app.menu.props.is_none());
        finish.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(300);
        while h.app.menu.props.is_none() {
            assert!(std::time::Instant::now() < deadline, "the measurements never came in");
            assert!(h.app.menu.props_measuring.is_some(), "still measuring until the result is in");
            h.frames(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(h.app.menu.props_measuring.is_none());
        let (title, v) = h.app.menu.props.clone().unwrap();
        assert_eq!(title, h.app.session.doc.name);
        assert_eq!(v["body_count"], 12);
        assert!((v["total"]["volume_mm3"].as_f64().unwrap() - 12_000.0).abs() < 1e-6, "{v}");
        let script = h.app.session.execute("component.properties", &json!({"component": 0})).unwrap();
        assert_eq!(v, script);
    }

    #[test]
    fn moments_keep_three_significant_digits_and_no_signed_zero() {
        let h = Harness::new();
        let decimals = usize::from(h.app.preferences.length_decimals);
        assert_eq!(super::number_text(&h.app, 1234.5678), format!("{:.decimals$}", 1234.5678));
        assert_eq!(super::number_text(&h.app, 0.000_012_34), "0.0000123");
        assert!(!super::number_text(&h.app, -1e-30).starts_with('-'));
        assert_eq!(super::number_text(&h.app, 0.0), format!("{:.decimals$}", 0.0));
    }

    #[test]
    fn the_file_menu_browser_and_root_component_open_the_window() {
        let mut h = Harness::new();
        let items = crate::context_menu::entries(&h.app, &crate::context_menu::Target::Component { id: 0 });
        assert!(find_item(&items, "ui.partProperties").is_none(), "the design's row keeps Design Properties");
        let item = items.iter().find(|i| i.id == "ui.designProperties").expect("root component menu item");
        assert_eq!(item.label, "Design Properties");
        crate::context_menu::run_item(&mut h.app, item, egui::pos2(0.0, 0.0));
        assert!(h.app.design_properties.is_some());
        h.app.design_properties = None;
        h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_file_menu"), true));
        h.frames(2);
        h.step(&json!({"widget": "Design Properties…"})).unwrap();
        assert!(h.app.design_properties.is_some());
        h.app.design_properties = None;
        // Browser → Document Settings → Design Properties.
        h.step(&json!({"click": {"chevron": "Document Settings"}})).unwrap();
        h.step(&json!({"click": {"browser": "Design Properties"}})).unwrap();
        assert!(h.app.design_properties.is_some());
    }

    fn find_item<'a>(items: &'a [crate::ui_kit::Item], id: &str) -> Option<&'a crate::ui_kit::Item> {
        items.iter().find_map(|item| if item.id == id { Some(item) } else { find_item(&item.children, id) })
    }

    /// #39114: a component's Browser menu opens its own part properties, the fields its Bill of
    /// Materials row edits, and Design Properties says that it edits the whole design and names
    /// the active component's own window.
    #[test]
    fn a_components_menu_opens_its_own_part_properties() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        let id = h.app.session.doc.find_component("Plate").unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app
            .run(
                "component.metadata.set",
                json!({"component": "Plate", "part_number": "PL-100", "description": "Plate, 3 mm", "revision": "B", "material": "304, 2 mm", "finish": "Brushed"}),
            )
            .unwrap();

        let items = crate::context_menu::items(&h.app, &crate::context_menu::Target::Component { id });
        let item = find_item(&items, "ui.partProperties").expect("the component menu offers its part properties");
        assert_eq!(item.label, "ui.part_properties", "the row names its message rather than English text");
        crate::context_menu::run_item(&mut h.app, item, egui::Pos2::ZERO);
        let d = h.app.design_properties.as_ref().expect("the menu opens the window");
        assert!(d.edits_component());
        assert_eq!(d.target, super::Target::Component { id, name: "Plate".into() });
        assert_eq!(d.opened, ["PL-100", "Plate, 3 mm", "B", "304, 2 mm", "Brushed"], "the fields of its Bill of Materials row, in its order");

        h.frames(2);
        for label in ["Part number", "Description", "Revision", "Material", "Finish"] {
            assert!(h.widget(label).is_some(), "{label} is a field of the window");
        }
        let undo = h.app.session.undo.len();
        h.app.design_properties.as_mut().unwrap().fields[4] = "Powder coat".into();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        let plate = h.app.session.doc.components.iter().find(|c| c.id == id).unwrap();
        assert_eq!((plate.metadata.part_number(), plate.metadata.text("finish")), (Some("PL-100"), Some("Powder coat")));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one component.metadata.set, one undo step");
        assert_eq!(h.app.session.doc.metadata.part_number(), None, "the design's own properties stay untouched");

        h.app.run("component.activate", json!({"component": id})).unwrap();
        super::open(&mut h.app);
        h.frames(2);
        assert!(h.widget(tr!("ui.design_properties.whole_design")).is_some());
        let hint = tr!("ui.design_properties.active_component", name = "Plate");
        assert!(h.widget(&hint).is_some(), "the design window names the active component's own properties: {hint}");
    }

    /// The window lists a material and a finish, so a single-part design can carry them; OK sets them
    /// with the other properties in one `document.metadata.set`.
    #[test]
    fn the_window_edits_the_designs_material_and_finish() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        crate::design_properties::open(&mut h.app);
        h.frames(2);
        assert!(h.widget("Material").is_some() && h.widget("Finish").is_some());
        let d = h.app.design_properties.as_mut().unwrap();
        use solidcraft_engine::doc::metadata::{Owner, keys};
        let at = |key: &str| keys(Owner::Design).position(|k| k.name == key).unwrap();
        d.fields[at("material")] = "5052-H32, 0.090 in".into();
        d.fields[at("finish")] = "Powder coat, RAL 9005, matt".into();
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "OK"})).unwrap();
        let m = &h.app.session.doc.metadata;
        assert_eq!((m.text("material"), m.text("finish")), (Some("5052-H32, 0.090 in"), Some("Powder coat, RAL 9005, matt")));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
    }

    /// #19988: the design's own saved-model level is a row of the window. It reads "Default (…)"
    /// with the Preferences choice while the design has none; OK sets or removes it with the
    /// other properties, and a level without a name is shown and kept.
    #[test]
    fn the_window_sets_the_designs_saved_model_compression() {
        let mut h = Harness::new();
        h.app.preferences.language = "en".into();
        crate::design_properties::open(&mut h.app);
        h.frames(2);
        assert!(h.widget("Saved model compression").is_some());
        assert!(h.widget("Default (Balanced)").is_some(), "a design without a level follows Preferences");
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "Default (Balanced)"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Smallest"})).unwrap();
        h.frames(2);
        let d = h.app.design_properties.as_mut().unwrap();
        assert_eq!((d.opened_level, d.level), (None, Some(9)));
        d.fields[0] = "ACME enclosures".into();
        h.step(&json!({"widget": "OK"})).unwrap();
        let m = &h.app.session.doc.metadata;
        assert_eq!((m.cache_level(), m.project()), (Some(9), Some("ACME enclosures")));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step with the other properties");

        // The default entry names the Preferences choice; picking it removes the design's level.
        h.app.preferences.saved_model_compression = crate::prefs::SavedModelCompression::Fastest;
        crate::design_properties::open(&mut h.app);
        h.frames(2);
        assert!(h.widget("Smallest").is_some(), "the design's own level");
        h.step(&json!({"widget": "Smallest"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "Default (Fastest)"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(h.app.session.doc.metadata.get("cache_level"), None);

        // A level a script set that has no name: shown as it is, and OK leaves it alone.
        h.app.run("document.metadata.set", json!({"key": "cache_level", "value": 4})).unwrap();
        let undo = h.app.session.undo.len();
        crate::design_properties::open(&mut h.app);
        h.frames(2);
        assert!(h.widget("Level 4").is_some());
        assert!(h.app.design_properties.as_ref().unwrap().changes().is_empty());
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(h.app.session.doc.metadata.cache_level(), Some(4));
        assert_eq!(h.app.session.undo.len(), undo, "nothing changed, no undo step");
    }

    #[test]
    fn scrolling_a_long_finish_keeps_its_picker_usable() {
        let mut h = Harness::new();
        let long = format!("Start {} End", "0123456789 ".repeat(12));
        h.app.run("document.metadata.set", json!({"values": {"finish": long}})).unwrap();
        h.step(&json!({"start": "document.metadata"})).unwrap();
        h.frames(2);

        let editor = solidcraft_ui_registry::rect_of("dialog:widget:Finish").unwrap();
        let text_x = |h: &Harness| {
            h.shapes
                .iter()
                .find_map(|painted| match &painted.shape {
                    egui::Shape::Text(text) if text.galley.text() == long => Some(text.pos.x),
                    _ => None,
                })
                .expect("Finish is painted")
        };
        let start = text_x(&h);
        h.frame_with(vec![
            egui::Event::PointerMoved(editor.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-200.0, 0.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ]);
        h.frames(3);
        assert!(text_x(&h) < start, "the long Finish value scrolls sideways");

        let shown = crate::finish_field::common().next().unwrap();
        let stored = crate::finish_field::common_values().into_iter().next().unwrap();
        h.step(&json!({"widget": tr!("ui.finish.pick")})).unwrap();
        h.step(&json!({"widget": shown})).unwrap();
        let draft = h.app.design_properties.as_ref().unwrap();
        assert_eq!(draft.changes().get("finish"), Some(&json!(stored)));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(h.app.session.doc.metadata.text("finish"), Some(stored.as_str()));
    }

    /// #36066: a finish typed in the field joins the user's own list, at the top of the Finish menu
    /// of every design, where it is moved and removed. The list stays open meanwhile.
    #[test]
    fn a_users_own_finishes_are_added_moved_and_removed_in_the_list() {
        let click = |h: &mut Harness, handle: &str| {
            h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
            h.frames(2);
        };
        let open_list = |h: &mut Harness| {
            h.step(&json!({"widget": "Choose"})).unwrap();
            h.frames(2);
        };
        let own = |h: &Harness| h.app.preferences.own_finishes.clone();
        let mut h = Harness::new();
        h.step(&json!({"start": "document.metadata"})).unwrap();
        h.frames(2);
        open_list(&mut h);
        click(&mut h, "finish:own_add");
        assert!(own(&h).is_empty(), "nothing typed, nothing to add");
        h.step(&json!({"key": "Escape"})).unwrap();

        for typed in ["BRUT", " ZINGAGE ", "ZINGAGE", "PEINT. RAL9001", "Mill finish"] {
            let field = solidcraft_ui_registry::rect_of("dialog:widget:Finish").unwrap().center();
            h.step(&json!({"click": [field.x, field.y]})).unwrap();
            h.step(&json!({"key": "A", "cmd": true})).unwrap();
            h.step(&json!({"text": typed})).unwrap();
            h.frames(2);
            open_list(&mut h);
            click(&mut h, "finish:own_add");
            assert!(h.widget("Powder coat, RAL 9005, matt").is_some(), "the list stays open");
            h.step(&json!({"key": "Escape"})).unwrap();
            h.frames(2);
        }
        assert_eq!(own(&h), ["BRUT", "ZINGAGE", "PEINT. RAL9001"], "each once, and no common finish");

        open_list(&mut h);
        click(&mut h, "finish:own_up:2");
        assert_eq!(own(&h), ["BRUT", "PEINT. RAL9001", "ZINGAGE"]);
        click(&mut h, "finish:own_down:0");
        assert_eq!(own(&h), ["PEINT. RAL9001", "BRUT", "ZINGAGE"]);
        click(&mut h, "finish:own_up:0");
        click(&mut h, "finish:own_down:2");
        assert_eq!(own(&h), ["PEINT. RAL9001", "BRUT", "ZINGAGE"], "the ends stay");
        click(&mut h, "finish:own_remove:1");
        assert_eq!(own(&h), ["PEINT. RAL9001", "ZINGAGE"]);

        // A pick fills the field in, and is the design's finish once OK is pressed.
        click(&mut h, "dialog:Finish:ZINGAGE");
        assert!(h.widget("Powder coat, RAL 9005, matt").is_none(), "a pick closes the list");
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(h.app.session.doc.metadata.text("finish"), Some("ZINGAGE"));
        assert_eq!(h.app.session.undo.len(), 1, "the list itself is the user's, not the design's");

        // A right-to-left finish is listed in display order, like the common ones, and stored as typed.
        let hebrew = "ציפוי אבץ כחול";
        h.app.preferences.own_finishes.push(hebrew.into());
        h.step(&json!({"start": "document.metadata"})).unwrap();
        h.frames(2);
        open_list(&mut h);
        assert!(h.widget(&solidcraft_ui_text::bidi::visual(hebrew)).is_some());
        click(&mut h, &format!("dialog:Finish:{hebrew}"));
        h.step(&json!({"widget": "OK"})).unwrap();
        assert_eq!(h.app.session.doc.metadata.text("finish"), Some(hebrew));
    }

    /// #12218: an inertia cell reads as its entry and value; a row whose label does not name each
    /// cell, as the label and the cell's place.
    #[test]
    fn inertia_cells_read_as_their_entry() {
        assert_eq!(super::cell_name("Ixx, Ixy, Ixz", 3, 1, "4.5"), "Ixy: 4.5");
        assert_eq!(super::cell_name("Principal moments", 3, 2, "7"), "Principal moments 3: 7");
    }

    /// #24263: a body the kernel could not measure is left out of every total. The window says
    /// which bodies its totals leave out, each once with how many placements and why, and names
    /// the bodies whose mesh does not close under the moment of inertia, rather than show totals
    /// that silently leave them out. Warnings that only say a listed body could not be measured
    /// are not repeated; any other warning is shown once.
    #[test]
    fn properties_name_the_bodies_left_out_of_the_totals() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 20, "height": 30, "body_name": "Block"})).unwrap();
        let mut measured = h.app.run("component.properties", json!({})).unwrap();
        assert!(measured.get("unmeasured_bodies").is_none() && measured.get("warnings").is_none(), "{measured}");
        // A reply as component.properties gives it: a body it could not measure placed three
        // times (named once per placement), another with a reason in brackets, a warning about
        // something else twice, and a closed body placed twice whose mesh does not close.
        let sliver = "body `Sliver` could not be measured (nonpositive mass or volume): it adds no mass";
        let gasket = "body `Gasket` could not be measured (the record is refused (code 2)): it adds no mass";
        let other = "placement `Arm:1` is scaled: no tensor in its own axes";
        measured["unmeasured_bodies"] = json!(["Sliver", "Sliver", "Gasket", "Sliver"]);
        measured["warnings"] = json!([sliver, sliver, gasket, other, sliver, other]);
        measured["total"]["inertia_g_mm2"] = serde_json::Value::Null;
        measured["total"]["principal_moments_g_mm2"] = serde_json::Value::Null;
        measured["total"]["principal_axes"] = serde_json::Value::Null;
        measured["total"]["inertia_omitted_bodies"] = json!(["Leaky", "Leaky"]);
        h.app.menu.props = Some(("Block".into(), measured));
        h.frames(2);
        assert!(h.widget("Mass").is_some(), "the totals of the bodies measured are still shown");
        let d = crate::i18n::tr_diagnostic;
        let named = format!("Sliver ×3 ({}), Gasket ({})", d("nonpositive mass or volume"), d("the record is refused (code 2)"));
        let unmeasured = tr!("ui.properties.unmeasured", bodies = &named);
        assert!(h.widget(&unmeasured).is_some(), "{unmeasured}");
        for said in [sliver, gasket] {
            assert!(h.widget(&d(said)).is_none(), "the list already says it: {said}");
        }
        let once = format!("{} ×2", d(other));
        assert!(h.widget(&once).is_some(), "{once}");
        assert!(h.widget(&d(other)).is_none(), "another warning is shown once, with its count");
        assert!(h.widget("Moment of inertia").is_some());
        let omitted = tr!("ui.properties.inertia_omitted", bodies = "Leaky ×2");
        assert!(h.widget(&omitted).is_some(), "{omitted}");

        // inspect.measure gives each body once with its reason, and a warning naming them all.
        let mut measured = h.app.run("inspect.measure", json!({"bodies": ["Block"]})).unwrap();
        let summary = "1 of 2 bodies could not be measured and are left out of the totals: Sliver (see unmeasured_bodies for why)";
        measured["unmeasured_bodies"] = json!([{"body": "Sliver", "reason": "nonpositive mass or volume"}]);
        measured["warnings"] = json!([summary]);
        h.app.menu.props = Some(("Block".into(), measured));
        h.frames(2);
        let named = format!("Sliver ({})", d("nonpositive mass or volume"));
        let unmeasured = tr!("ui.properties.unmeasured", bodies = &named);
        assert!(h.widget(&unmeasured).is_some(), "{unmeasured}");
        assert!(h.widget(&d(summary)).is_none(), "the list already says it");
    }

    /// The window holds the text of the design it opened on, and OK writes what was changed into the
    /// design shown. So it goes when another design takes the tab: opened by a program, or by the
    /// user into a blank tab.
    #[test]
    fn the_window_goes_when_another_design_takes_the_tab() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("document.metadata.set", json!({"values": {"part_number": "PN-B"}})).unwrap();
        let other = h.dir.join("other.sc").to_string_lossy().into_owned();
        h.app.run("file.save_as", json!({"path": other})).unwrap();
        h.app.run("file.new", json!({})).unwrap();
        h.app.run("document.metadata.set", json!({"values": {"part_number": "PN-A"}})).unwrap();
        h.app.start("document.metadata");
        h.frames(2);
        assert!(h.app.design_properties.is_some());
        assert_eq!(h.call("engine.execute", json!({"command": "doc.open", "params": {"path": other}}))["ok"], true);
        h.frames(2);
        // Type on and press OK, as the person would if the window had stayed.
        if let Some(d) = h.app.design_properties.as_mut() {
            d.fields[1].push_str("-rev2");
        }
        h.frames(2);
        let _ = h.step(&json!({"widget": "OK"}));
        h.frames(2);
        assert_eq!(h.app.session.doc.metadata.part_number(), Some("PN-B"), "nothing typed for the design before");
        assert!(h.app.design_properties.is_none(), "the window went with its design");

        h.app.start("document.metadata");
        h.frames(2);
        assert_eq!(h.call("engine.execute", json!({"command": "file.new"}))["ok"], true);
        h.frames(2);
        assert!(h.app.design_properties.is_none(), "file.new in the tab");

        // A file opened by the person takes the blank tab's place.
        h.app.start("document.metadata");
        h.frames(2);
        h.app.open_chosen_file(&other);
        h.settle();
        h.frames(2);
        assert_eq!(h.app.session.doc.metadata.part_number(), Some("PN-B"), "the file took the blank tab");
        assert!(h.app.design_properties.is_none(), "the blank design's window went with it");

        // Closing the only tab puts a blank design in it.
        h.app.start("document.metadata");
        h.frames(2);
        assert_eq!(h.app.docs.count(), 1);
        crate::documents::close(&mut h.app, 0, true);
        h.frames(2);
        assert!(h.app.design_properties.is_none(), "the closed design's window went with it");
    }
}
