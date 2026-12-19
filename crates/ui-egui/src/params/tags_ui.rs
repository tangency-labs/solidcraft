//! Global Parameter Tags UI: multi-tag filter dropdown (AND/OR), active filter strip,
//! inspector tag chip editor with autocomplete, document-wide Tag Manager modal, and bulk tag
//! assignment for multi-selected parameters.

use serde_json::{Value, json};
use solidcraft_theme::Tokens;

use super::super::*;

/// Compact `Tags ▾` filter dropdown in the header bar (shown when the document has tags or an
/// active tag filter).
pub(in crate::params_dialog) fn filter_dropdown(ui: &mut egui::Ui, d: &mut ParamsDialog) {
    let doc_tags: Vec<(String, usize)> = d.workbench.index.doc_tags().to_vec();
    if doc_tags.is_empty() && d.workbench.tag_filters.is_empty() {
        return;
    }
    let active_count = d.workbench.tag_filters.len();
    let label = if active_count == 0 {
        format!("{} ▾", tr!("parameters.tags.filter"))
    } else {
        format!("{} ({active_count}) ▾", tr!("parameters.tags.filter"))
    };
    let mut items = Vec::new();
    for (index, (tag, count)) in doc_tags.iter().enumerate() {
        let lower = tag.to_lowercase();
        let mut item = ui_kit::Item::action(&format!("tag:{index}"), &format!("{tag} ({count})"), "filter");
        item.checked = Some(d.workbench.tag_filters.contains(&lower));
        items.push(item);
    }
    if active_count >= 2 {
        let mode_label = if d.workbench.tag_match_all { tr!("parameters.tags.any_match") } else { tr!("parameters.tags.all_match") };
        items.push(ui_kit::Item::action("mode:toggle", mode_label, "filter"));
    }
    if active_count > 0 {
        items.push(ui_kit::Item::action("tags:clear", tr!("parameters.redesign.clear_selection"), "close"));
    }
    items.push(ui_kit::Item::action("tags:manage", tr!("parameters.tags.manage"), "rename"));

    let _names = solidcraft_ui_text::resolved_labels();
    let btn = ui_kit::button(ui, &label, ui_kit::Button::Normal);
    crate::scenario::publish_target("params:tags:filter", btn.rect);
    if let Some(pick) = ui_kit::Menu::button_items(&btn, &items) {
        if pick.id == "tags:clear" {
            d.workbench.tag_filters.clear();
            d.reset_scroll = true;
        } else if pick.id == "mode:toggle" {
            d.workbench.tag_match_all = !d.workbench.tag_match_all;
            d.reset_scroll = true;
        } else if pick.id == "tags:manage" {
            d.workbench.manage_tags_open = true;
            d.workbench.manage_tags_rename = None;
        } else if let Some(idx) = pick.id.strip_prefix("tag:").and_then(|s| s.parse::<usize>().ok())
            && let Some((tag, _)) = doc_tags.get(idx)
        {
            let lower = tag.to_lowercase();
            if !d.workbench.tag_filters.remove(&lower) {
                d.workbench.tag_filters.insert(lower);
            }
            d.reset_scroll = true;
        }
    }
}

/// Active tag filter pills strip directly below the toolbar (zero height when no tag is active).
pub(in crate::params_dialog) fn active_filter_strip(ui: &mut egui::Ui, d: &mut ParamsDialog) {
    if d.workbench.tag_filters.is_empty() {
        return;
    }
    let active: Vec<(String, String)> = d.workbench.tag_filters.iter().map(|k| (k.clone(), d.workbench.index.display_tag(k).to_owned())).collect();
    ui.horizontal_wrapped(|ui| {
        let t = Tokens::get();
        ui.spacing_mut().item_spacing.x = t.space_4;
        if active.len() >= 2 {
            let mode_text = if d.workbench.tag_match_all { tr!("parameters.tags.all_match") } else { tr!("parameters.tags.any_match") };
            let toggle = ui_kit::button(ui, mode_text, ui_kit::Button::Normal);
            crate::scenario::publish_target("params:tags:mode", toggle.rect);
            if toggle.clicked() {
                d.workbench.tag_match_all = !d.workbench.tag_match_all;
                d.reset_scroll = true;
            }
        }
        let _names = solidcraft_ui_text::resolved_labels();
        for (lower, display) in active {
            let pill = ui_kit::button(ui, format!("{display} ×"), ui_kit::Button::Normal);
            crate::scenario::publish_target(&format!("params:tags:active:{lower}"), pill.rect);
            if pill.clicked() {
                d.workbench.tag_filters.remove(&lower);
                d.reset_scroll = true;
            }
        }
    });
}

