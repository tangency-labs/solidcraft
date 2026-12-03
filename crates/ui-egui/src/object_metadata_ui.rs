//! Phase 3 Object Attributes UI (#23211):
//! - Dedicated **Attributes** window styled like SolidCraft's Parameters window (`ui_kit::Window`
//!   at 3× card width + `ui_kit::table_custom` with collapsible category bands, aligned columns,
//!   inline filter, and an editor form below).
//! - Opened from the right-click context menu on any supported object (bodies, occurrences,
//!   components, features, sketches, construction datums, and the design itself in the Browser,
//!   History/Timeline, and 3D viewport / modeling void).
//! - Lightweight **Find Objects by Attributes** window (`object.metadata.find`) with viewport
//!   selection and highlighting.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{MetadataEntry, MetadataTarget, MetadataValue, expr};

use crate::SolveApp;
use crate::ui_kit;

const VALUE_TYPES: &[&str] = &["string", "int", "float", "bool", "timestamp", "json"];
const VALUE_TYPE_LABELS: &[&str] = &["String", "Integer", "Float", "Boolean", "Timestamp", "JSON"];
const FIND_KINDS: &[&str] = &["all", "design", "component", "occurrence", "body", "feature", "sketch", "datum"];
const FIND_KIND_LABELS: &[&str] = &["All", "Design", "Component", "Occurrence", "Body", "Feature", "Sketch", "Construction Datum"];
const JSON_PREVIEW_CHARS: usize = 64;

/// Format the current UTC wall-clock time as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`) without extra deps.
fn current_utc_rfc3339() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    // Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Collect all existing non-empty categories across the design so the Category dropdown offers them.
fn existing_categories(app: &SolveApp) -> Vec<String> {
    let mut cats = BTreeSet::new();
    for map in app.session.doc.body_metadata.values() {
        for entry in map.entries() {
            if let Some(cat) = &entry.category
                && !cat.is_empty()
            {
                cats.insert(cat.clone());
            }
        }
    }
    for occ in &app.session.doc.occurrences {
        for entry in occ.metadata.entries() {
            if let Some(cat) = &entry.category
                && !cat.is_empty()
            {
                cats.insert(cat.clone());
            }
        }
    }
    for feat in &app.session.doc.features {
        for entry in feat.metadata.entries() {
            if let Some(cat) = &entry.category
                && !cat.is_empty()
            {
                cats.insert(cat.clone());
            }
        }
    }
    cats.into_iter().collect()
}

/// Persistent UI state for the dedicated Attributes window and Find window.
#[derive(Default)]
pub struct ObjectMetadataUi {
    /// Active target of the dedicated Attributes window (None when closed).
    pub target: Option<MetadataTarget>,
    /// Display title of the active target (e.g. body/feature/occurrence/design name).
    pub target_title: String,
    /// Inline filter text in the Attributes window toolbar.
    pub filter: String,
    /// Currently selected attribute key in the table (None = Add mode, Some = Edit mode).
    pub selected_key: Option<String>,
    /// Categories currently collapsed in the tree-table (`None` = `<No Category>`).
    pub collapsed_categories: BTreeSet<Option<String>>,
    /// Draft key in the editor form.
    pub key: String,
    /// Index into `VALUE_TYPES`.
    pub value_type_idx: usize,
    /// Draft value text (for string, int, float, timestamp, json).
    pub value_text: String,
    /// Draft boolean value (for `bool`).
    pub bool_value: bool,
    /// Optional unit for `float` values.
    pub unit: String,
    /// Optional category/namespace.
    pub category: String,
    /// Mark new/edited entry read-only.
    pub read_only: bool,
    /// Force overwrite when editing a read-only entry.
    pub force: bool,
    /// Inline validation or command refusal error.
    pub error: Option<String>,
    /// Keys whose JSON values are currently expanded.
    pub expanded_json: BTreeSet<String>,
    /// Whether the Find by Attributes window is open.
    pub find_open: bool,
    /// Find window filter: exact key.
    pub find_key: String,
    /// Find window filter: exact category.
    pub find_category: String,
    /// Find window filter: substring match.
    pub find_contains: String,
    /// Find window filter: index into `FIND_KINDS`.
    pub find_kind_idx: usize,
    /// Find window filter: include inherited component metadata on occurrences.
    pub find_effective: bool,
}

