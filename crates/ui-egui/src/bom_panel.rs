//! The Bill of Materials panel: `assembly.bom`'s rows (flat or top level, grouped by part
//! number or by definition, a part's sub-parts in its row or not), with Export CSV… and Export
//! JSON…. Picking a row edits its part
//! number, description and revision (`metadata::BOM_KEYS`), a typed-in material and the finish (with a
//! list of common finishes) through one `component.metadata.set`
//! per definition, sending only the fields that were edited. The toolbar's Bill of Materials (`ui.start` of `assembly.bom`) opens it.

use std::collections::BTreeMap;
use std::rc::Rc;

use egui::RichText;
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::bom::View;
use solidcraft_engine::doc::metadata::{self, BOM_KEYS, FINISH, MATERIAL};

use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_theme::Tokens;

/// The welds of the design (`assembly.bom` with `welds`), or why they are not read.
type Welds = Result<Rc<Value>, String>;

/// The panel's state; the rows come from the engine.
#[derive(Default)]
pub struct BomPanel {
    document: String,
    focus_pending: bool,
    /// Which levels to list: parts only, top level, or all levels (indented).
    pub view: View,
    /// One row per definition instead of per part number.
    pub by_definition: bool,
    /// A part with a part number keeps its sub-parts (a bolt's washers and nut) in its row.
    pub group_children: bool,
    /// The welds are listed under the parts, with what both weigh (W56).
    pub show_welds: bool,
    /// The welds as last read, and the design revision they are of.
    welds: Option<(u64, Welds)>,
    /// Their reading under way beside the window, and the revision it is of ([`BomPanel::welds`]).
    reading: Option<(u64, crate::motion_study_job::Beside<Value>)>,
    /// The weld picked in their list, and its name and density as edited (H66).
    weld: Option<u64>,
    weld_fields: [String; 2],
    /// The rows for (design revision, view, by_definition, group_children).
    cache: Option<(u64, (View, bool, bool), Rc<Value>)>,
    /// The picked row's index, its fields as edited (one for each of [`edit_keys`]), and what each of
    /// its components holds as far as Apply knows: the row's fields when it was picked, then what
    /// Apply last wrote to that component (by component id). A row grouped by part number shows the
    /// first value its definitions give, so a field left as it opened says nothing about the others.
    pub picked: Option<usize>,
    pub fields: Vec<String>,
    opened: BTreeMap<String, Vec<String>>,
    /// The selected definitions, whose row index can change when the table refreshes.
    target: Option<(Value, Value)>,
    /// The last refusal.
    pub error: Option<String>,
    /// The design revision, the picked row and its fields when Apply was refused: `error` stays
    /// only while they still are.
    refused: Option<(u64, Option<usize>, Vec<String>)>,
}

impl BomPanel {
    /// Pick row `i` (as a click on its item does): what it lists is its target, its fields what it says.
    fn pick_row(&mut self, i: usize, row: &Value) {
        self.weld = None;
        self.picked = Some(i);
        self.target = Some((row["components"].clone(), row["definition"].clone()));
        self.fields = opened_fields(row);
        self.opened = row["components"].as_array().into_iter().flatten().map(|c| (c.to_string(), self.fields.clone())).collect();
    }

    fn clear_pick(&mut self) {
        self.picked = None;
        self.target = None;
        self.fields.clear();
        self.opened.clear();
    }

    fn reconcile_pick(&mut self, rows: &[Value]) {
        let matches_target = |row: &Value| {
            row["components"].as_array().is_some_and(|c| !c.is_empty())
                && self.target.as_ref().is_some_and(|(ids, names)| &row["components"] == ids && &row["definition"] == names)
        };
        if let Some(index) = self.picked
            && !rows.get(index).is_some_and(matches_target)
        {
            self.picked = rows.iter().position(matches_target);
            if self.picked.is_none() {
                self.clear_pick();
            }
        }
    }

    /// Show why Apply was refused, for as long as the design, the row and its fields stay as they are.
    fn refuse(&mut self, revision: u64, error: String) {
        self.refused = Some((revision, self.picked, self.fields.clone()));
        self.error = Some(error);
    }

    fn params(&self) -> Value {
        let mut params = json!({"levels": self.view.as_str(),
            "group_by": [if self.by_definition { "definition" } else { "part_number" }], "group_children": self.group_children});
        if self.show_welds {
            params["welds"] = json!(true);
        }
        params
    }

    /// The bill of materials for the design as it is now (computed again only after a change).
    fn rows(&mut self, app: &mut SolveApp) -> Rc<Value> {
        let revision = app.session.revision;
        let key = (self.view, self.by_definition, self.group_children);
        if let Some((r, k, v)) = &self.cache
            && (*r, *k) == (revision, key)
        {
            return v.clone();
        }
        let mut params = self.params();
        // (the welds are read apart: [`BomPanel::welds`])
        params["welds"] = json!(false);
        let v = match app.session.execute("assembly.bom", &params) {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e.to_string());
                json!({"rows": [], "total_occurrences": 0})
            }
        };
        let v = Rc::new(v);
        self.cache = Some((revision, key, v.clone()));
        v
    }

    /// The welds as last read, and whether that is the design as it is now. They are read beside the window, one reading
    /// at a time: one with a penetration is laid once more to be weighed (H66). Welds still being built are waited for.
    fn welds(&mut self, app: &SolveApp) -> (Option<Welds>, bool) {
        let revision = app.session.revision;
        let ended = self.reading.as_ref().and_then(|(of, slot)| Some((*of, slot.lock().ok()?.take()?)));
        if let Some((of, read)) = ended {
            self.reading = None;
            self.welds = Some((of, read.map(Rc::new)));
        }
        let now = |welds: &Option<(u64, Welds)>| welds.as_ref().is_some_and(|(of, _)| *of == revision);
        if !now(&self.welds) && self.reading.is_none() && !app.session.weld_beads_building() {
            let mut copy = app.session.scratch_with_own_beads();
            let mut read = move || {
                let bom = copy.execute("assembly.bom", &json!({"welds": true}));
                bom.map(|mut bom| bom["welds"].take()).map_err(|e| e.to_string())
            };
            if crate::weld_wait::may_wait(app) {
                self.reading = Some((revision, crate::motion_study_job::beside(read)));
            } else {
                self.welds = Some((revision, read().map(Rc::new)));
            }
        }
        (self.welds.as_ref().map(|(_, read)| read.clone()), now(&self.welds))
    }

    /// Pick weld `id` in the list, or let go of it where it is picked.
    fn pick_weld(&mut self, app: &SolveApp, id: u64) {
        self.clear_pick();
        self.weld = (self.weld != Some(id)).then_some(id);
        self.weld_fields = weld_opened(app, id).unwrap_or_default();
    }
}

/// What weld `id` is called, its label or its number, and its density in kg/m³, as the list's fields open with them.
fn weld_opened(app: &SolveApp, id: u64) -> Option<[String; 2]> {
    let weld = app.session.doc.welds.iter().find(|w| w.id == id)?;
    let density = weld.settings.density.map(|density| density.to_string()).unwrap_or_default();
    Some([weld.label.clone().unwrap_or_else(|| format!("W{}", weld.number)), density])
}

/// Give weld `id` the name and the density typed, each its own undo step, where they differ from what it has.
fn apply_weld(app: &mut SolveApp, d: &mut BomPanel, id: u64) {
    let Some([name, density]) = weld_opened(app, id) else { return };
    let [typed_name, typed_density] = d.weld_fields.clone();
    let mut steps = Vec::new();
    if typed_name != name {
        steps.push(("weld.rename", json!({"id": id, "name": typed_name})));
    }
    if typed_density != density {
        let value = if typed_density.trim().is_empty() { Value::Null } else { json!(typed_density) };
        steps.push(("weld.edit", json!({"ids": [id], "set": {"density": value}})));
    }
    for (command, params) in steps {
        if let Err(e) = app.run(command, params) {
            d.refuse(app.session.revision, e);
            return;
        }
    }
    (d.error, d.refused) = (None, None);
    d.weld_fields = weld_opened(app, id).unwrap_or_default();
}

pub(crate) const TITLE_KEY: &str = "cmd.assembly_bom";

/// Open the report for the current document.
pub fn open(app: &mut SolveApp) {
    app.bom = Some(BomPanel { document: app.session.document_id.clone(), focus_pending: true, ..BomPanel::default() });
}