/// Contextual Inspector tag chips (with `×` remove) and `+ Add tag…` autocomplete input.
pub(in crate::params_dialog) fn inspector_section(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, row: &Row) {
    if row.unnamed.is_some() {
        return;
    }
    let t = Tokens::get();
    let mut remove_tag: Option<String> = None;
    let id = ui.make_persistent_id(("inspector_tag_add", &row.name));
    let mut commit_tag: Option<String> = None;
    let was_empty = d.workbench.tag_input.is_empty();
    let response = if row.tags.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_8;
            ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.tags")).color(t.form_dim)));
            let w = ui.available_width().max(80.0);
            ui.allocate_ui(egui::vec2(w, t.control_height), |ui| {
                ui_kit::cell_editor(ui, id, &mut d.workbench.tag_input, tr!("parameters.tags.add_placeholder"), false)
            })
            .inner
        })
        .inner
    } else {
        ui.add(egui::Label::new(egui::RichText::new(tr!("parameters.inspector.tags")).color(t.form_dim)));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            ui.spacing_mut().item_spacing.y = t.space_2;
            let _names = solidcraft_ui_text::resolved_labels();
            for tag in &row.tags {
                let chip = ui_kit::button(ui, format!("{tag} ×"), ui_kit::Button::Normal);
                crate::scenario::publish_target(&format!("params:tag:remove:{}:{tag}", row.name), chip.rect);
                if chip.clicked() {
                    remove_tag = Some(tag.clone());
                }
            }
        });
        if let Some(removed) = remove_tag {
            let next: Vec<String> =
                row.tags.iter().filter(|t| !t.eq_ignore_ascii_case(&removed) && t.to_lowercase() != removed.to_lowercase()).cloned().collect();
            d.error = app.run("parameters.tags.set", json!({"name": row.name, "tags": next})).err();
            return;
        }
        ui_kit::cell_editor(ui, id, &mut d.workbench.tag_input, tr!("parameters.tags.add_placeholder"), false)
    };
    crate::scenario::publish_target("params:wb:tag_input", response.rect);

    if response.has_focus() {
        let query = d.workbench.tag_input.trim().to_lowercase();
        let existing_lower: Vec<String> = row.tags.iter().map(|t| t.to_lowercase()).collect();
        let suggestions: Vec<String> = d
            .workbench
            .index
            .doc_tags()
            .iter()
            .map(|(name, _)| name.clone())
            .filter(|name| {
                let lower = name.to_lowercase();
                !existing_lower.contains(&lower) && (query.is_empty() || lower.contains(&query))
            })
            .take(8)
            .collect();
        if !suggestions.is_empty() {
            let kind = tr!("parameters.tags.filter");
            let color = t.form_ink;
            let options: Vec<_> = suggestions.iter().map(|text| ui_kit::PopupOption { text, detail: "", kind, color }).collect();
            if let Some(picked) = ui_kit::popup_list(ui.ctx(), id.with("suggest"), response.rect, None, &options, "")
                && let Some(chosen) = suggestions.get(picked)
            {
                commit_tag = Some(chosen.clone());
            }
        }
        if commit_tag.is_none() && enter_for(ui, true) {
            let typed = d.workbench.tag_input.trim().to_owned();
            if !typed.is_empty() {
                commit_tag = Some(typed);
            }
        } else if was_empty && !row.tags.is_empty() && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) {
            let mut next = row.tags.clone();
            next.pop();
            d.error = app.run("parameters.tags.set", json!({"name": row.name, "tags": next})).err();
            return;
        }
    } else if response.lost_focus() && enter_for(ui, true) {
        let typed = d.workbench.tag_input.trim().to_owned();
        if !typed.is_empty() {
            commit_tag = Some(typed);
        }
    }
    if let Some(new_tag) = commit_tag {
        let mut next = row.tags.clone();
        next.push(new_tag);
        match app.run("parameters.tags.set", json!({"name": row.name, "tags": next})) {
            Ok(_) => {
                d.error = None;
                d.workbench.tag_input.clear();
            }
            Err(err) => {
                d.error = Some(err);
            }
        }
    }
}