impl ObjectMetadataUi {
    pub fn open_target(&mut self, target: MetadataTarget, title: String) {
        if self.target.as_ref() != Some(&target) {
            self.clear_form();
            self.filter.clear();
            self.expanded_json.clear();
            self.collapsed_categories.clear();
        }
        self.target = Some(target);
        self.target_title = title;
    }

    pub fn close(&mut self) {
        self.target = None;
        self.selected_key = None;
        self.error = None;
    }

    pub fn open_find(&mut self) {
        self.find_open = true;
    }

    fn clear_form(&mut self) {
        self.selected_key = None;
        self.key.clear();
        self.value_type_idx = 0;
        self.value_text.clear();
        self.bool_value = false;
        self.unit.clear();
        self.category.clear();
        self.read_only = false;
        self.force = false;
        self.error = None;
    }

    fn load_entry(&mut self, entry: &MetadataEntry) {
        self.selected_key = Some(entry.key.clone());
        self.key = entry.key.clone();
        self.category = entry.category.clone().unwrap_or_default();
        self.read_only = entry.flags.read_only;
        self.force = entry.flags.read_only;
        self.unit.clear();
        self.bool_value = false;
        match &entry.value {
            MetadataValue::String { value } => {
                self.value_type_idx = 0;
                self.value_text = value.clone();
            }
            MetadataValue::Int { value } => {
                self.value_type_idx = 1;
                self.value_text = value.to_string();
            }
            MetadataValue::Float { value, unit } => {
                self.value_type_idx = 2;
                self.value_text = value.to_string();
                self.unit = unit.clone().unwrap_or_default();
            }
            MetadataValue::Bool { value } => {
                self.value_type_idx = 3;
                self.bool_value = *value;
                self.value_text = value.to_string();
            }
            MetadataValue::Timestamp { value } => {
                self.value_type_idx = 4;
                self.value_text = if value.is_empty() { current_utc_rfc3339() } else { value.clone() };
            }
            MetadataValue::Json { value } => {
                self.value_type_idx = 5;
                self.value_text = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
            }
        }
        self.error = None;
    }
}

fn value_display(v: &MetadataValue) -> String {
    match v {
        MetadataValue::String { value } => value.clone(),
        MetadataValue::Int { value } => value.to_string(),
        MetadataValue::Float { value, .. } => value.to_string(),
        MetadataValue::Bool { value } => value.to_string(),
        MetadataValue::Timestamp { value } => value.clone(),
        MetadataValue::Json { value } => {
            let s = serde_json::to_string(value).unwrap_or_default();
            if s.chars().count() <= JSON_PREVIEW_CHARS { s } else { format!("{}…", s.chars().take(JSON_PREVIEW_CHARS).collect::<String>()) }
        }
    }
}

fn value_unit(v: &MetadataValue) -> &str {
    match v {
        MetadataValue::Float { unit: Some(u), .. } => u.as_str(),
        _ => "",
    }
}

fn value_type_label(v: &MetadataValue) -> &'static str {
    match v {
        MetadataValue::String { .. } => "String",
        MetadataValue::Int { .. } => "Integer",
        MetadataValue::Float { .. } => "Float",
        MetadataValue::Bool { .. } => "Boolean",
        MetadataValue::Timestamp { .. } => "Timestamp",
        MetadataValue::Json { .. } => "JSON",
    }
}

fn target_kind_label(target: &MetadataTarget) -> &'static str {
    match target {
        MetadataTarget::Design => "Design",
        MetadataTarget::Component(_) => "Component",
        MetadataTarget::Occurrence(_) => "Occurrence",
        MetadataTarget::Body(_) => "Body",
        MetadataTarget::Feature(_) => "Feature",
    }
}

fn entry_matches_filter(entry: &MetadataEntry, filter_lower: &str) -> bool {
    if filter_lower.is_empty() {
        return true;
    }
    if entry.key.to_lowercase().contains(filter_lower) {
        return true;
    }
    if entry.category.as_deref().is_some_and(|c| c.to_lowercase().contains(filter_lower)) {
        return true;
    }
    value_display(&entry.value).to_lowercase().contains(filter_lower)
        || value_unit(&entry.value).to_lowercase().contains(filter_lower)
        || value_type_label(&entry.value).to_lowercase().contains(filter_lower)
}