pub(crate) fn available(app: &SolveApp) -> bool {
    app.bom.as_ref().is_some_and(|d| d.document == app.session.document_id)
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    app.bom.as_ref().is_some_and(|d| d.document == app.session.document_id && d.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(d) = &mut app.bom
        && d.document == app.session.document_id
    {
        d.focus_pending = pending;
    }
}

fn text(row: &Value, k: &str) -> String {
    match &row[k] {
        Value::String(t) => t.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// The value columns after the item picker.
const COLUMN_KEYS: [&str; 7] = ["part_number", "description", "count", "revision", "definition", MATERIAL, FINISH];

/// The keys a picked row edits, in the order of [`BomPanel::fields`]: [`BOM_KEYS`], then the static
/// material and the finish.
pub(crate) fn edit_keys() -> impl Iterator<Item = &'static str> {
    BOM_KEYS.iter().copied().chain([MATERIAL, FINISH])
}

/// The label of one of [`edit_keys`].
pub(crate) fn field_label(key: &str) -> &str {
    metadata::key(key).map_or(key, |k| solidcraft_ui_text::tr_by_id(k.label))
}

/// The fields a row opens with: its part properties, then its static material (what the row says
/// only when typed in: a material worked out from the bodies is not offered as text to apply) and
/// its finish.
fn opened_fields(row: &Value) -> Vec<String> {
    let typed = row["static"].as_array().is_some_and(|keys| keys.iter().any(|k| k == MATERIAL));
    edit_keys().map(|k| if k == MATERIAL && !typed { String::new() } else { text(row, k) }).collect()
}

/// Apply the picked row's fields to each of its definitions (one undo step each). The design is
/// the part of a design that places nothing (component 0): its properties are the design's own.
///
/// What it sends for a component is only what differs from what that component holds as far as Apply
/// knows ([`BomPanel::opened`]), so a worked-out material is never turned into typed text and a row
/// grouped by part number never copies its first definition's description or revision onto the
/// others (#22868); a component with nothing changed gets no command and no undo step. Each
/// successful write updates that component's baseline, a refused one leaves it, so a value typed back
/// to what the row opened with is still written after another was applied.
fn apply(app: &mut SolveApp, d: &mut BomPanel, row: &Value) {
    for c in row["components"].as_array().into_iter().flatten() {
        let known = d.opened.get(&c.to_string());
        let sent = |at: usize, now: &String| known.and_then(|k| k.get(at)) != Some(now);
        let params: Map<String, Value> =
            edit_keys().zip(&d.fields).enumerate().filter(|(at, (_, v))| sent(*at, v)).map(|(_, (k, v))| (k.to_string(), json!(v))).collect();
        if params.is_empty() {
            continue;
        }
        let r = if c.as_u64() == Some(0) {
            app.run("document.metadata.set", json!({"values": params}))
        } else {
            let mut each = params.clone();
            each.insert("component".into(), c.clone());
            app.run("component.metadata.set", Value::Object(each))
        };
        if let Err(e) = r {
            d.refuse(app.session.revision, e);
            return;
        }
        d.opened.insert(c.to_string(), d.fields.clone());
    }
    d.error = None;
    d.refused = None;
}

fn export(app: &mut SolveApp, d: &BomPanel, ext: &str) {
    let mut params = d.params();
    params["format"] = json!(ext);
    let document = d.document.clone();
    app.pick_save(&format!("bill-of-materials.{ext}"), &[ext], move |app, path| {
        if let Some(path) = path
            && app.session.document_id == document
        {
            params["path"] = json!(path);
            let _ = app.run("assembly.bom", params);
        }
    });
}

/// Draw the same report inside the shared panel's body.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut d) = take_current(app) else { return };
    body(app, ui, &mut d);
    app.bom = Some(d);
}

fn take_current(app: &mut SolveApp) -> Option<BomPanel> {
    app.bom.take().filter(|d| d.document == app.session.document_id)
}

const EDITOR_MAX_HEIGHT: f32 = 200.0;

fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut BomPanel) {
    // A refused Apply belongs to the design, row and fields it ran with (#641).
    if d.refused.as_ref().is_some_and(|(rev, row, fields)| (*rev, *row, fields) != (app.session.revision, d.picked, &d.fields)) {
        d.error = None;
        d.refused = None;
    }
    let top = ui.cursor().top();
    let selected = d.picked.is_some() || d.weld.is_some();
    let rows = if selected && ui.available_width() < 290.0 { 2 } else { 1 };
    let footer = crate::ui_kit::Panel::pinned_footer(ui, "bom-actions", rows, |ui| actions(ui, selected));
    let available = ui.available_height().max(1.0);
    let max = if selected || d.error.is_some() { available * 0.55 } else { available };
    let scroll = egui::ScrollArea::vertical().id_salt("report").min_scrolled_height(0.0).max_height(max).show(ui, |ui| report(app, ui, d));
    let row = scroll.inner;
    let report_extent = scroll.content_size.y;

    let mut editor_extent = 0.0;
    if row.is_some() || d.weld.is_some() || d.error.is_some() {
        ui.separator();
        let max = ui.available_height().clamp(1.0, EDITOR_MAX_HEIGHT);
        let scroll = egui::ScrollArea::vertical().id_salt("editor").min_scrolled_height(0.0).max_height(max).show(ui, |ui| {
            if let Some(id) = d.weld {
                weld_fields(app, ui, d, id);
            }
            details(ui, d, &mut app.preferences.own_finishes, row.is_some());
        });
        editor_extent = scroll.content_size.y.min(EDITOR_MAX_HEIGHT) + 2.0 * ui.spacing().item_spacing.y;
    }

    match footer.inner {
        Some(Action::Apply) => {
            if let Some(row) = &row {
                apply(app, d, row);
            } else if let Some(id) = d.weld {
                apply_weld(app, d, id);
            }
        }
        Some(Action::Export(ext)) => export(app, d, ext),
        None => {}
    }
    let natural = report_extent + editor_extent + footer.response.rect.height() + ui.spacing().item_spacing.y;
    crate::panel_runtime::report_content_extent(ui, top, natural, false);
}

enum Action {
    Apply,
    Export(&'static str),
}

fn actions(ui: &mut egui::Ui, selected: bool) -> Option<Action> {
    let buttons = |ui: &mut egui::Ui| {
        let mut action = None;
        if selected {
            let response = crate::ui_kit::button(ui, solidcraft_ui_text::tr_label("Apply"), crate::ui_kit::Button::Normal);
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            if response.clicked() {
                action = Some(Action::Apply);
            }
        }
        for (label, ext) in [("Export CSV…", "csv"), ("Export JSON…", "json")] {
            let response = ui.push_id(ext, |ui| crate::ui_kit::button(ui, solidcraft_ui_text::tr_label(label), crate::ui_kit::Button::Normal)).inner;
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            if response.clicked() {
                action = Some(Action::Export(ext));
            }
        }
        action
    };
    ui.horizontal_wrapped(buttons).inner
}

fn options(ui: &mut egui::Ui, d: &mut BomPanel) {
    let was = (d.view, d.by_definition, d.group_children);
    let available = ui.available_width().min((ui.clip_rect().right() - ui.cursor().left()).max(0.0));
    ui.horizontal_wrapped(|ui| {
        let mut used = 0.0;
        let level_labels = ["Parts only", "Top level", "All levels"];
        let level_width = (level_labels.iter().map(|label| ui_kit::ContentWidth::button(ui, label)).fold(0.0, f32::max) * 3.0).min(available);
        let mut level_selected = View::ALL.iter().position(|v| *v == d.view).unwrap_or(0);
        let response = ui
            .push_id("bom:levels", |ui| {
                ui.allocate_ui(egui::vec2(level_width, ui_kit::row_height()), |ui| {
                    ui_kit::segmented(ui, &mut level_selected, &level_labels, Default::default())
                })
            })
            .inner
            .response;
        solidcraft_ui_registry::publish_target("bom:levels", response.rect);
        d.view = View::ALL.get(level_selected).copied().unwrap_or(View::PartsOnly);
        used += level_width + ui.spacing().item_spacing.x * 3.0;
        ui.separator();

        let group_labels = ["By part number", "By definition"];
        let group_width = (group_labels.iter().map(|label| ui_kit::ContentWidth::button(ui, label)).fold(0.0, f32::max) * 2.0).min(available);
        if used > 0.0 && used + group_width + ui.spacing().item_spacing.x * 3.0 > available {
            ui.end_row();
        }
        let mut group_selected = usize::from(d.by_definition);
        let response = ui
            .push_id("bom:group-by", |ui| {
                ui.allocate_ui(egui::vec2(group_width, ui_kit::row_height()), |ui| {
                    ui_kit::segmented(ui, &mut group_selected, &group_labels, Default::default())
                })
            })
            .inner
            .response;
        solidcraft_ui_registry::publish_target("bom:group-by", response.rect);
        d.by_definition = group_selected == 1;
        ui.separator();
    });
    ui.push_id("bom-group-children", |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let response = crate::ui_kit::checkbox(ui, tr!("bom.group_children"), &mut d.group_children);
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    });
    ui.push_id("bom-show-welds", |ui| {
        let response = crate::ui_kit::checkbox(ui, tr!("bom.welds.show"), &mut d.show_welds);
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
    });
    if was != (d.view, d.by_definition, d.group_children) {
        d.clear_pick();
    }
}