/// Bulk tag add/remove controls rendered inside the header `…` menu when `>= 2` rows are selected.
pub(in crate::params_dialog) fn bulk_tag_controls(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, selected: &[&Row]) {
    let taggable: Vec<&Row> = selected.iter().copied().filter(|r| r.unnamed.is_none()).collect();
    if taggable.is_empty() {
        return;
    }
    let id = ui.make_persistent_id("bulk_tag_input");
    let field = ui_kit::cell_editor(ui, id, &mut d.workbench.bulk_tag_input, tr!("parameters.tags.add_placeholder"), false);
    crate::scenario::publish_target("params:tags:bulk_input", field.rect);
    let enabled = !d.workbench.bulk_tag_input.trim().is_empty();
    ui.horizontal(|ui| {
        let add = ui_kit::button(ui, tr!("parameters.tags.add_bulk"), ui_kit::Button::Enabled(enabled));
        crate::scenario::publish_target("params:tags:bulk_add", add.rect);
        let remove = ui_kit::button(ui, tr!("parameters.tags.remove_bulk"), ui_kit::Button::Enabled(enabled));
        crate::scenario::publish_target("params:tags:bulk_remove", remove.rect);
        let tag = d.workbench.bulk_tag_input.trim().to_owned();
        if add.clicked() && !tag.is_empty() {
            let steps: Vec<(&str, Value)> = taggable
                .iter()
                .map(|r| {
                    let mut next = r.tags.clone();
                    next.push(tag.clone());
                    ("parameters.tags.set", json!({"name": r.name, "tags": next}))
                })
                .collect();
            d.error = app.run_as_one(&steps).err();
            if d.error.is_none() {
                d.workbench.bulk_tag_input.clear();
                ui.close();
            }
        } else if remove.clicked() && !tag.is_empty() {
            match solidcraft_engine::doc::param_tags::normalize_tag(&tag) {
                Ok(canonical) => {
                    let target_lower = canonical.to_lowercase();
                    let steps: Vec<(&str, Value)> = taggable
                        .iter()
                        .map(|r| {
                            let next: Vec<String> = r.tags.iter().filter(|t| t.to_lowercase() != target_lower).cloned().collect();
                            ("parameters.tags.set", json!({"name": r.name, "tags": next}))
                        })
                        .collect();
                    d.error = app.run_as_one(&steps).err();
                    if d.error.is_none() {
                        d.workbench.bulk_tag_input.clear();
                        ui.close();
                    }
                }
                Err(err) => {
                    d.error = Some(err.to_string());
                }
            }
        }
    });
}

