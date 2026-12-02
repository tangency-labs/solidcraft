//! Phase 3 Object Metadata UI (#23211):
//! - Embedded Metadata section inside Object Properties (`design_properties::show_object`) and
//!   Design Properties (`design_properties::show`), showing own + inherited entries, expandable
//!   JSON previews, and interactive add / edit / remove dispatched via `object.metadata.set` and
//!   `object.metadata.remove` (one undo step per edit).
//! - Lightweight Find by Metadata window (`object.metadata.find`) with viewport selection and
//!   highlighting of matching bodies, occurrences, and features.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{MetadataEntry, MetadataTarget, MetadataValue};

use crate::SolveApp;
use crate::ui_kit;

const VALUE_TYPES: &[&str] = &["string", "int", "float", "bool", "timestamp", "json"];
const FIND_KINDS: &[&str] = &["all", "body", "occurrence", "component", "feature", "design"];
const JSON_PREVIEW_CHARS: usize = 64;

/// Persistent UI state for the Object Metadata editor and Find by Metadata window.
#[derive(Default)]
pub struct ObjectMetadataUi {
    /// Draft key in the Add/Edit form.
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
    /// Whether the Find by Metadata window is open.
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
    pub fn open_find(&mut self) {
        self.find_open = true;
    }

    fn clear_form(&mut self) {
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

fn format_value_summary(v: &MetadataValue) -> String {
    match v {
        MetadataValue::String { value } => value.clone(),
        MetadataValue::Int { value } => value.to_string(),
        MetadataValue::Float { value, unit } => match unit {
            Some(u) => format!("{value} {u}"),
            None => value.to_string(),
        },
        MetadataValue::Bool { value } => value.to_string(),
        MetadataValue::Timestamp { value } => value.clone(),
        MetadataValue::Json { value } => {
            let s = serde_json::to_string(value).unwrap_or_default();
            if s.chars().count() <= JSON_PREVIEW_CHARS { s } else { format!("{}…", s.chars().take(JSON_PREVIEW_CHARS).collect::<String>()) }
        }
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

/// Draw the collapsible Metadata section inside Object Properties or Design Properties.
pub fn show_section(app: &mut SolveApp, ui: &mut egui::Ui, target: &MetadataTarget) {
    let is_occurrence = matches!(target, MetadataTarget::Occurrence(_));
    let entries = read_target_entries(app, target, is_occurrence);
    let heading = format!("{} ({})", tr!(app, "ui.object_metadata.section"), entries.len());

    let mut pending_remove: Option<(String, bool)> = None;
    let mut pending_edit: Option<MetadataEntry> = None;
    let mut pending_save = false;
    let mut open_find = false;

    let inherited_tag = tr!(app, "ui.object_metadata.inherited").to_string();
    let ro_tag = tr!(app, "ui.object_metadata.read_only").to_string();
    let edit_label = tr!(app, "ui.object_metadata.edit").to_string();
    let remove_label = tr!(app, "ui.object_metadata.remove").to_string();
    let empty_text = tr!(app, "ui.object_metadata.empty").to_string();
    let add_heading = tr!(app, "ui.object_metadata.add_or_edit").to_string();
    let key_label = tr!(app, "ui.object_metadata.key").to_string();
    let key_hint = tr!(app, "ui.object_metadata.key_hint").to_string();
    let type_label = tr!(app, "ui.object_metadata.type").to_string();
    let value_label = tr!(app, "ui.object_metadata.value").to_string();
    let unit_label = tr!(app, "ui.object_metadata.unit").to_string();
    let unit_hint = tr!(app, "ui.object_metadata.unit_hint").to_string();
    let cat_label = tr!(app, "ui.object_metadata.category").to_string();
    let cat_hint = tr!(app, "ui.object_metadata.category_hint").to_string();
    let save_label = tr!(app, "ui.object_metadata.save").to_string();
    let clear_label = tr!(app, "ui.object_metadata.clear").to_string();
    let find_label = tr!(app, "ui.object_metadata.find_button").to_string();

    ui_kit::section(ui, "sc_object_metadata_section", &heading, !entries.is_empty(), |ui| {
        if entries.is_empty() {
            ui_kit::text(ui, &empty_text, ui_kit::Text::Note("meta_empty"));
        } else {
            egui::ScrollArea::vertical().id_salt("sc_object_metadata_list").max_height(ui_kit::row_height() * 6.0).show(ui, |ui| {
                for (entry, inherited) in &entries {
                    let mut label = entry.key.clone();
                    if let Some(cat) = &entry.category {
                        label.push_str(&format!(" [{cat}]"));
                    }
                    if *inherited {
                        label.push_str(&format!(" ({inherited_tag})"));
                    }
                    if entry.flags.read_only {
                        label.push_str(&format!(" ({ro_tag})"));
                    }
                    let summary = format_value_summary(&entry.value);
                    let is_json = matches!(entry.value, MetadataValue::Json { .. });
                    ui_kit::row(ui, &label, |ui| {
                        ui.horizontal(|ui| {
                            if is_json {
                                let expanded = app.object_metadata.expanded_json.contains(&entry.key);
                                let toggle = if expanded { "▾" } else { "▸" };
                                if ui_kit::button(ui, toggle, ui_kit::Button::Small).clicked() {
                                    if expanded {
                                        app.object_metadata.expanded_json.remove(&entry.key);
                                    } else {
                                        app.object_metadata.expanded_json.insert(entry.key.clone());
                                    }
                                }
                            }
                            ui_kit::text(ui, &summary, ui_kit::Text::Cell);
                            if ui_kit::button(ui, &edit_label, ui_kit::Button::Small).clicked() {
                                pending_edit = Some(entry.clone());
                            }
                            if !*inherited && ui_kit::button(ui, &remove_label, ui_kit::Button::Small).clicked() {
                                pending_remove = Some((entry.key.clone(), entry.flags.read_only));
                            }
                        });
                    });
                    if is_json
                        && app.object_metadata.expanded_json.contains(&entry.key)
                        && let MetadataValue::Json { value } = &entry.value
                    {
                        let pretty = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
                        ui_kit::text(ui, &pretty, ui_kit::Text::Note(&format!("json_{}", entry.key)));
                    }
                }
            });
        }

        ui_kit::section(ui, "sc_object_metadata_editor", &add_heading, false, |ui| {
            ui_kit::row(ui, &key_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.key, &key_hint);
            });
            ui_kit::choice_row(ui, &type_label, "sc_meta_type", &mut app.object_metadata.value_type_idx, VALUE_TYPES);
            let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
            if vt == "json" {
                ui_kit::multiline_text_field(ui, &value_label, egui::Id::unique("sc_meta_json_val"), &mut app.object_metadata.value_text);
            } else {
                ui_kit::row(ui, &value_label, |ui| {
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.value_text, "");
                });
            }
            if vt == "float" {
                ui_kit::row(ui, &unit_label, |ui| {
                    ui_kit::scrollable_text_field(ui, &mut app.object_metadata.unit, &unit_hint);
                });
            }
            ui_kit::row(ui, &cat_label, |ui| {
                ui_kit::scrollable_text_field(ui, &mut app.object_metadata.category, &cat_hint);
            });
            ui_kit::row(ui, "", |ui| {
                ui_kit::checkbox(ui, &ro_tag, &mut app.object_metadata.read_only);
            });
            if let Some(err) = &app.object_metadata.error {
                ui_kit::text(ui, err, ui_kit::Text::Report("meta_error", true));
            }
            ui_kit::row(ui, "", |ui| {
                ui.horizontal(|ui| {
                    if ui_kit::button(ui, &save_label, ui_kit::Button::Small).clicked() {
                        pending_save = true;
                    }
                    if ui_kit::button(ui, &clear_label, ui_kit::Button::Small).clicked() {
                        app.object_metadata.clear_form();
                    }
                });
            });
        });

        ui_kit::row(ui, "", |ui| {
            if ui_kit::button(ui, &find_label, ui_kit::Button::Small).clicked() {
                open_find = true;
            }
        });
    });

    if open_find {
        app.object_metadata.open_find();
    }
    if let Some(entry) = pending_edit {
        app.object_metadata.load_entry(&entry);
    }
    if let Some((key, force)) = pending_remove {
        let (target_type, target_val) = target_params(target);
        let params = json!({
            "target_type": target_type,
            "target": target_val,
            "key": key,
            "force": force,
        });
        if let Err(err) = app.run("object.metadata.remove", params) {
            app.object_metadata.error = Some(err);
        } else {
            app.object_metadata.error = None;
        }
    }
    if pending_save {
        let vt = VALUE_TYPES.get(app.object_metadata.value_type_idx).copied().unwrap_or("string");
        match parse_draft_value(vt, &app.object_metadata.value_text) {
            Ok(parsed_val) => {
                let (target_type, target_val) = target_params(target);
                let mut params = json!({
                    "target_type": target_type,
                    "target": target_val,
                    "key": app.object_metadata.key.trim(),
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
                    Ok(_) => app.object_metadata.clear_form(),
                    Err(err) => app.object_metadata.error = Some(err),
                }
            }
            Err(err) => {
                app.object_metadata.error = Some(err);
            }
        }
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

/// Draw the Find by Metadata window when open, allowing filtering and viewport selection.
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

    // Build query parameters from current filter inputs.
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