fn report(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut BomPanel) -> Option<Value> {
    options(ui, d);
    let bom = d.rows(app);
    let rows = bom["rows"].as_array().map_or(&[][..], Vec::as_slice);
    d.reconcile_pick(rows);
    ui.separator();
    for (index, warning) in bom["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
        ui_kit::text(ui, &crate::i18n::tr_diagnostic(warning), ui_kit::Text::Note(&format!("bom-warning:{index}")));
    }
    table(ui, d, rows);
    let summary = tr!("bom.summary", rows = &rows.len().to_string(), placed = &text(&bom, "total_occurrences"));
    ui_kit::text(ui, &summary, ui_kit::Text::Note("bom-summary"));
    if d.show_welds {
        ui.separator();
        // (the list as it was stays while it is read again)
        let (read, now) = d.welds(app);
        match read {
            Some(Ok(welds)) => weld_rows(app, ui, d, &welds),
            Some(Err(why)) => {
                ui_kit::text(ui, &why, ui_kit::Text::Note("bom-welds-refused"));
            }
            None => {}
        }
        if !now {
            ui_kit::text(ui, tr!("bom.welds.building"), ui_kit::Text::Note("bom-welds-building"));
            ui.ctx().request_repaint_after(crate::motion_study_job::POLL);
        }
    } else {
        d.weld = None;
    }
    d.picked.and_then(|i| rows.get(i)).cloned()
}

fn flattened_children<'a>(row: &'a Value, prefix: &str) -> Vec<(String, &'a Value)> {
    let mut out = Vec::new();
    let mut stack: Vec<(String, &'a Value)> = row["children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, child)| (format!("{prefix}:child:{idx}"), child))
        .collect();
    while let Some((key, node)) = stack.pop() {
        if let Some(children) = node["children"].as_array() {
            for (idx, child) in children.iter().enumerate().rev() {
                stack.push((format!("{key}:{idx}"), child));
            }
        }
        out.push((key, node));
    }
    out
}

/// A mass of `grams` in kg: 12.05 kg, 0.0079 kg.
fn kilograms(grams: &Value) -> String {
    let Some(kg) = grams.as_f64().map(|g| g / 1000.0) else { return "–".to_owned() };
    if kg >= 0.1 { format!("{kg:.2} kg") } else { format!("{kg:.4} kg") }
}

/// The welds under the parts (W56), one row each, lengths in the design's unit; then what the parts, the weld metal and both
/// weigh, and which welds no mass is known of. A weld is picked by its name ([`weld_fields`]).
/// Those of a linked design stand under them with its name and how many times it is placed; they are edited in that design.
fn weld_rows(app: &SolveApp, ui: &mut egui::Ui, d: &mut BomPanel, welds: &Value) {
    use solidcraft_engine::doc::expr::{length_unit_or_mm, unit_info};
    let unit = length_unit_or_mm(&app.session.doc.units);
    let per = unit_info(unit).map_or(1.0, |(_, mm)| mm);
    let shown = |mm: f64| ((mm / per * 100.0).round() / 100.0).to_string();
    let named = |name: &str| {
        let known = crate::weld_panel::TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(name));
        known.map_or_else(|| name.to_owned(), |t| solidcraft_ui_text::tr_by_id(t.label).to_owned())
    };
    let sizes = |row: &Value| {
        let side = |side: &Value| {
            let one = |(key, mm): (&String, &Value)| {
                let mm = mm.as_f64().unwrap_or_default();
                format!("{key} {}", if key == "n" { mm.to_string() } else { shown(mm) })
            };
            side.as_object().into_iter().flatten().map(one).collect::<Vec<_>>().join(", ")
        };
        row["sizes"].as_array().into_iter().flatten().map(side).collect::<Vec<_>>().join(" / ")
    };
    let labels = [tr!("bom.welds.weld"), tr!("ui.weld.section.type"), tr!("bom.welds.size"), tr!("bom.welds.length"), tr!("ui.weld.several.process")];
    let labels = labels.into_iter().chain([tr!("bom.welds.filler"), tr!("bom.welds.quality"), tr!("bom.welds.mass")]);
    let own = welds["rows"].as_array().into_iter().flatten().map(|row| (None, row));
    let linked = welds["linked"].as_array().into_iter().flatten();
    let linked = linked.flat_map(|part| part["rows"].as_array().into_iter().flatten().map(move |row| (Some(part), row)));
    let lines: Vec<_> = own
        .chain(linked)
        .map(|(of, row)| {
            let name = if row["label"].is_null() { format!("W{}", row["number"]) } else { text(row, "label") };
            let name = of.map_or_else(|| name.clone(), |part| format!("{} ▸ {name} ×{}", text(part, "design"), text(part, "quantity")));
            let length = row["deposited_length_mm"].as_f64().map(|mm| format!("{} {unit}", shown(mm))).unwrap_or_default();
            let mass = row["mass_kg"].as_f64().map(|kg| kilograms(&json!(kg * 1000.0))).unwrap_or_default();
            let [process, filler, quality] = ["process", "filler", "quality"].map(|key| text(row, key));
            (of, row, name, [named(&text(row, "weld_type")), sizes(row), length, process, filler, quality, mass])
        })
        .collect();
    // Every column is as wide as its longest value. Only a filler and the name of a linked design's weld can be longer than there is
    // room for: they get at most the share a part number has above, and the filler takes what is left over.
    let available = ui.available_width();
    let mut widths = [0.0_f32; 8];
    for (of, _, name, cells) in &lines {
        let name = if of.is_some() { ui_kit::ContentWidth::label(ui, name) } else { ui_kit::ContentWidth::button(ui, name) };
        let cells = cells.iter().map(|value| ui_kit::ContentWidth::label(ui, value));
        for (width, needed) in widths.iter_mut().zip(std::iter::once(name).chain(cells)) {
            *width = width.max(needed);
        }
    }
    let (weld, filler) = (tr!("bom.welds.weld"), tr!("bom.welds.filler"));
    let column = |(label, width): (&'static str, f32)| {
        let limited = width.min(available * 0.3).max(ui_kit::ContentWidth::label(ui, label));
        if label == filler {
            ui_kit::Column::new(label, 1.0).flex().min_content_width(limited)
        } else {
            ui_kit::Column::new(label, 0.0).min_content_width(if label == weld { limited } else { width })
        }
    };
    let columns: Vec<_> = labels.zip(widths).map(column).collect();
    let mut clicked = None;
    ui.scope(|ui| {
        ui.set_max_width(ui.available_width().min((ui.clip_rect().right() - ui.cursor().left() - Tokens::get().space_12 * 2.0).max(0.0)));
        ui_kit::table_custom(ui, "bom-welds", &columns, tr!("manage.empty"), |ui, table| {
            table.headers(ui, |_, _| false);
            for (of, row, name, cells) in &lines {
                let id = row["id"].as_u64().filter(|_| of.is_none());
                let picked = id.is_some() && id == d.weld;
                let key = of.map_or_else(|| text(row, "id"), |part| format!("{}/{}", text(part, "design"), text(row, "id")));
                table.row(ui, &key, picked, |line| {
                    line.cell(|ui| {
                        if of.is_some() {
                            ui_kit::text(ui, name, ui_kit::Text::Inline);
                            return;
                        }
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let look = if picked { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small };
                        let response = ui_kit::button(ui, RichText::new(name), look).backing_on_hover_text(name);
                        solidcraft_ui_registry::publish_target(&format!("dialog:weld:{}", text(row, "id")), response.rect);
                        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                        if response.clicked() {
                            clicked = id;
                        }
                    });
                    for value in cells {
                        line.cell(|ui| {
                            ui_kit::text(ui, value, ui_kit::Text::Inline);
                        });
                    }
                });
            }
        });
    });
    if let Some(id) = clicked {
        d.pick_weld(app, id);
    }
    let [parts, metal, total] = ["parts_mass_g", "weld_mass_g", "total_mass_g"].map(|key| kilograms(&welds[key]));
    ui_kit::text(ui, &tr!("bom.welds.masses", parts = &parts, welds = &metal, total = &total), ui_kit::Text::Note("bom-weld-masses"));
    let numbers = |key: &str| {
        let own = welds[key].as_array().into_iter().flatten().map(|n| format!("W{n}"));
        let linked = welds["linked"].as_array().into_iter().flatten();
        let linked = linked.flat_map(|part| part[key].as_array().into_iter().flatten().map(move |n| format!("{} W{n}", text(part, "design"))));
        own.chain(linked).collect::<Vec<_>>().join(", ")
    };
    let (without, inside) = (numbers("without_mass"), numbers("in_parts"));
    if !without.is_empty() {
        ui_kit::text(ui, &tr!("bom.welds.without_mass", welds = &without), ui_kit::Text::Note("bom-welds-without-mass"));
    }
    if !inside.is_empty() {
        ui_kit::text(ui, &tr!("bom.welds.in_parts", welds = &inside), ui_kit::Text::Note("bom-welds-in-parts"));
    }
    for (k, why) in welds["linked_unread"].as_array().into_iter().flatten().filter_map(Value::as_str).enumerate() {
        ui_kit::text(ui, &tr!("bom.welds.unread", why = why), ui_kit::Text::Note(&format!("bom-welds-unread:{k}")));
    }
}

