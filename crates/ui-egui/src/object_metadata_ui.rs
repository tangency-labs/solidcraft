//! Phase 3 Object Attributes UI (#23211):
//! - Dedicated **Attributes** window opened from the right-click context menu on any supported
//!   object (bodies, occurrences, components, features, sketches, construction datums, and the
//!   design itself in the Browser, History/Timeline, and 3D viewport / modeling void).
//! - Displays attributes in a category-grouped table (`<No Category>` + collapsible category
//!   groups with Key, Value, Units, Data Type, and Flags columns), plus an editor form below
//!   dispatching `object.metadata.set` / `object.metadata.remove` (one undo step per edit).
//! - Lightweight **Find Objects by Attributes** window (`object.metadata.find`) with viewport
//!   selection and highlighting.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{MetadataEntry, MetadataTarget, MetadataValue};

use crate::SolveApp;
use crate::ui_kit;

const VALUE_TYPES: &[&str] = &["string", "int", "float", "bool", "timestamp", "json"];
const VALUE_TYPE_LABELS: &[&str] = &["String", "Integer", "Float", "Boolean", "Timestamp", "JSON"];
const FIND_KINDS: &[&str] = &["all", "body", "occurrence", "component", "feature", "design"];
const JSON_PREVIEW_CHARS: usize = 48;

/// Persistent UI state for the dedicated Attributes window and Find window.
#[derive(Default)]
pub struct ObjectMetadataUi {
    /// Active target of the dedicated Attributes window (None when closed).
    pub target: Option<MetadataTarget>,
    /// Display title of the active target (e.g. body/feature/occurrence/design name).
    pub target_title: String,
    /// Currently selected attribute key in the table.
    pub selected_key: Option<String>,
    /// Categories currently collapsed in the tree-table (`None` = `<No Category>`).
    pub collapsed_categories: BTreeSet<Option<String>>,
    /// Draft key in the editor form.
    pub key: String,
    /// Index into `VALUE_TYPES`.
    pub value_type_idx: usize,
    /// Draft value text (parsed according to `VALUE_TYPES[value_type_idx]`).
    pub value_text: String,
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
            self.selected_key = None;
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
                self.value_text = value.to_string();
            }
            MetadataValue::Timestamp { value } => {
                self.value_type_idx = 4;
                self.value_text = value.clone();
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

fn parse_draft_value(vt: &str, text: &str) -> Result<Value, String> {
    match vt {
        "string" | "timestamp" => Ok(Value::String(text.to_string())),
        "int" => text.trim().parse::<i64>().map(|i| json!(i)).map_err(|_| "Expected an integer".to_string()),
        "float" => text.trim().parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| json!(f)).ok_or_else(|| "Expected a finite number".to_string()),
        "bool" => match text.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => Ok(Value::Bool(true)),
            "false" | "0" | "no" => Ok(Value::Bool(false)),
            _ => Err("Expected true or false".to_string()),
        },
        "json" => serde_json::from_str::<Value>(text).map_err(|e| format!("Invalid JSON: {e}")),
        _ => Ok(Value::String(text.to_string())),
    }
}

/// Open the dedicated Attributes window for a target object.
pub fn open_attributes(app: &mut SolveApp, target: MetadataTarget, title: String) {
    app.object_metadata.open_target(target, title);
}