fn read_target_entries(app: &SolveApp, target: &MetadataTarget, include_inherited: bool) -> Vec<(MetadataEntry, bool)> {
    match target {
        MetadataTarget::Occurrence(id) if include_inherited => {
            let Some(occ) = app.session.doc.occurrences.iter().find(|o| o.id == *id) else {
                return Vec::new();
            };
            let base = app.session.doc.object_metadata(&MetadataTarget::Component(occ.component)).unwrap_or_default();
            let merged = occ.metadata.merged_over(&base);
            merged.entries().map(|e| (e.clone(), !occ.metadata.contains_key(&e.key))).collect()
        }
        _ => app.session.doc.object_metadata(target).unwrap_or_default().entries().map(|e| (e.clone(), false)).collect(),
    }
}

fn target_params(target: &MetadataTarget) -> (&'static str, Value) {
    match target {
        MetadataTarget::Design => ("design", Value::Null),
        MetadataTarget::Component(id) => ("component", json!(id)),
        MetadataTarget::Occurrence(id) => ("occurrence", json!(id)),
        MetadataTarget::Body(name) => ("body", json!(name)),
        MetadataTarget::Feature(id) => ("feature", json!(id)),
    }
}

fn parse_draft_value(vt: &str, text: &str, bool_value: bool) -> Result<Value, String> {
    match vt {
        "string" | "timestamp" => Ok(Value::String(text.to_string())),
        "int" => text.trim().parse::<i64>().map(|i| json!(i)).map_err(|_| "Expected an integer".to_string()),
        "float" => text.trim().parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| json!(f)).ok_or_else(|| "Expected a finite number".to_string()),
        "bool" => Ok(Value::Bool(bool_value)),
        "json" => serde_json::from_str::<Value>(text).map_err(|e| format!("Invalid JSON: {e}")),
        _ => Ok(Value::String(text.to_string())),
    }
}

/// Open the dedicated Attributes window for a target object.
pub fn open_attributes(app: &mut SolveApp, target: MetadataTarget, title: String) {
    app.object_metadata.open_target(target, title);
}