/// Native `ui_kit::Confirm` modal for document-wide tag renaming and deletion.
pub(in crate::params_dialog) fn manage_modal(app: &mut SolveApp, ctx: &egui::Context, d: &mut ParamsDialog) {
    if !d.workbench.manage_tags_open {
        return;
    }
    let tags: Vec<(String, usize)> = d.workbench.index.doc_tags().to_vec();
    let mut rename_cmd: Option<(String, String)> = None;
    let mut delete_cmd: Option<String> = None;
    let mut enter_handled_by_rename = false;
    let id = egui::Id::unique("sc_param_manage_tags");
    let (closed, action) =
        ui_kit::Confirm::new(id, "filter", tr!("parameters.tags.title")).actions(tr!("ui.close"), tr!("ui.cancel"), None).show(ctx, true, |ui| {
            let t = Tokens::get();
            ui.set_min_width(340.0);
            ui.set_max_width(380.0);
            if tags.is_empty() {
                ui_kit::text(ui, tr!("parameters.tags.empty"), ui_kit::Text::Hint("manage_tags_empty"));
                return;
            }
            for (tag, count) in &tags {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = t.space_6;
                    let editing_this = d.workbench.manage_tags_rename.as_ref().is_some_and(|(old, _)| old == tag);
                    if editing_this {
                        if let Some((old, draft)) = d.workbench.manage_tags_rename.as_mut() {
                            let ed = ui
                                .allocate_ui(egui::vec2(200.0, t.control_height), |ui| {
                                    ui_kit::cell_editor(ui, id.with(("rename", old.as_str())), draft, tr!("parameters.tags.rename"), false)
                                })
                                .inner;
                            crate::scenario::publish_target(&format!("params:tags:rename_input:{old}"), ed.rect);
                            let save = ui_kit::button(ui, tr!("ui.save"), ui_kit::Button::Enabled(!draft.trim().is_empty()));
                            crate::scenario::publish_target(&format!("params:tags:rename_save:{old}"), save.rect);
                            let pressed_enter = enter_for(ui, ed.has_focus());
                            if pressed_enter {
                                enter_handled_by_rename = true;
                            }
                            if save.clicked() || pressed_enter {
                                rename_cmd = Some((old.clone(), draft.trim().to_owned()));
                            }
                        }
                    } else {
                        let _names = solidcraft_ui_text::resolved_labels();
                        ui.allocate_ui_with_layout(egui::vec2(180.0, t.control_height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui_kit::text(ui, &format!("{tag} ({count})"), ui_kit::Text::Inline);
                        });
                        let ren = ui_kit::button(ui, tr!("parameters.tags.rename"), ui_kit::Button::Normal);
                        crate::scenario::publish_target(&format!("params:tags:rename:{tag}"), ren.rect);
                        if ren.clicked() {
                            d.workbench.manage_tags_rename = Some((tag.clone(), tag.clone()));
                        }
                        let del = ui_kit::button(ui, tr!("parameters.tags.delete"), ui_kit::Button::Normal);
                        crate::scenario::publish_target(&format!("params:tags:delete:{tag}"), del.rect);
                        if del.clicked() {
                            delete_cmd = Some(tag.clone());
                        }
                    }
                });
            }
            if let Some(err) = &d.error {
                ui_kit::text(ui, err, ui_kit::Text::Error("manage_tags_error"));
            }
        });
    if let Some((old_tag, new_tag)) = rename_cmd {
        match app.run("parameters.tags.rename", json!({"old_tag": old_tag, "new_tag": new_tag})) {
            Ok(reply) => {
                d.error = None;
                let old_lower = old_tag.to_lowercase();
                if d.workbench.tag_filters.remove(&old_lower) {
                    let canonical_to = reply
                        .get("to")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| solidcraft_engine::doc::param_tags::normalize_tag(&new_tag).ok())
                        .unwrap_or(new_tag);
                    d.workbench.tag_filters.insert(canonical_to.to_lowercase());
                }
                d.workbench.manage_tags_rename = None;
            }
            Err(err) => d.error = Some(err),
        }
    }
    if let Some(tag) = delete_cmd {
        match app.run("parameters.tags.delete", json!({"tag": tag})) {
            Ok(_) => {
                d.error = None;
                d.workbench.tag_filters.remove(&tag.to_lowercase());
                d.workbench.manage_tags_rename = None;
            }
            Err(err) => d.error = Some(err),
        }
    }
    let close_requested = closed || action == ui_kit::Action::Cancel || (action == ui_kit::Action::Ok && !enter_handled_by_rename);
    if close_requested {
        d.workbench.manage_tags_open = false;
        d.workbench.manage_tags_rename = None;
    }
}