/// Draw the dedicated Attributes window when open.
pub fn show_attributes_window(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(target) = app.object_metadata.target.clone() else {
        return;
    };

    let is_occurrence = matches!(target, MetadataTarget::Occurrence(_));
    let entries = read_target_entries(app, &target, is_occurrence);

    // Group entries by optional category (`None` sorts first as `<No Category>`).
    let mut grouped: BTreeMap<Option<String>, Vec<(MetadataEntry, bool)>> = BTreeMap::new();
    for (entry, inherited) in &entries {
        grouped.entry(entry.category.clone()).or_default().push((entry.clone(), *inherited));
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
    let unit_hint = tr!(app, "ui.object_metadata.unit_hint").to_string();
    let type_label = tr!(app, "ui.object_metadata.type").to_string();
    let flags_label = tr!(app, "ui.object_metadata.flags").to_string();
    let cat_label = tr!(app, "ui.object_metadata.category").to_string();
    let cat_hint = tr!(app, "ui.object_metadata.category_hint").to_string();
    let ro_label = tr!(app, "ui.object_metadata.read_only").to_string();
    let inherited_label = tr!(app, "ui.object_metadata.inherited").to_string();
    let empty_text = tr!(app, "ui.object_metadata.empty").to_string();
    let new_label = tr!(app, "ui.object_metadata.clear").to_string();
    let remove_label = tr!(app, "ui.object_metadata.remove").to_string();
    let find_label = tr!(app, "ui.object_metadata.find_button").to_string();
    let apply_label = tr!(app, "ui.object_metadata.apply").to_string();

    let selected_removable: Option<(String, bool)> =
        app.object_metadata.selected_key.as_ref().and_then(|sel_key| {
            entries.iter().find(|(e, inherited)| e.key == *sel_key && !*inherited).map(|(e, _)| (e.key.clone(), e.flags.read_only))
        });

    let mut pending_select: Option<MetadataEntry> = None;
    let mut pending_toggle_cat: Option<Option<String>> = None;
    let mut pending_toggle_json: Option<String> = None;
    let mut pending_new = false;
    let mut pending_remove = false;
    let mut pending_apply = false;
    let mut open_find = false;

    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_object_attributes"), "settings", &heading).actions("", "ui.close", None).show(ctx, true, |ui| {
            ui.set_min_width(540.0);

            // Category-grouped attribute table.
            if entries.is_empty() {
                ui_kit::text(ui, &empty_text, ui_kit::Text::Note("attr_empty"));
            } else {
                egui::ScrollArea::vertical().id_salt("sc_attr_table_scroll").max_height(ui_kit::row_height() * 10.0).show(ui, |ui| {
                    egui::Grid::new("sc_attr_table_grid").num_columns(5).striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                        ui.strong(&key_label);
                        ui.strong(&value_label);
                        ui.strong(&unit_label);
                        ui.strong(&type_label);
                        ui.strong(&flags_label);
                        ui.end_row();

                        for (cat_key, cat_entries) in &grouped {
                            let collapsed = app.object_metadata.collapsed_categories.contains(cat_key);
                            let arrow = if collapsed { "▸" } else { "▾" };
                            let cat_name = cat_key.as_deref().unwrap_or(&no_cat_label);
                            let header = format!("{arrow} {cat_name} ({})", cat_entries.len());
                            if ui.selectable_label(false, egui::RichText::new(header).strong()).clicked() {
                                pending_toggle_cat = Some(cat_key.clone());
                            }
                            ui.label("");
                            ui.label("");
                            ui.label("");
                            ui.label("");
                            ui.end_row();

                            if collapsed {
                                continue;
                            }

                            for (entry, inherited) in cat_entries {
                                let is_selected = app.object_metadata.selected_key.as_deref() == Some(entry.key.as_str());
                                let is_json = matches!(entry.value, MetadataValue::Json { .. });
                                let key_cell = format!("    {}", entry.key);
                                if ui.selectable_label(is_selected, key_cell).clicked() {
                                    pending_select = Some(entry.clone());
                                }

                                ui.horizontal(|ui| {
                                    if is_json {
                                        let expanded = app.object_metadata.expanded_json.contains(&entry.key);
                                        let toggle = if expanded { "▾" } else { "▸" };
                                        if ui_kit::button(ui, toggle, ui_kit::Button::Small).clicked() {
                                            pending_toggle_json = Some(entry.key.clone());
                                        }
                                    }
                                    ui_kit::text(ui, &value_display(&entry.value), ui_kit::Text::Cell);
                                });

                                ui_kit::text(ui, value_unit(&entry.value), ui_kit::Text::Cell);
                                ui_kit::text(ui, value_type_label(&entry.value), ui_kit::Text::Cell);

                                let mut flag_parts = Vec::new();
                                if entry.flags.read_only {
                                    flag_parts.push(ro_label.as_str());
                                }
                                if *inherited {
                                    flag_parts.push(inherited_label.as_str());
                                }
                                ui_kit::text(ui, &flag_parts.join(", "), ui_kit::Text::Cell);
                                ui.end_row();

                                if is_json
                                    && app.object_metadata.expanded_json.contains(&entry.key)
                                    && let MetadataValue::Json { value } = &entry.value
                                {
                                    let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                                    ui.label("");
                                    ui_kit::text(ui, &pretty, ui_kit::Text::Note(&format!("json_{}", entry.key)));
                                    ui.label("");
                                    ui.label("");
                                    ui.label("");
                                    ui.end_row();
                                }
                            }
                        }
                    });
                });
            }

            ui.separator();

            // Action bar under the table: New, Delete, Find…
            ui.horizontal(|ui| {
                if ui_kit::button(ui, &new_label, ui_kit::Button::Small).clicked() {
                    pending_new = true;
                }
                if ui.add_enabled(selected_removable.is_some(), egui::Button::new(&remove_label)).clicked() {
                    pending_remove = true;
                }
                if ui_kit::button(ui, &find_label, ui_kit::Button::Small).clicked() {
                    open_find = true;
                }
            });

            ui.separator();

            // Attribute editor form.
            ui_kit::row(ui, &cat_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.category, &cat_hint);
            });
            ui_kit::row(ui, &key_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.key, &key_hint);
            });
            ui_kit::choice_row(ui, &type_label, "sc_attr_type", &mut app.object_metadata.value_type_idx, VALUE_TYPE_LABELS);
            let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
            if vt == "float" {
                ui_kit::row(ui, &unit_label, |ui| {
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.unit, &unit_hint);
                });
            }
            if vt == "json" {
                ui_kit::multiline_text_field(ui, &value_label, egui::Id::unique("sc_attr_json_val"), &mut app.object_metadata.value_text);
            } else {
                ui_kit::row(ui, &value_label, |ui| {
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.value_text, "");
                });
            }
            ui_kit::row(ui, "", |ui| {
                ui_kit::checkbox(ui, &ro_label, &mut app.object_metadata.read_only);
            });
            if let Some(err) = &app.object_metadata.error {
                ui_kit::text(ui, err, ui_kit::Text::Report("attr_error", true));
            }
            ui_kit::row(ui, "", |ui| {
                if ui_kit::button(ui, &apply_label, ui_kit::Button::Small).clicked() {
                    pending_apply = true;
                }
            });
        });

    if let Some(cat) = pending_toggle_cat
        && !app.object_metadata.collapsed_categories.remove(&cat)
    {
        app.object_metadata.collapsed_categories.insert(cat);
    }
    if let Some(k) = pending_toggle_json
        && !app.object_metadata.expanded_json.remove(&k)
    {
        app.object_metadata.expanded_json.insert(k);
    }
    if let Some(entry) = pending_select {
        app.object_metadata.load_entry(&entry);
    }
    if pending_new {
        app.object_metadata.clear_form();
    }
    if open_find {
        app.object_metadata.open_find();
    }
    if pending_remove && let Some((key, force)) = selected_removable {
        let (target_type, target_val) = target_params(&target);
        let params = json!({
            "target_type": target_type,
            "target": target_val,
            "key": key,
            "force": force,
        });
        match app.run("object.metadata.remove", params) {
            Ok(_) => app.object_metadata.clear_form(),
            Err(err) => app.object_metadata.error = Some(err),
        }
    }
    if pending_apply {
        let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
        match parse_draft_value(vt, &app.object_metadata.value_text) {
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

fn sel_for_match(app: &SolveApp, target_type: &str, target: &Value) -> Option<Sel> {
    match target_type {
        "body" => target.as_str().map(|name| Sel::Body { name: name.to_string() }),
        "occurrence" => target.as_u64().map(|id| Sel::Occurrence { path: app.session.doc.first_path(id) }),
        "feature" => target.as_u64().map(|id| Sel::Feature { id }),
        _ => None,
    }
}

/// Draw the Find by Attributes window when open, allowing filtering and viewport selection.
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

    let (closed, action) =
        ui_kit::Window::new(egui::Id::unique("sc_find_object_metadata"), "search", &title).actions("", "ui.close", None).show(ctx, true, |ui| {
            ui_kit::row(ui, &contains_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_contains, &contains_hint);
            });
            ui_kit::row(ui, &key_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_key, "");
            });
            ui_kit::row(ui, &cat_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.find_category, "");
            });
            ui_kit::choice_row(ui, &kind_label, "sc_meta_find_kind", &mut app.object_metadata.find_kind_idx, FIND_KINDS);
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
                            .filter_map(|m| {
                                let tt = m.get("target_type").and_then(Value::as_str)?;
                                let tv = m.get("target")?;
                                sel_for_match(app, tt, tv)
                            })
                            .collect();
                        if !sels.is_empty() {
                            select_items = Some(sels);
                        }
                    }
                });
                egui::ScrollArea::vertical().id_salt("sc_meta_find_results").max_height(ui_kit::row_height() * 8.0).show(ui, |ui| {
                    for m in &matches {
                        let tt = m.get("target_type").and_then(Value::as_str).unwrap_or("");
                        let name = m.get("name").and_then(Value::as_str).unwrap_or("");
                        let entry_key = m.pointer("/entry/key").and_then(Value::as_str).unwrap_or("");
                        let val_preview = m.pointer("/entry/value/value").map(|v| v.to_string()).unwrap_or_default();
                        let row_label = format!("{tt}: {name}");
                        let detail = format!("{entry_key} = {val_preview}");
                        ui_kit::row(ui, &row_label, |ui| {
                            if ui_kit::button(ui, &detail, ui_kit::Button::Small).clicked()
                                && let Some(tv) = m.get("target")
                                && let Some(sel) = sel_for_match(app, tt, tv)
                            {
                                select_items = Some(vec![sel]);
                            }
                        });
                    }
                });
            }
        });

    if let Some(sels) = select_items {
        app.session.selection = sels;
    }
    if closed || action == ui_kit::Action::Cancel {
        app.object_metadata.find_open = false;
    }
}