/// Draw the dedicated Attributes window when open, styled like SolidCraft's Parameters window.
pub fn show_attributes_window(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(target) = app.object_metadata.target.clone() else {
        return;
    };

    let is_occurrence = matches!(target, MetadataTarget::Occurrence(_));
    let all_entries = read_target_entries(app, &target, is_occurrence);
    let filter_lower = app.object_metadata.filter.trim().to_lowercase();
    let categories = existing_categories(app);

    // Group matching entries by optional category (`None` sorts first as `<No Category>`).
    let mut grouped: BTreeMap<Option<String>, Vec<(MetadataEntry, bool)>> = BTreeMap::new();
    for (entry, inherited) in &all_entries {
        if entry_matches_filter(entry, &filter_lower) {
            grouped.entry(entry.category.clone()).or_default().push((entry.clone(), *inherited));
        }
    }

    let attr_word = tr!(app, "ui.object_metadata.attributes").to_string();
    let heading = if app.object_metadata.target_title.is_empty() {
        format!("{attr_word} — {}", target_kind_label(&target))
    } else {
        format!("{attr_word} — {} ({})", app.object_metadata.target_title, target_kind_label(&target))
    };

    let no_cat_label = tr!(app, "ui.object_metadata.no_category").to_string();
    let key_label = tr!(app, "ui.object_metadata.key").to_string();
    let key_hint = tr!(app, "ui.object_metadata.key_hint").to_string();
    let value_label = tr!(app, "ui.object_metadata.value").to_string();
    let unit_label = tr!(app, "ui.object_metadata.unit").to_string();
    let no_unit_label = tr!(app, "ui.object_metadata.no_unit").to_string();
    let type_label = tr!(app, "ui.object_metadata.type").to_string();
    let flags_label = tr!(app, "ui.object_metadata.flags").to_string();
    let cat_label = tr!(app, "ui.object_metadata.category").to_string();
    let cat_hint = tr!(app, "ui.object_metadata.category_hint").to_string();
    let pick_cat_tip = tr!(app, "ui.object_metadata.pick_category").to_string();
    let ro_label = tr!(app, "ui.object_metadata.read_only").to_string();
    let inherited_label = tr!(app, "ui.object_metadata.inherited").to_string();
    let empty_text = tr!(app, "ui.object_metadata.empty").to_string();
    let add_label = tr!(app, "ui.object_metadata.add_or_edit").to_string();
    let remove_label = tr!(app, "ui.object_metadata.remove").to_string();
    let apply_label = tr!(app, "ui.object_metadata.apply").to_string();
    let clear_label = tr!(app, "ui.object_metadata.clear").to_string();
    let now_label = tr!(app, "ui.object_metadata.now").to_string();
    let bool_true_label = tr!(app, "ui.object_metadata.bool_true").to_string();
    let contains_hint = tr!(app, "ui.object_metadata.contains_hint").to_string();

    // Build unit dropdown options from expression units (`expr::UNITS`), preserving any custom unit.
    let mut unit_values: Vec<String> = Vec::with_capacity(expr::UNITS.len() + 2);
    let mut unit_labels: Vec<String> = Vec::with_capacity(expr::UNITS.len() + 2);
    unit_values.push(String::new());
    unit_labels.push(no_unit_label);
    for (symbol, _, _) in expr::UNITS {
        if !unit_values.iter().any(|u| u == symbol) {
            unit_values.push((*symbol).to_string());
            unit_labels.push((*symbol).to_string());
        }
    }
    let current_unit = app.object_metadata.unit.trim().to_string();
    if !current_unit.is_empty() && !unit_values.iter().any(|u| u == &current_unit) {
        unit_values.push(current_unit.clone());
        unit_labels.push(current_unit);
    }
    let unit_label_refs: Vec<&str> = unit_labels.iter().map(String::as_str).collect();
    let mut unit_idx = unit_values.iter().position(|u| u == app.object_metadata.unit.trim()).unwrap_or(0);

    let mut pending_toggle_select: Option<MetadataEntry> = None;
    let mut pending_remove: Option<(String, bool)> = None;
    let mut pending_toggle_json: Option<String> = None;
    let mut pending_clear = false;
    let mut pending_apply = false;

    let columns = [
        ui_kit::Column::new(&key_label, 1.8).flex().min_content_width(130.0),
        ui_kit::Column::new(&value_label, 2.2).flex().min_content_width(140.0),
        ui_kit::Column::new(&unit_label, 0.7).min_content_width(64.0),
        ui_kit::Column::new(&type_label, 0.9).min_content_width(78.0),
        ui_kit::Column::new(&flags_label, 1.0).min_content_width(88.0),
        ui_kit::Column::new("", 0.0).icon_only().min_content_width(ui_kit::table_row_height()),
    ];

    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_object_attributes"), "settings", &heading)
        .cards(3.0)
        .fields()
        .actions("", "ui.close", None)
        .show(ctx, true, |ui| {
            // Top toolbar strip: right-aligned inline Filter box.
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.set_max_width(260.0);
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.filter, &contains_hint);
                });
            });
            ui.add_space(solidcraft_theme::Tokens::get().space_6);

            // Native SolidCraft table with collapsible category bands.
            ui_kit::table_custom(ui, "object_attributes", &columns, &empty_text, |ui, table| {
                table.headers(ui, |_, _| false);
                for (cat_key, cat_entries) in &grouped {
                    let mut open = !app.object_metadata.collapsed_categories.contains(cat_key);
                    let cat_name = cat_key.as_deref().unwrap_or(&no_cat_label);
                    let salt = format!("cat:{}", cat_key.as_deref().unwrap_or("__none__"));
                    table.group(ui, &salt, cat_name, cat_entries.len(), &mut open);
                    if open {
                        app.object_metadata.collapsed_categories.remove(cat_key);
                    } else {
                        app.object_metadata.collapsed_categories.insert(cat_key.clone());
                        continue;
                    }

                    for (entry, inherited) in cat_entries {
                        let is_selected = app.object_metadata.selected_key.as_deref() == Some(entry.key.as_str());
                        let is_json = matches!(entry.value, MetadataValue::Json { .. });
                        let mut cell_clicked = false;
                        let mut action_clicked = false;
                        let row_resp = table.row(ui, &entry.key, is_selected, |row| {
                            row.cell(|ui| {
                                let r = ui.add(egui::Label::new(&entry.key).sense(egui::Sense::click()));
                                if r.clicked() {
                                    cell_clicked = true;
                                }
                            });
                            row.cell(|ui| {
                                ui.horizontal(|ui| {
                                    if is_json {
                                        let expanded = app.object_metadata.expanded_json.contains(&entry.key);
                                        let toggle = if expanded { "▾" } else { "▸" };
                                        if ui_kit::button(ui, toggle, ui_kit::Button::Small).clicked() {
                                            pending_toggle_json = Some(entry.key.clone());
                                            action_clicked = true;
                                        }
                                    }
                                    let r = ui.add(egui::Label::new(value_display(&entry.value)).sense(egui::Sense::click()));
                                    if r.clicked() {
                                        cell_clicked = true;
                                    }
                                });
                            });
                            row.cell(|ui| {
                                let r = ui.add(egui::Label::new(value_unit(&entry.value)).sense(egui::Sense::click()));
                                if r.clicked() {
                                    cell_clicked = true;
                                }
                            });
                            row.cell(|ui| {
                                let r = ui.add(egui::Label::new(value_type_label(&entry.value)).sense(egui::Sense::click()));
                                if r.clicked() {
                                    cell_clicked = true;
                                }
                            });
                            row.cell(|ui| {
                                let mut flag_parts = Vec::new();
                                if entry.flags.read_only {
                                    flag_parts.push(ro_label.as_str());
                                }
                                if *inherited {
                                    flag_parts.push(inherited_label.as_str());
                                }
                                let r = ui.add(egui::Label::new(flag_parts.join(", ")).sense(egui::Sense::click()));
                                if r.clicked() {
                                    cell_clicked = true;
                                }
                            });
                            row.cell(|ui| {
                                if !*inherited && ui_kit::bin_button(ui, &remove_label).clicked() {
                                    pending_remove = Some((entry.key.clone(), entry.flags.read_only));
                                    action_clicked = true;
                                }
                            });
                        });
                        if !action_clicked && (cell_clicked || row_resp.clicked()) {
                            pending_toggle_select = Some(entry.clone());
                        }
                        if is_json
                            && app.object_metadata.expanded_json.contains(&entry.key)
                            && let MetadataValue::Json { value } = &entry.value
                        {
                            let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                            ui_kit::text(ui, &pretty, ui_kit::Text::Note(&format!("json_{}", entry.key)));
                        }
                    }
                }
            });

            ui.add_space(solidcraft_theme::Tokens::get().space_8);
            ui_kit::section(ui, "sc_attr_editor_section", &add_label, true, |ui| {
                // Category: free text + dropdown of existing categories.
                ui_kit::row(ui, &cat_label, |ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui_kit::compact_dropdown_menu(ui, "sc_attr_categories", &pick_cat_tip, |ui| {
                            if ui_kit::list_picker(ui, "attr_cat_none", &no_cat_label, app.object_metadata.category.is_empty()).clicked() {
                                app.object_metadata.category.clear();
                                ui.close();
                            }
                            for (i, cat) in categories.iter().enumerate() {
                                if ui_kit::list_picker(ui, &format!("attr_cat_{i}"), cat, app.object_metadata.category == *cat).clicked() {
                                    app.object_metadata.category = cat.clone();
                                    ui.close();
                                }
                            }
                        });
                        ui_kit::scrollable_text_field(ui, &mut app.object_metadata.category, &cat_hint);
                    });
                });

                ui_kit::row(ui, &key_label, |ui| {
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.key, &key_hint);
                });

                let prev_type_idx = app.object_metadata.value_type_idx;
                ui_kit::choice_row(ui, &type_label, "sc_attr_type", &mut app.object_metadata.value_type_idx, VALUE_TYPE_LABELS);
                let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
                // When switching to Timestamp with an empty value, seed with current UTC time as a format starter.
                if vt == "timestamp" && prev_type_idx != app.object_metadata.value_type_idx && app.object_metadata.value_text.trim().is_empty() {
                    app.object_metadata.value_text = current_utc_rfc3339();
                }

                if vt == "float" {
                    ui_kit::choice_row(ui, &unit_label, "sc_attr_unit", &mut unit_idx, &unit_label_refs);
                    if let Some(chosen) = unit_values.get(unit_idx) {
                        app.object_metadata.unit = chosen.clone();
                    }
                }

                match vt {
                    "bool" => {
                        ui_kit::row(ui, &value_label, |ui| {
                            ui_kit::checkbox(ui, &bool_true_label, &mut app.object_metadata.bool_value);
                        });
                    }
                    "timestamp" => {
                        ui_kit::row(ui, &value_label, |ui| {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui_kit::button(ui, &now_label, ui_kit::Button::Small).clicked() {
                                    app.object_metadata.value_text = current_utc_rfc3339();
                                }
                                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.value_text, "YYYY-MM-DDTHH:MM:SSZ");
                            });
                        });
                    }
                    "json" => {
                        ui_kit::multiline_text_field(ui, &value_label, egui::Id::unique("sc_attr_json_val"), &mut app.object_metadata.value_text);
                    }
                    _ => {
                        ui_kit::row(ui, &value_label, |ui| {
                            ui_kit::scrollable_text_field(ui, &mut app.object_metadata.value_text, "");
                        });
                    }
                }

                ui_kit::row(ui, "", |ui| {
                    ui_kit::checkbox(ui, &ro_label, &mut app.object_metadata.read_only);
                });
                if let Some(err) = &app.object_metadata.error {
                    ui_kit::text(ui, err, ui_kit::Text::Report("attr_error", true));
                }
                ui_kit::row(ui, "", |ui| {
                    ui.horizontal(|ui| {
                        if ui_kit::button(ui, &apply_label, ui_kit::Button::Small).clicked() {
                            pending_apply = true;
                        }
                        if app.object_metadata.selected_key.is_some() && ui_kit::button(ui, &clear_label, ui_kit::Button::Small).clicked() {
                            pending_clear = true;
                        }
                    });
                });
            });
        });

    if let Some(k) = pending_toggle_json
        && !app.object_metadata.expanded_json.remove(&k)
    {
        app.object_metadata.expanded_json.insert(k);
    }
    if let Some(entry) = pending_toggle_select {
        if app.object_metadata.selected_key.as_deref() == Some(entry.key.as_str()) {
            // Clicking the already-selected row deselects it and returns to Add mode.
            app.object_metadata.clear_form();
        } else {
            app.object_metadata.load_entry(&entry);
        }
    }
    if pending_clear {
        app.object_metadata.clear_form();
    }
    if let Some((key, force)) = pending_remove {
        let (target_type, target_val) = target_params(&target);
        let params = json!({
            "target_type": target_type,
            "target": target_val,
            "key": key,
            "force": force,
        });
        match app.run("object.metadata.remove", params) {
            Ok(_) => {
                if app.object_metadata.selected_key.as_deref() == Some(key.as_str()) {
                    app.object_metadata.clear_form();
                }
            }
            Err(err) => app.object_metadata.error = Some(err),
        }
    }
    if pending_apply {
        let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
        match parse_draft_value(vt, &app.object_metadata.value_text, app.object_metadata.bool_value) {
            Ok(parsed_val) => {
                let (target_type, target_val) = target_params(&target);
                let key_trimmed = app.object_metadata.key.trim().to_string();
                let mut params = json!({
                    "target_type": target_type,
                    "target": target_val,
                    "key": key_trimmed,
                    "value_type": vt,
                    "value": parsed_val,
                    "read_only": app.object_metadata.read_only,
                    "force": app.object_metadata.force,
                });
                if let Some(obj) = params.as_object_mut() {
                    let unit = app.object_metadata.unit.trim();
                    if vt == "float" && !unit.is_empty() {
                        obj.insert("unit".into(), Value::String(unit.to_string()));
                    }
                    let cat = app.object_metadata.category.trim();
                    if !cat.is_empty() {
                        obj.insert("category".into(), Value::String(cat.to_string()));
                    }
                }
                match app.run("object.metadata.set", params) {
                    Ok(_) => {
                        app.object_metadata.selected_key = Some(key_trimmed);
                        app.object_metadata.force = app.object_metadata.read_only;
                        app.object_metadata.error = None;
                    }
                    Err(err) => app.object_metadata.error = Some(err),
                }
            }
            Err(err) => {
                app.object_metadata.error = Some(err);
            }
        }
    }
    if closed || action == ui_kit::Action::Cancel {
        app.object_metadata.close();
    }
}