/// The name and the density of the picked weld `id`, to type. None of a weld that is gone.
fn weld_fields(app: &SolveApp, ui: &mut egui::Ui, d: &mut BomPanel, id: u64) {
    if weld_opened(app, id).is_none() {
        d.weld = None;
        return;
    }
    let density = format!("{} (kg/m³)", solidcraft_ui_text::tr_label("Density"));
    let labels = [("bom-weld-name", tr!("bom.welds.weld").to_string()), ("bom-weld-density", density)];
    let mut typed = false;
    for ((key, label), field) in labels.into_iter().zip(d.weld_fields.iter_mut()) {
        let name = ui.label(&label);
        let response = crate::ui_kit::cell_editor(ui, ui.make_persistent_id(key), field, &label, false).labelled_by(name.id);
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
        typed |= response.changed();
    }
    // (a refusal is of what was typed then)
    if typed {
        (d.error, d.refused) = (None, None);
    }
}

fn table(ui: &mut egui::Ui, d: &mut BomPanel, rows: &[Value]) {
    let t = Tokens::get();
    let available = ui.available_width();
    let (mut item_width, mut part_width, mut qty_width) = (0.0_f32, 0.0_f32, 0.0_f32);
    let (mut rev_width, mut def_width, mut mat_width, mut finish_width) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    let children_of: Vec<Vec<(String, &Value)>> = rows.iter().enumerate().map(|(i, row)| flattened_children(row, &i.to_string())).collect();
    for (row, picker) in rows.iter().map(|row| (row, true)).chain(children_of.iter().flat_map(|list| list.iter().map(|(_, child)| (*child, false)))) {
        item_width =
            item_width.max(ui_kit::ContentWidth::monospace(ui, &text(row, "item")) + if picker { ui.spacing().button_padding.x * 2.0 } else { 0.0 });
        part_width = part_width.max(ui_kit::ContentWidth::label(ui, &text(row, "part_number")));
        qty_width = qty_width.max(ui_kit::ContentWidth::monospace(ui, &text(row, "count")));
        rev_width = rev_width.max(ui_kit::ContentWidth::label(ui, &text(row, "revision")));
        def_width = def_width.max(ui_kit::ContentWidth::label(ui, &text(row, "definition")));
        mat_width = mat_width.max(ui_kit::ContentWidth::label(ui, &text(row, MATERIAL)));
        finish_width = finish_width.max(ui_kit::ContentWidth::label(ui, &text(row, FINISH)));
    }
    let cap = (available * 0.18).max(t.control_height * 2.0);
    let width_key = ui.make_persistent_id("bom_column_widths");
    let manual: Vec<Option<f32>> = ui.ctx().data_mut(|m| m.get_persisted(width_key).unwrap_or_default());
    let m = |idx: usize| manual.get(idx).copied().flatten();
    let columns = vec![
        ui_kit::Column::new(tr!("bom.column.item"), 0.0).min_content_width(item_width.min(t.control_height * 2.0)).manual_width(m(0)),
        ui_kit::Column::new("Part number", 0.0).min_content_width(part_width.min(available * 0.3)).manual_width(m(1)),
        ui_kit::Column::new("Description", 1.0)
            .flex()
            .min_content_width(ui_kit::ContentWidth::label(ui, "Description") + t.space_4)
            .manual_width(m(2)),
        ui_kit::Column::new(tr!("bom.column.quantity"), 0.0).min_content_width(qty_width.min(t.control_height * 2.0)).manual_width(m(3)),
        ui_kit::Column::new(tr!("bom.column.revision"), 0.0).min_content_width(rev_width.min(cap)).manual_width(m(4)),
        ui_kit::Column::new(tr!("bom.column.definition"), 0.0).min_content_width(def_width.min(cap)).manual_width(m(5)),
        ui_kit::Column::new("Material", 0.0).min_content_width(mat_width.min(cap)).manual_width(m(6)),
        ui_kit::Column::new(tr!("ui.design_properties.finish"), 0.0).min_content_width(finish_width.min(cap)).manual_width(m(7)),
    ];
    let keys = COLUMN_KEYS.to_vec();
    // Every column stays reachable: a narrow panel scrolls the table sideways.
    // Inline labels retain native text selection and copying; only parent items pick a part.
    let rest = |cells: &mut ui_kit::TableRow<'_>, row: &Value| {
        for key in &keys {
            cells.cell(|ui| {
                let mut value = text(row, key);
                if *key == "description" && value.is_empty() && !keys.contains(&"definition") {
                    value = text(row, "definition");
                }
                let layout =
                    if *key == "count" { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
                ui.with_layout(layout, |ui| ui_kit::text(ui, &value, if *key == "count" { ui_kit::Text::MonoInline } else { ui_kit::Text::Inline }));
            });
        }
    };
    ui.scope(|ui| {
        ui.set_max_width(available.min((ui.clip_rect().right() - ui.cursor().left() - Tokens::get().space_12 * 2.0).max(0.0)));
        ui_kit::table_custom(ui, "bom", &columns, tr!("manage.empty"), |ui, table| {
            table.headers_resizable(ui, width_key, |_, _| false);
            for (i, row) in rows.iter().enumerate() {
                let editable = row["components"].as_array().is_some_and(|c| !c.is_empty());
                let picked = editable && d.picked == Some(i);
                table.row(ui, &i.to_string(), picked, |cells| {
                    cells.cell(|ui| {
                        let item = text(row, "item");
                        if !editable {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui_kit::text(ui, &item, ui_kit::Text::MonoInline));
                            return;
                        }
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        let response = ui
                            .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui_kit::button(
                                    ui,
                                    RichText::new(&item).font(egui::FontId::monospace(t.font_body)),
                                    if picked { ui_kit::Button::SmallSelected } else { ui_kit::Button::Small },
                                )
                            })
                            .inner
                            .backing_on_hover_text(&item);
                        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), picked, &item));
                        solidcraft_ui_registry::publish_target(&format!("dialog:list:{i}"), response.rect);
                        if picked || response.has_focus() {
                            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                        }
                        if response.clicked() {
                            if picked {
                                d.clear_pick();
                            } else {
                                d.pick_row(i, row);
                            }
                        }
                    });
                    rest(cells, row);
                });
                for (child_key, c) in children_of.get(i).map(Vec::as_slice).unwrap_or(&[]) {
                    table.row(ui, child_key, false, |cells| {
                        cells.cell(|ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui_kit::text(ui, &text(c, "item"), ui_kit::Text::MonoInline)
                            });
                        });
                        rest(cells, c);
                    });
                }
            }
        });
    });
}