fn sel_for_match(app: &SolveApp, target_type: &str, target: &Value) -> Vec<Sel> {
    match target_type {
        "body" => target.as_str().map(|name| Sel::Body { name: name.to_string() }).into_iter().collect(),
        "occurrence" => target.as_u64().map(|id| Sel::Occurrence { path: app.session.doc.first_path(id) }).into_iter().collect(),
        "component" => target
            .as_u64()
            .map(|comp_id| {
                app.session
                    .doc
                    .body_components
                    .iter()
                    .filter(|(_, owner)| **owner == comp_id)
                    .map(|(name, _)| Sel::Body { name: name.clone() })
                    .collect()
            })
            .unwrap_or_default(),
        "feature" => target.as_u64().map(|id| Sel::Feature { id }).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn context_target_for_match(app: &SolveApp, target_type: &str, target: &Value) -> Option<crate::context_menu::Target> {
    use crate::context_menu::Target;
    match target_type {
        "body" => target.as_str().map(|name| Target::Body { name: name.to_string() }),
        "occurrence" => target.as_u64().map(|id| Target::Occurrence { path: app.session.doc.first_path(id) }),
        "component" => target.as_u64().map(|id| Target::Component { id }),
        "design" => Some(Target::Component { id: 0 }),
        "feature" => target.as_u64().map(|id| match app.session.doc.feature(id).map(|f| &f.kind) {
            Some(solidcraft_engine::doc::FeatureKind::Sketch { .. }) => Target::Sketch { id },
            Some(
                solidcraft_engine::doc::FeatureKind::ConstructionPlane { .. }
                | solidcraft_engine::doc::FeatureKind::ConstructionAxis { .. }
                | solidcraft_engine::doc::FeatureKind::ConstructionPoint { .. },
            ) => Target::Plane { id },
            _ => Target::Feature { id },
        }),
        _ => None,
    }
}

fn apply_hover_for_match(app: &mut SolveApp, target_type: &str, target: &Value) {
    match target_type {
        "body" => {
            if let Some(name) = target.as_str() {
                app.viewport.hover_bodies = vec![name.to_string()];
            }
        }
        "occurrence" => {
            if let Some(id) = target.as_u64() {
                let path = app.session.doc.first_path(id);
                if let Ok(bodies) = app.session.occurrence_bodies(&path, true) {
                    app.viewport.hover_bodies = bodies;
                }
            }
        }
        "component" => {
            if let Some(comp_id) = target.as_u64() {
                let bodies: Vec<String> =
                    app.session.doc.body_components.iter().filter(|(_, owner)| **owner == comp_id).map(|(name, _)| name.clone()).collect();
                if !bodies.is_empty() {
                    app.viewport.hover_bodies = bodies;
                }
            }
        }
        "feature" => {
            if let Some(id) = target.as_u64() {
                app.viewport.hover_feature = Some(id);
                if let Some(f) = app.session.doc.feature(id)
                    && matches!(f.kind, solidcraft_engine::doc::FeatureKind::ConstructionPlane { .. })
                {
                    app.viewport.hover_plane = Some(f.name.clone());
                }
            }
        }
        _ => {}
    }
}

/// Draw the Find by Attributes window when open, allowing filtering, viewport hover/selection,
/// and the same right-click context menu as the Browser and 3D viewport.
pub fn show_find_window(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.object_metadata.find_open {
        return;
    }
    let title = tr!(app, "ui.object_metadata.find_title").to_string();
    let key_label = tr!(app, "ui.object_metadata.key").to_string();
    let cat_label = tr!(app, "ui.object_metadata.category").to_string();
    let contains_label = tr!(app, "ui.object_metadata.contains").to_string();
    let contains_hint = tr!(app, "ui.object_metadata.contains_hint").to_string();
    let kind_label = tr!(app, "ui.object_metadata.target_kind").to_string();
    let inherited_label = tr!(app, "ui.object_metadata.include_inherited").to_string();
    let empty_text = tr!(app, "ui.object_metadata.find_empty").to_string();
    let select_all_label = tr!(app, "ui.object_metadata.select_all").to_string();

    let mut query = serde_json::Map::new();
    let k = app.object_metadata.find_key.trim();
    if !k.is_empty() {
        query.insert("key".into(), Value::String(k.to_string()));
    }
    let c = app.object_metadata.find_category.trim();
    if !c.is_empty() {
        query.insert("category".into(), Value::String(c.to_string()));
    }
    let sub = app.object_metadata.find_contains.trim();
    if !sub.is_empty() {
        query.insert("value_contains".into(), Value::String(sub.to_string()));
    }
    let kind_opt = FIND_KINDS.get(app.object_metadata.find_kind_idx).copied().unwrap_or("all");
    if kind_opt != "all" {
        query.insert("target_types".into(), json!([kind_opt]));
    }
    if app.object_metadata.find_effective {
        query.insert("effective".into(), Value::Bool(true));
    }

    let reply = app.session.execute("object.metadata.find", &Value::Object(query)).ok();
    let matches: Vec<Value> = reply.as_ref().and_then(|v| v.get("matches")).and_then(Value::as_array).cloned().unwrap_or_default();

    let mut select_items: Option<Vec<Sel>> = None;
    let mut hovered_match: Option<(String, Value)> = None;
    let mut pending_menu: Option<(ui_kit::Item, egui::Pos2)> = None;

    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_find_object_metadata"), "search", &title)
        .cards(2.5)
        .fields()
        .actions("", "ui.close", None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, &contains_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_contains, &contains_hint);
            });
            ui_kit::row(ui, &key_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_key, "");
            });
            ui_kit::row(ui, &cat_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_category, "");
            });
            ui_kit::choice_row(ui, &kind_label, "sc_meta_find_kind", &mut app.object_metadata.find_kind_idx, FIND_KIND_LABELS);
            ui_kit::row(ui, "", |ui| {
                ui_kit::checkbox(ui, &inherited_label, &mut app.object_metadata.find_effective);
            });

            if matches.is_empty() {
                ui_kit::text(ui, &empty_text, ui_kit::Text::Note("meta_find_empty"));
            } else {
                ui_kit::row(ui, "", |ui| {
                    if ui_kit::button(ui, format!("{select_all_label} ({})", matches.len()), ui_kit::Button::Small).clicked() {
                        let sels: Vec<Sel> = matches
                            .iter()
                            .flat_map(|m| {
                                let Some(tt) = m.get("target_type").and_then(Value::as_str) else {
                                    return Vec::new();
                                };
                                let Some(tv) = m.get("target") else {
                                    return Vec::new();
                                };
                                sel_for_match(app, tt, tv)
                            })
                            .collect();
                        if !sels.is_empty() {
                            select_items = Some(sels);
                        }
                    }
                });
                egui::ScrollArea::vertical().id_salt("sc_meta_find_results").max_height(ui_kit::row_height() * 10.0).show(ui, |ui| {
                    for m in &matches {
                        let tt = m.get("target_type").and_then(Value::as_str).unwrap_or("");
                        let name = m.get("name").and_then(Value::as_str).unwrap_or("");
                        let entry_key = m.pointer("/entry/key").and_then(Value::as_str).unwrap_or("");
                        let val_preview = m.pointer("/entry/value/value").map(|v| v.to_string()).unwrap_or_default();
                        let row_label = format!("{tt}: {name}");
                        let detail = format!("{entry_key} = {val_preview}");
                        ui_kit::row(ui, &row_label, |ui| {
                            let resp = ui_kit::button(ui, &detail, ui_kit::Button::Small);
                            if resp.hovered()
                                && let Some(tv) = m.get("target")
                            {
                                hovered_match = Some((tt.to_string(), tv.clone()));
                            }
                            if resp.clicked()
                                && let Some(tv) = m.get("target")
                            {
                                let sels = sel_for_match(app, tt, tv);
                                if !sels.is_empty() {
                                    select_items = Some(sels);
                                }
                            }
                            if ui_kit::Menu::context_active(&resp)
                                && let Some(tv) = m.get("target")
                                && let Some(ctx_target) = context_target_for_match(app, tt, tv)
                            {
                                let menu = crate::context_menu::items(app, &ctx_target);
                                if let Some(picked) = ui_kit::Menu::context_items(&resp, &menu) {
                                    pending_menu = Some((picked, resp.rect.left_top()));
                                }
                            }
                        });
                    }
                });
            }
        });

    if let Some((tt, tv)) = hovered_match {
        apply_hover_for_match(app, &tt, &tv);
    }
    if let Some(sels) = select_items {
        app.session.selection = sels;
    }
    if let Some((picked, at)) = pending_menu {
        crate::context_menu::run_item(app, &picked, at);
    }
    if closed || action == ui_kit::Action::Cancel {
        app.object_metadata.find_open = false;
    }
}