fn details(ui: &mut egui::Ui, d: &mut BomPanel, own_finishes: &mut Vec<String>, selected: bool) {
    if selected {
        for (key, field) in edit_keys().zip(d.fields.iter_mut()) {
            let label = field_label(key);
            let name = ui.label(label);
            if key == FINISH {
                // The pick list sits beside the text, which keeps what is typed as it is.
                crate::finish_field::editor(ui, "bom_panel", field, own_finishes, ui_kit::text_field);
                continue;
            }
            let response = crate::ui_kit::cell_editor(ui, ui.make_persistent_id(key), field, label, false).labelled_by(name.id);
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
        }
    }
    if let Some(e) = &d.error {
        ui.label(RichText::new(e).color(Tokens::get().error));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;
    use crate::ui_kit::test_support;

    fn open_report(h: &mut Harness) {
        h.call("ui.resize", json!({"width":1600,"height":1000}));
        h.step(&json!({"start":"assembly.bom"})).unwrap();
        h.frames(4);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({
                    "target":{"type":"instance","id":"bom"},"size":{"width":720,"height":400},"thickness_only":true
                }),
            )
            .unwrap();
        h.frames(4);
    }

    /// #39156: Escape closes Review and then Bill of Materials, one a press.
    #[test]
    fn escape_closes_review_and_then_the_report() {
        let mut h = Harness::new();
        open_report(&mut h);
        h.app.run("view.review", json!({"visible": true})).unwrap();
        h.frames(4);
        // A pin being placed takes the first press and leaves both windows.
        h.app.review.placing = true;
        h.run(&json!([{"key":"Escape"}])).unwrap();
        h.frames(2);
        assert!(!h.app.review.placing && h.app.review.open && h.app.bom.is_some(), "only the placing ends");
        h.run(&json!([{"key":"Escape"}])).unwrap();
        h.frames(2);
        assert!(!h.app.review.open && h.app.bom.is_some(), "Review closes first");
        h.run(&json!([{"key":"Escape"}])).unwrap();
        h.frames(2);
        assert!(h.app.bom.is_none(), "then the report");
    }

    /// #32620: a parent saved before links recorded suppressions must warn in the report itself.
    #[test]
    fn an_old_link_shows_the_update_links_note_above_the_table_until_refreshed() {
        use crate::i18n::LocaleNames as _;

        let mut h = Harness::new();
        let unit = h.dir.join("Mount.sc");
        let parent = h.dir.join("old-linked-parent.json");
        let mut source = solidcraft_engine_app::session();
        source.execute("component.create", &json!({"name": "Plate"})).unwrap();
        source.execute("solid.box", &json!({"length": 40, "width": 20, "height": 3})).unwrap();
        source.execute("component.activate", &json!({"component": 0})).unwrap();
        source.execute("component.create", &json!({"name": "Pin"})).unwrap();
        source.execute("solid.cylinder", &json!({"diameter": 4, "height": 12, "base": [10, 10, 3]})).unwrap();
        let pin = source.doc.features.last().unwrap().id;
        source.execute("component.activate", &json!({"component": 0})).unwrap();
        source.execute("timeline.suppress", &json!({"feature": pin, "suppressed": true})).unwrap();
        source.execute("file.save", &json!({"path": unit})).unwrap();
        let mut host = solidcraft_engine_app::session();
        let link = host.execute("component.insert_design", &json!({"path": unit, "structure": true})).unwrap();
        let mut design = serde_json::to_value(&*host.doc).unwrap();
        let tree = &mut design["links"][link["component"].to_string()]["tree"];
        assert!(tree.as_object_mut().unwrap().remove("suppressing").is_some());
        std::fs::write(&parent, serde_json::to_vec(&design).unwrap()).unwrap();

        h.app.run("doc.open", json!({"path": parent})).unwrap();
        open_report(&mut h);
        let reply = h.app.session.execute("assembly.bom", &json!({})).unwrap();
        let note = reply["warnings"][0].as_str().unwrap();
        assert!(note.contains("Mount") && note.contains("Update Links") && h.widget(note).is_some(), "{note}");
        let warning = solidcraft_ui_registry::rect_of("dialog:note:bom-warning:0").unwrap();
        let table = solidcraft_ui_registry::rect_of("dialog:table:bom:viewport").unwrap();
        assert!(warning.bottom() <= table.top(), "{warning:?} above {table:?}");
        let de = solidcraft_ui_text::Locale::for_language("de");
        let translated = de.diagnostic(note);
        assert!(translated.contains("Mount") && translated.contains(de.text("cmd.component_update_links")), "{translated}");

        h.app.run("component.update_links", json!({})).unwrap();
        h.frames(4);
        assert!(h.widget(note).is_none());
        assert!(h.widget("1 rows, 1 placed").is_some());
    }

    #[test]
    fn the_panel_lists_counts_and_edits_a_part_number() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]})).unwrap();
        open_report(&mut h);
        assert!(h.app.bom.is_some(), "ui.start opens the panel");
        h.frames(2);
        assert!(h.widget("Export CSV…").is_some());
        assert!(h.widget("1 rows, 2 placed").is_some());
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "1"})).unwrap();
        let d = h.app.bom.as_mut().unwrap();
        assert_eq!(d.picked, Some(0));
        d.fields[0] = "PL-100".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        let m = h.app.session.execute("component.metadata", &json!({"component": "Plate"})).unwrap();
        assert_eq!(m["part_number"], "PL-100");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.frames(2);
        assert!(h.widget("PL-100").is_some(), "the list follows the change");
    }

    /// W56: Show Welds is off when the report opens. On, the weld stands under the parts, and the three masses under it; one
    /// with no density is named.
    #[test]
    fn the_welds_are_listed_under_the_parts_when_asked_w56() {
        let mut h = Harness::new();
        crate::dialogs_weld::tests::tee_weld(&mut h.app, 0);
        h.settle();
        open_report(&mut h);
        let masses = || solidcraft_ui_registry::rect_of("dialog:note:bom-weld-masses").is_some();
        assert!(!h.app.bom.as_ref().unwrap().show_welds && !masses() && h.widget("Show welds").is_some());
        h.app.bom.as_mut().unwrap().show_welds = true;
        h.frames(3);
        h.settle();
        h.frames(3);
        assert!(h.widget("W1").is_some() && masses());
        assert_eq!(h.app.session.doc.welds[0].settings.density, None);
        assert!(solidcraft_ui_registry::rect_of("dialog:note:bom-welds-without-mass").is_some());

        // H66: picked by its name, it takes another one and a density, and is weighed then
        let id = h.app.session.doc.welds[0].id;
        h.step(&json!({"click": {"handle": format!("dialog:weld:{id}")}})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().weld, Some(id));
        h.app.bom.as_mut().unwrap().weld_fields = ["Rib left".into(), "7850".into()];
        h.frames(2);
        // (Apply is in the footer: in view however long the list is)
        h.step(&json!({"widget": "Apply"})).unwrap();
        h.settle();
        h.frames(3);
        let weld = &h.app.session.doc.welds[0];
        assert_eq!((weld.label.as_deref(), weld.settings.density), (Some("Rib left"), Some(7850.0)), "{:?}", h.app.bom.as_ref().unwrap().error);
        assert!(h.widget("Rib left").is_some());
        let mass = |d: &super::BomPanel| d.welds.as_ref().and_then(|(_, read)| read.as_ref().ok()?["rows"][0]["mass_kg"].as_f64());
        assert!(h.app.bom.as_ref().and_then(mass).is_some_and(|kg| kg > 0.0));

        // with threads the welds are read beside the window, the frame does not wait
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
        let mut d = super::BomPanel { show_welds: true, ..Default::default() };
        assert!(matches!(d.welds(&h.app), (None, false)) && d.reading.is_some());
        let began = std::time::Instant::now();
        while !d.welds(&h.app).1 && began.elapsed() < std::time::Duration::from_secs(60) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(mass(&d).is_some_and(|kg| kg > 0.0));
    }

    /// H114, H83: a design with one weld linked and placed twice: its weld stands in the list with the design's name and "×2", as text,
    /// not to be picked, and is named as one with no density. With its file gone a note under the list says so.
    #[test]
    fn the_welds_of_a_linked_design_are_listed_with_its_name_and_count_w956e() {
        let mut h = Harness::new();
        let frame = h.dir.join("Frame.sc");
        let id = {
            let mut made = crate::SolveApp::new(solidcraft_engine::Session::default(), crate::Services::default());
            let id = crate::dialogs_weld::tests::tee_weld(&mut made, 0);
            made.session.execute("file.save", &json!({"path": frame})).unwrap();
            id
        };
        let link = h.app.run("component.insert_design", json!({"path": frame, "name": "Frame"})).unwrap();
        h.app.run("occurrence.copy", json!({"component": link["component"], "translate": [200, 0, 0]})).unwrap();
        h.settle();
        open_report(&mut h);
        let shown = |h: &mut Harness| {
            h.frames(3);
            h.settle();
            h.frames(3);
        };
        let row = "Frame ▸ W1 ×2";
        assert!(h.widget(row).is_none());
        h.app.bom.as_mut().unwrap().show_welds = true;
        shown(&mut h);
        assert!(h.widget(row).is_some() && h.widget("W1").is_none());
        assert!(solidcraft_ui_registry::rect_of(&format!("dialog:weld:{id}")).is_none(), "edited in its own design");
        let note = |id: &str| solidcraft_ui_registry::rect_of(&format!("dialog:note:{id}")).is_some();
        assert!(note("bom-weld-masses") && note("bom-welds-without-mass") && !note("bom-welds-unread:0"));

        std::fs::remove_file(&frame).unwrap();
        h.app.run("occurrence.copy", json!({"component": link["component"], "translate": [400, 0, 0]})).unwrap();
        shown(&mut h);
        assert!(note("bom-welds-unread:0") && h.widget("Frame ▸ W1 ×3").is_none());
    }

    #[test]
    fn a_refused_apply_keeps_its_message_until_the_row_or_its_fields_change() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("component.create", json!({"name": "Bracket"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        // Select item buttons by their handles because quantity cells can show the same numbers.
        h.app.run("occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "Plate", "translate": [100, 0, 0]})).unwrap();
        open_report(&mut h);
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click": {"handle": "dialog:list:0"}})).unwrap();
        h.app.bom.as_mut().unwrap().fields[0] = "PL\u{7}".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        let refused = h.app.bom.as_ref().unwrap().error.clone();
        assert!(refused.as_deref().is_some_and(|e| e.contains("control character")), "{refused:?}");
        assert_eq!(h.app.session.undo.len(), undo, "nothing applied");
        // Correcting the field takes the refusal away before Apply is clicked again.
        h.app.bom.as_mut().unwrap().fields[0] = "PL-100".into();
        h.frames(2);
        assert_eq!(h.app.bom.as_ref().unwrap().error, None, "the message was about the control character, which is gone");
        // The message is about the row and fields Apply ran with (#641): a change to another
        // field takes it away too, and the next Apply refuses again.
        h.app.bom.as_mut().unwrap().fields[0] = "PL\u{7}".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, refused);
        h.app.bom.as_mut().unwrap().fields[1] = "Plate, 3 mm".into();
        h.frames(2);
        assert_eq!(h.app.bom.as_ref().unwrap().error, None, "the fields differ from the refused ones");
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, refused, "the same reason again");
        assert_eq!(h.app.session.undo.len(), undo, "nothing applied");
        // Picking another row takes it away: the message was about the Plate row.
        h.step(&json!({"click": {"handle": "dialog:list:1"}})).unwrap();
        assert_eq!(h.app.bom.as_mut().unwrap().picked, Some(1));
        assert_eq!(h.app.bom.as_ref().unwrap().error, None, "another row is picked");
        h.step(&json!({"click": {"handle": "dialog:list:0"}})).unwrap();
        h.app.bom.as_mut().unwrap().fields[0] = "PL\u{7}".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, refused);
        // So does a change to the design, whose rows the picked index counts: the message was
        // about the design Apply ran on.
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        assert_eq!(h.app.bom.as_ref().unwrap().error, None, "the design changed under the row");
    }

    #[test]
    fn a_picked_row_edits_each_bill_of_materials_key_under_its_label() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        // Two placed, so the Qty cell ("2") isn't mistaken for the row's item number ("1").
        h.app.run("occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]})).unwrap();
        h.app.run("component.metadata.set", json!({"component": "Plate", "part_number": "PL-100", "revision": "A"})).unwrap();
        open_report(&mut h);
        h.frames(2);
        // The report column says "Rev"; "Revision" is the edit field's label.
        assert!(h.widget("Revision").is_none());
        h.step(&json!({"widget": "1"})).unwrap();
        h.frames(2);
        assert!(h.widget("Revision").is_some());
        let d = h.app.bom.as_mut().unwrap();
        assert_eq!(d.fields, ["PL-100", "", "A", "", ""], "the row's fields, in the bill of materials' order, then material and finish");
        d.fields[1] = "Plate, 3 mm".into();
        d.fields[2] = "B".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        let m = h.app.session.execute("component.metadata", &json!({"component": "Plate"})).unwrap();
        assert_eq!((&m["part_number"], &m["description"], &m["revision"]), (&json!("PL-100"), &json!("Plate, 3 mm"), &json!("B")), "{m}");
    }

    /// A picked row edits its static material and its finish beside the bill of materials' keys: a
    /// material the row only works out from its bodies is not offered as typed text, so Apply never
    /// turns it into a static one.
    #[test]
    fn a_picked_row_edits_its_material_and_finish() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]})).unwrap();
        open_report(&mut h);
        h.frames(2);
        h.step(&json!({"widget": "1"})).unwrap();
        h.frames(2);
        assert!(h.widget("Finish").is_some() && h.widget("Material").is_some(), "both are edit fields");
        let d = h.app.bom.as_mut().unwrap();
        assert_eq!(d.fields, ["", "", "", "", ""], "the worked-out material is not a typed one");
        d.fields[3] = "304, 2 mm".into();
        d.fields[4] = "Powder coat, RAL 9005, matt".into();
        h.frames(2);
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "Apply"})).unwrap();
        let m = h.app.session.execute("component.metadata", &json!({"component": "Plate"})).unwrap();
        assert_eq!((&m["material"], &m["finish"]), (&json!("304, 2 mm"), &json!("Powder coat, RAL 9005, matt")), "{m}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.frames(2);
        assert!(h.widget("Powder coat, RAL 9005, matt").is_some(), "the list follows the change");
    }

    /// A design of one part is its own row, and the design holds what a part would: Apply on it sets
    /// the design's properties, not a component's.
    #[test]
    fn the_row_of_a_single_part_design_edits_the_design() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        open_report(&mut h);
        h.frames(2);
        // The Qty cell reads "1" too, so the row is picked as a click on its item would: no widget name tells them apart.
        let row = h.app.session.execute("assembly.bom", &json!({})).unwrap()["rows"][0].clone();
        assert_eq!(row["components"], json!([0]), "the design is the part: {row}");
        let d = h.app.bom.as_mut().unwrap();
        d.pick_row(0, &row);
        d.fields[0] = "SP-1".into();
        d.fields[3] = "CRS, 16 ga".into();
        d.fields[4] = "Zinc plate, clear".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, None);
        let m = &h.app.session.doc.metadata;
        assert_eq!((m.part_number(), m.text("material"), m.text("finish")), (Some("SP-1"), Some("CRS, 16 ga"), Some("Zinc plate, clear")));
    }

    /// What Apply sent is what the design holds, so the next Apply compares with that, not with what the
    /// row had when it was picked: material B applied to a row that opened with A, then A typed back,
    /// puts A back. A refused Apply changes nothing the next one compares with.
    #[test]
    fn apply_compares_with_what_it_last_wrote_not_with_what_the_row_opened_with() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("document.metadata.set", json!({"values": {"material": "A", "finish": "Mill finish"}})).unwrap();
        open_report(&mut h);
        h.frames(2);
        let row = h.app.session.execute("assembly.bom", &json!({})).unwrap()["rows"][0].clone();
        h.app.bom.as_mut().unwrap().pick_row(0, &row);
        let material = |h: &Harness| h.app.session.doc.metadata.text("material").map(str::to_string);
        let set = |h: &mut Harness, text: &str| {
            h.app.bom.as_mut().unwrap().fields[3] = text.into();
            h.frames(2);
            h.step(&json!({"widget": "Apply"})).unwrap();
        };
        assert_eq!(h.app.bom.as_ref().unwrap().fields[3], "A");
        set(&mut h, "B");
        assert_eq!((material(&h), h.app.bom.as_ref().unwrap().error.clone()), (Some("B".into()), None));
        set(&mut h, "A");
        assert_eq!((material(&h), h.app.bom.as_ref().unwrap().error.clone()), (Some("A".into()), None), "A is written back");
        // A refused write leaves the design, and what the next Apply compares with, as they were.
        set(&mut h, &"x".repeat(5000));
        assert!(h.app.bom.as_ref().unwrap().error.is_some());
        assert_eq!(material(&h), Some("A".into()));
        set(&mut h, "B");
        assert_eq!((material(&h), h.app.bom.as_ref().unwrap().error.clone()), (Some("B".into()), None));
        set(&mut h, "A");
        assert_eq!(material(&h), Some("A".into()));
    }

    /// A row grouped by part number covers several definitions and shows the first description and
    /// revision they give. Apply writes only what was edited (#22868): untouched, it changes nothing,
    /// and a finish typed in reaches every definition while each keeps its own description and revision.
    #[test]
    fn apply_on_a_grouped_row_writes_only_the_edited_fields() {
        let mut h = Harness::new();
        for (name, rev) in [("Bracket A", "A"), ("Bracket B", "B")] {
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5})).unwrap();
            let description = format!("{name} description");
            h.app
                .run("component.metadata.set", json!({"component": name, "part_number": "BR-100", "description": description, "revision": rev}))
                .unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
        }
        open_report(&mut h);
        h.frames(2);
        assert!(h.widget("1 rows, 2 placed").is_some(), "one row for both brackets");
        h.step(&json!({"click": {"handle": "dialog:list:0"}})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().fields, ["BR-100", "Bracket A description", "A", "", ""], "the first definition's");
        let meta = |h: &mut Harness, name: &str| {
            let m = h.app.session.execute("component.metadata", &json!({"component": name})).unwrap();
            [&m["part_number"], &m["description"], &m["revision"], &m["finish"]].map(|v| v.as_str().unwrap_or_default().to_string())
        };
        let undo = h.app.session.undo.len();
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, None);
        assert_eq!(meta(&mut h, "Bracket B"), ["BR-100", "Bracket B description", "B", ""], "nothing edited, nothing written");
        assert_eq!(meta(&mut h, "Bracket A"), ["BR-100", "Bracket A description", "A", ""]);
        assert_eq!(h.app.session.undo.len(), undo, "no undo step for an Apply that changes nothing");
        h.app.bom.as_mut().unwrap().fields[4] = "Zinc plated".into();
        h.frames(2);
        h.step(&json!({"widget": "Apply"})).unwrap();
        assert_eq!(h.app.bom.as_ref().unwrap().error, None);
        assert_eq!(meta(&mut h, "Bracket A"), ["BR-100", "Bracket A description", "A", "Zinc plated"]);
        assert_eq!(meta(&mut h, "Bracket B"), ["BR-100", "Bracket B description", "B", "Zinc plated"], "only the finish reaches Bracket B");
        assert_eq!(h.app.session.undo.len(), undo + 2, "one undo step per definition");
    }

    #[test]
    fn the_table_keeps_every_column_and_scrolls_sideways_in_narrow_panels() {
        let h = Harness::new();
        let ctx = h.ctx.clone();
        let rows = [
            json!({"item": 1234, "components": [1], "part_number": "PL-100", "description": "Socket head cap screw ".repeat(20), "count": 12}),
            json!({"item": 4321, "components": [2], "part_number": "HG-200", "description": "Bolt", "count": 34}),
        ];
        for width in [720.0, 420.0, 280.0, 250.0, 240.0] {
            let mut painted = Vec::new();
            for _ in 0..2 {
                solidcraft_ui_registry::clear_handles();
                painted = test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
                    ui.set_width(width);
                    super::table(ui, &mut super::BomPanel::default(), &rows);
                })
                .shapes;
            }
            let viewport = solidcraft_ui_registry::rect_of("dialog:table:bom:viewport").unwrap();
            let content = solidcraft_ui_registry::count_of("dialog:table:bom:content_width").unwrap() as f32;
            assert!(viewport.width() <= width, "the card stays inside the panel: {viewport:?}");
            assert!(content + 1.0 >= viewport.width(), "the table is never narrower than its card: {width}, {content}, {viewport:?}");
            for column in ["Rev", "Definition"] {
                assert!(solidcraft_ui_registry::rect_of(&format!("dialog:column:bom:{column}")).is_some(), "{column} stays reachable at {width}");
            }
            let item = solidcraft_ui_registry::rect_of("dialog:table:bom:0:cell:Item").unwrap();
            let picker = solidcraft_ui_registry::rect_of("dialog:list:0").unwrap();
            assert!(item.contains_rect(picker), "the item picker fits its cell");
            assert!((item.right() - picker.right()).abs() < 1.0, "item numbers align to the right");
            let qty = solidcraft_ui_registry::rect_of("dialog:table:bom:0:cell:Qty").unwrap();
            let value = solidcraft_ui_registry::rect_of("dialog:inline:12").unwrap();
            assert!((qty.right() - value.right()).abs() < 1.0, "quantity is right aligned: {qty:?}, {value:?}");
            let other = solidcraft_ui_registry::rect_of("dialog:inline:34").unwrap();
            assert!((value.right() - other.right()).abs() < 1.0 && (value.width() - other.width()).abs() < 1.0, "quantities use tabular alignment");
            let mut numbers = 0;
            let mut truncated_description = false;
            for shape in &painted {
                if let egui::Shape::Text(text) = &shape.shape {
                    if text.galley.text() == "Description" && width >= 420.0 {
                        assert!(!text.galley.elided, "the Description header keeps its full label");
                    }
                    if text.galley.text().starts_with("Socket head cap screw") {
                        assert!(text.galley.elided, "long descriptions use an ellipsis, not viewport clipping");
                        truncated_description = true;
                    }
                    if matches!(text.galley.text(), "1234" | "4321" | "12" | "34") {
                        assert!(text.galley.job.sections.iter().all(|s| s.format.font_id.family == egui::FontFamily::Monospace));
                        numbers += 1;
                    }
                }
            }
            assert!(numbers >= 2, "the item numbers are painted at {width}, and quantities when not scrolled out");
            assert!(truncated_description, "the description is painted at {width}");
        }
    }

    /// W221: the list of welds shows each value in full where there is room: two sizes a side, a mass, a linked weld's name. A
    /// filler and a linked weld's name longer than their share are cut with an ellipsis, at most 30 % of the list wide. In a narrow
    /// panel the list scrolls sideways.
    #[test]
    fn the_welds_values_are_shown_in_full_where_there_is_room_w221() {
        let h = Harness::new();
        let row = |id: u64, sizes: serde_json::Value, filler: &str| {
            json!({"id": id, "number": id, "label": null, "weld_type": "fillet", "sizes": sizes, "deposited_length_mm": 1234.56,
                "process": "135", "filler": filler, "quality": "ISO 13919-1-B", "mass_kg": 0.0079})
        };
        let long = "ISO 14341-A G 42 4 M21 3Si1 ".repeat(5);
        let welds = json!({
            "rows": [row(1, json!([{"z1": 5.25, "z2": 8.75}, {"a": 3.5}]), &long), row(2, json!([{"a": 4.0}]), "ER70S-6")],
            "linked": [
                {"design": "Base frame left", "quantity": 12, "rows": [row(3, json!([{"a": 4.0}]), "")]},
                {"design": "Base frame ".repeat(9), "quantity": 2, "rows": [row(4, json!([{"a": 4.0}]), "")]}
            ],
            "parts_mass_g": 1000.0, "weld_mass_g": 7.9, "total_mass_g": 1007.9
        });
        for width in [1400.0, 420.0, 280.0] {
            let mut painted = Vec::new();
            for _ in 0..2 {
                solidcraft_ui_registry::clear_handles();
                painted = test_support::raw_frame(&h.ctx, egui::RawInput::default(), |ui| {
                    ui.set_width(width);
                    super::weld_rows(&h.app, ui, &mut super::BomPanel::default(), &welds);
                })
                .shapes;
            }
            let viewport = solidcraft_ui_registry::rect_of("dialog:table:bom-welds:viewport").unwrap();
            let content = solidcraft_ui_registry::count_of("dialog:table:bom-welds:content_width").unwrap() as f32;
            assert!(viewport.width() <= width, "the list stays inside the panel: {viewport:?}");
            assert_eq!(content > viewport.width() + 1.0, width < 1000.0, "it scrolls sideways where it is too narrow: {width}, {content}");
            let texts: Vec<_> = painted
                .iter()
                .filter_map(
                    |shape| if let egui::Shape::Text(text) = &shape.shape { Some((text.galley.text().to_owned(), text.galley.elided)) } else { None },
                )
                .collect();
            for (value, elided) in &texts {
                let long = *value == long || value.starts_with("Base frame Base frame");
                assert!(*elided == long || (width < 1000.0 && value.starts_with("Base frame left")), "{value:?} at {width}");
            }
            let column = |name: &str| solidcraft_ui_registry::rect_of(&format!("dialog:column:bom-welds:{name}")).map_or(0.0, |rect| rect.width());
            assert!(column("Weld") <= (width * 0.3).max(60.0), "{} at {width}", column("Weld"));
            // (what is scrolled out of a narrow panel is not painted)
            for value in ["z1 5.25, z2 8.75 / a 3.5", "Base frame left ▸ W3 ×12", "1234.56 mm", "ISO 13919-1-B", "0.0079 kg", "ER70S-6"] {
                assert!(width < 1000.0 || texts.iter().any(|(text, _)| text == value), "{value} is shown at {width}: {texts:?}");
            }
        }
    }

    #[test]
    fn several_rows_and_option_controls_have_no_widget_id_clashes() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.ctx.options_mut(|options| options.warn_on_id_clash = true);
        h.app.run("component.create", json!({"name":"Plate"})).unwrap();
        h.app.run("solid.box", json!({"length":40,"width":20,"height":3})).unwrap();
        h.app
            .run(
                "component.metadata.set",
                json!({"component":"Plate","part_number":"PL-100","description":"Plate, 3 mm","material":"304, 2 mm","finish":"Brushed"}),
            )
            .unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        for x in [50, 100] {
            h.app.run("occurrence.copy", json!({"component":"Plate","translate":[x,0,0]})).unwrap();
        }
        h.app.run("component.create", json!({"name":"Hinge"})).unwrap();
        h.app.run("solid.box", json!({"length":10,"width":8,"height":4})).unwrap();
        h.app.run("component.metadata.set", json!({"component":"Hinge","part_number":"HG-200"})).unwrap();
        h.app.run("component.create", json!({"name":"Pin"})).unwrap();
        h.app.run("solid.box", json!({"length":2,"width":2,"height":8})).unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        // Test change: the right column starts below the view navigator, about 124 px lower than
        // it used to, so the window is that much taller to keep the panel's height (and the
        // report's share of it) where the widths below were judged.
        h.call("ui.resize", json!({"width":1280,"height":850}));
        h.step(&json!({"start":"assembly.bom"})).unwrap();
        h.app.bom.as_mut().unwrap().group_children = true;
        for width in [280, 420, 560, 720, 900] {
            if width == 900 {
                h.call("ui.resize", json!({"width":1600,"height":850}));
                h.frames(2);
            }
            h.app
                .run_panel_command(
                    "panel.resize",
                    &json!({
                        "target":{"type":"instance","id":"bom"},"size":{"width":width,"height":500},"thickness_only":true
                    }),
                )
                .unwrap();
            h.frames(4);
            h.step(&json!({"click":{"handle":"dialog:list:0"}})).unwrap();
            h.frames(2);
            let warnings: Vec<_> = h
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text().contains("use of ") && text.galley.text().contains(" ID ") => {
                        Some(text.galley.text().to_owned())
                    }
                    _ => None,
                })
                .collect();
            assert!(warnings.is_empty(), "panel width {width}: {warnings:?}");
            let tree = h.output.accesskit_update.as_ref().unwrap();
            let ids: Vec<_> = ["Parts only", "By part number"]
                .iter()
                .map(|value| {
                    tree.nodes.iter().find(|(_, node)| node.label() == Some(*value) || node.value() == Some(*value)).map(|(id, _)| *id).unwrap()
                })
                .collect();
            assert_ne!(ids[0], ids[1], "the two option controls have different native IDs");
            let cached = &h.app.bom.as_ref().unwrap().cache.as_ref().unwrap().2;
            assert_eq!(cached["rows"].as_array().unwrap().len(), 2);
            assert_eq!(cached["total_occurrences"], 5);
            let viewport = solidcraft_ui_registry::rect_of("dialog:table:bom:viewport").unwrap();
            let section = h.app.universal_panel_frame().unwrap().layout.sections.iter().find(|section| section.instance.0 == "bom").unwrap();
            assert!((section.outer.size.width - width as f32).abs() <= 1.0, "the test exercises the requested whole-panel width {width}");
            let panel = crate::panel_runtime::egui_rect(section.outer).expand(1.0);
            assert!(panel.contains_rect(viewport), "the table stays inside the whole panel at {width}: {viewport:?} {panel:?}");
            for key in ["bom:levels", "bom:group-by", "dialog:note:bom-summary"] {
                let rect = solidcraft_ui_registry::rect_of(key).unwrap();
                assert!(panel.contains_rect(rect), "{key} stays inside the whole panel at {width}: {rect:?}, {panel:?}");
            }
            for label in ["Sub-parts in their part's row", "Export CSV…", "Export JSON…"] {
                let [x, y] = h.widget(label).unwrap();
                assert!(panel.contains(egui::pos2(x as f32, y as f32)), "{label} stays inside the whole panel at {width}");
            }
            let quantity = solidcraft_ui_registry::rect_of("dialog:column:bom:Qty").unwrap();
            assert!(viewport.expand(1.0).contains_rect(quantity), "quantity is visible at panel width {width}");
            let part = solidcraft_ui_registry::rect_of("dialog:column:bom:Part number").unwrap();
            assert!(viewport.expand(1.0).contains_rect(part), "part numbers are visible at panel width {width}");
            if width == 900 {
                let rows = cached["rows"].as_array().unwrap();
                let index = rows.iter().position(|row| row["part_number"] == "PL-100").unwrap();
                for (column, value) in [("Material", "304, 2 mm"), ("Finish", "Brushed")] {
                    let cell = solidcraft_ui_registry::rect_of(&format!("dialog:table:bom:{index}:cell:{column}")).unwrap();
                    let caption = solidcraft_ui_registry::rect_of(&format!("dialog:inline:{value}")).unwrap();
                    // The report scrolls vertically beside the editor; column fit concerns X.
                    let visible = viewport.expand(1.0);
                    assert!(
                        cell.left() >= visible.left() && cell.right() <= visible.right(),
                        "the wide table retains main's {column} column horizontally: viewport={viewport:?}, cell={cell:?}"
                    );
                    assert!(cell.contains_rect(caption), "{column} contains its whole caption: cell={cell:?}, caption={caption:?}");
                }
            }
        }
    }

    #[test]
    fn report_text_can_be_selected_and_copied_without_editing_a_part() {
        let mut h = Harness::new();
        h.app.run("component.create", json!({"name": "Plate"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 3})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let description = "Plate, 3 mm";
        h.app.run("component.metadata.set", json!({"component": "Plate", "description": description})).unwrap();
        open_report(&mut h);
        let undo = h.app.session.undo.len();
        for value in [description, "1"] {
            let rect = solidcraft_ui_registry::rect_of(&format!("dialog:inline:{value}")).unwrap();
            h.frame_with(test_support::pointer(rect.left_center(), true));
            h.frame_with(vec![egui::Event::PointerMoved(rect.right_center())]);
            h.frame_with(test_support::pointer(rect.right_center(), false));
            h.frame_with(vec![egui::Event::Copy]);
            assert!(h.output.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(text) if text == value)), "copy {value}");
        }
        assert_eq!(h.app.bom.as_ref().unwrap().picked, None);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn sub_parts_show_under_their_part() {
        let mut h = Harness::new();
        let bolt = h.app.run("parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 30, "point": [0, 0, 0]})).unwrap();
        h.app.run("component.activate", json!({"component": bolt["component"]})).unwrap();
        h.app.run("parts.insert", json!({"family": "hex_nut", "size": "M6", "point": [0, 0, -4]})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        open_report(&mut h);
        h.frames(2);
        assert!(h.widget("2 rows, 2 placed").is_some());
        h.step(&json!({"widget": "Sub-parts in their part's row"})).unwrap();
        h.frames(2);
        assert!(h.widget("1 rows, 2 placed").is_some());
        assert!(h.widget("1.1").is_some(), "the nut under its bolt");
    }

    #[test]
    fn panel_height_does_not_creep_with_many_parts() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width": 1600, "height": 1000}));
        for i in 0..24 {
            h.app.run("component.create", json!({"name": format!("Part {i}")})).unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 5})).unwrap();
            h.app.run("component.activate", json!({"component": 0})).unwrap();
        }
        h.step(&json!({"start": "assembly.bom"})).unwrap();
        h.frames(2);
        let section_height =
            |h: &Harness| h.app.universal_panel_frame().unwrap().layout.sections.iter().find(|s| s.instance.0 == "bom").unwrap().outer.size.height;
        let first = section_height(&h);
        h.frames(10);
        let later = section_height(&h);
        assert!((later - first).abs() <= 1.0, "panel height should stay settled: first={first}, later={later}");
    }

    #[test]
    fn all_levels_lists_subassemblies_and_nested_parts() {
        let mut h = Harness::new();
        let outer = h.app.run("component.create", json!({"name": "Outer"})).unwrap();
        h.app.run("component.activate", json!({"component": outer["component"]})).unwrap();
        let inner = h.app.run("component.create", json!({"name": "Inner"})).unwrap();
        h.app.run("component.activate", json!({"component": inner["component"]})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        open_report(&mut h);
        h.frames(2);
        if h.widget("All levels").is_none() {
            h.step(&json!({"widget": "Parts only"})).unwrap();
            h.frames(2);
        }
        h.step(&json!({"widget": "All levels"})).unwrap();
        h.frames(2);
        assert_eq!(h.app.bom.as_ref().unwrap().view, super::View::AllLevels);
        assert!(h.widget("1").is_some(), "outer assembly row");
        assert!(h.widget("1.1").is_some(), "inner subassembly/part row");
    }
}
