//! Unified intelligent parameter search bar and removable filter-chip strip.
//!
//! Replaces standalone search, Type filter, and Tags filter controls with a single integrated
//! input (`[ Name ▾ | Search parameters… × ]`) featuring:
//! - Mode selector (`Name`, `Group`, `Tags`, `Type`, `Expression`, plus `Value`, `Unit`,
//!   `Comment`, `Dependencies`, `Used by`, `Unused`, `Errors`)
//! - Contextual keyboard-navigable autocomplete (`ui_kit::popup_list`)
//! - Combinable removable filter chips (`[ Tag: Critical × | Group: servo × | width ]`)
//! - Optional prefix syntax (`tag:`, `group:`, `type:`, `unit:`, `expr:`, `val:`, `dep:`, etc.)
//! - Full reset back to `Name` mode on clear-all, preserving pre-search expansion & scroll state.

use solidcraft_theme::Tokens;

use super::super::*;
use super::actions;
use super::model::{FilterChip, Scope, SearchFilter, SearchMode, tab};

struct SearchSuggestion {
    value: String,
    detail: String,
    kind: &'static str,
}

fn suggestions_for(d: &ParamsDialog) -> Vec<SearchSuggestion> {
    let query = d.filter.trim().to_lowercase();
    let mode = d.workbench.search_mode;
    match mode {
        SearchMode::Tags => d
            .workbench
            .index
            .doc_tags()
            .iter()
            .filter(|(name, _)| {
                let lower = name.to_lowercase();
                !d.workbench.tag_filters.contains(&lower) && (query.is_empty() || lower.contains(&query))
            })
            .take(10)
            .map(|(name, count)| SearchSuggestion { value: name.clone(), detail: count.to_string(), kind: tr!("parameters.tags.filter") })
            .collect(),
        SearchMode::Group => {
            let mut out = Vec::new();
            let ungrouped = tr!("parameters.sheet.ungrouped");
            if query.is_empty() || ungrouped.to_lowercase().contains(&query) {
                out.push(SearchSuggestion { value: ungrouped.to_owned(), detail: String::new(), kind: tr!("parameters.inspector.group") });
            }
            for group in &d.user_groups {
                if let Some(path) = d.group_paths.get(&group.id)
                    && (query.is_empty() || path.to_lowercase().contains(&query))
                    && !d.workbench.search_filters.iter().any(|f| matches!(f, SearchFilter::Group(g) if g.eq_ignore_ascii_case(path)))
                {
                    out.push(SearchSuggestion {
                        value: path.clone(),
                        detail: if group.namespace { format!("{path}.") } else { String::new() },
                        kind: tr!("parameters.inspector.group"),
                    });
                }
            }
            out.truncate(10);
            out
        }
        SearchMode::Type => {
            let page = tab(d);
            let options =
                [(FilterChip::Formulas, 1usize), (FilterChip::Literals, 2), (FilterChip::Text, 3), (FilterChip::Unused, 4), (FilterChip::Errors, 5)];
            options
                .into_iter()
                .filter(|(chip, _)| {
                    let label = chip.label();
                    query.is_empty() || label.to_lowercase().contains(&query) || FilterChip::from_token(&query) == Some(*chip)
                })
                .map(|(chip, idx)| SearchSuggestion {
                    value: chip.label().to_owned(),
                    detail: d.workbench.index.chip_count(page, idx).to_string(),
                    kind: solidcraft_ui_text::tr_label("Type"),
                })
                .collect()
        }
        SearchMode::Unit => d
            .workbench
            .index
            .doc_units()
            .iter()
            .filter(|(unit, _)| query.is_empty() || unit.to_lowercase().contains(&query))
            .take(10)
            .map(|(unit, count)| SearchSuggestion { value: unit.clone(), detail: count.to_string(), kind: solidcraft_ui_text::tr_label("Unit") })
            .collect(),
        SearchMode::Dependencies => d
            .workbench
            .index
            .doc_param_names()
            .iter()
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
            .take(10)
            .map(|name| SearchSuggestion { value: name.clone(), detail: String::new(), kind: tr!("parameters.inspector.dependencies") })
            .collect(),
        SearchMode::UsedBy => d
            .workbench
            .index
            .doc_readers()
            .iter()
            .filter(|reader| query.is_empty() || reader.to_lowercase().contains(&query))
            .take(10)
            .map(|reader| SearchSuggestion { value: reader.clone(), detail: String::new(), kind: tr!("parameters.inspector.used_by") })
            .collect(),
        _ => Vec::new(),
    }
}

fn commit_mode_chip(d: &mut ParamsDialog, mode: SearchMode, raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    match mode {
        SearchMode::Tags => {
            let canonical = trimmed.to_lowercase();
            let matched =
                d.workbench.index.doc_tags().iter().find(|(t, _)| t.to_lowercase() == canonical).map(|(t, _)| t.to_lowercase()).unwrap_or(canonical);
            d.workbench.tag_filters.insert(matched);
            d.filter.clear();
            d.reset_scroll = true;
            true
        }
        SearchMode::Type => {
            let chip = FilterChip::from_token(trimmed).or_else(|| {
                let low = trimmed.to_lowercase();
                [FilterChip::Formulas, FilterChip::Literals, FilterChip::Text, FilterChip::Unused, FilterChip::Errors]
                    .into_iter()
                    .find(|c| c.label().to_lowercase() == low || c.label().to_lowercase().starts_with(&low))
            });
            if let Some(chip) = chip {
                d.workbench.chip = chip;
                d.workbench.search_mode = SearchMode::Name;
                d.filter.clear();
                d.reset_scroll = true;
                true
            } else {
                false
            }
        }
        SearchMode::Group => push_unique_filter(d, SearchFilter::Group(trimmed.to_owned())),
        SearchMode::Expression => push_unique_filter(d, SearchFilter::Expression(trimmed.to_owned())),
        SearchMode::Value => push_unique_filter(d, SearchFilter::Value(trimmed.to_owned())),
        SearchMode::Unit => push_unique_filter(d, SearchFilter::Unit(trimmed.to_owned())),
        SearchMode::Comment => push_unique_filter(d, SearchFilter::Comment(trimmed.to_owned())),
        SearchMode::Dependencies => push_unique_filter(d, SearchFilter::DependsOn(trimmed.to_owned())),
        SearchMode::UsedBy => push_unique_filter(d, SearchFilter::UsedBy(trimmed.to_owned())),
        SearchMode::Name | SearchMode::Unused | SearchMode::Errors => false,
    }
}

fn push_unique_filter(d: &mut ParamsDialog, filter: SearchFilter) -> bool {
    let key = filter.handle_key();
    if !d.workbench.search_filters.iter().any(|existing| existing.handle_key() == key) {
        d.workbench.search_filters.push(filter);
    }
    d.filter.clear();
    d.reset_scroll = true;
    true
}

fn pop_last_chip(d: &mut ParamsDialog) -> bool {
    if d.workbench.search_filters.pop().is_some() {
        return true;
    }
    if let Some(last) = d.workbench.tag_filters.iter().next_back().cloned() {
        d.workbench.tag_filters.remove(&last);
        return true;
    }
    if d.workbench.chip != FilterChip::All {
        d.workbench.chip = FilterChip::All;
        return true;
    }
    if d.workbench.search_mode != SearchMode::Name {
        d.workbench.search_mode = SearchMode::Name;
        return true;
    }
    false
}

/// Render the single unified search control (`[ Name ▾ | Search parameters… × ]`) occupying `width`.
pub(in crate::params_dialog) fn show(ui: &mut egui::Ui, d: &mut ParamsDialog, width: f32) {
    let t = Tokens::get();
    let height = t.control_height;
    let width = width.max(150.0);
    let input_id = ui.make_persistent_id("parameter_filter");
    let focused = ui.memory(|m| m.has_focus(input_id));

    let (outer, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let stroke_color = if focused { t.form_primary } else { t.control_border };
    ui.painter().rect(
        outer,
        t.control_radius,
        t.input_fill(),
        if focused { egui::Stroke::new(1.0, stroke_color) } else { t.control_border_stroke(stroke_color) },
        egui::StrokeKind::Inside,
    );

    let mode = d.workbench.search_mode;
    let mode_text = format!("{} ▾", mode.short_label());
    let mode_galley = ui.painter().layout_no_wrap(mode_text.clone(), egui::FontId::proportional(t.font_small), t.form_ink);
    let mode_w = (mode_galley.size().x + t.space_12).clamp(52.0, (width * 0.36).max(56.0));
    let mode_rect = egui::Rect::from_min_size(outer.min, egui::vec2(mode_w, height));

    let has_clearable = !d.filter.is_empty()
        || !d.workbench.search_filters.is_empty()
        || !d.workbench.tag_filters.is_empty()
        || d.workbench.chip != FilterChip::All
        || d.workbench.search_mode != SearchMode::Name;
    let clear_w = if has_clearable { (height - t.space_2).max(20.0) } else { 0.0 };
    let clear_rect = egui::Rect::from_min_max(egui::pos2(outer.right() - clear_w, outer.top()), outer.max);
    let divider_x = mode_rect.right();
    let editor_rect = egui::Rect::from_min_max(
        egui::pos2(divider_x + 1.0, outer.top()),
        egui::pos2((clear_rect.left() - 2.0).max(divider_x + 24.0), outer.bottom()),
    );

    // 1. Mode selector segment (`Name ▾`).
    let mode_resp =
        ui.interact(mode_rect, ui.make_persistent_id("param_search_mode_btn"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(mode_rect) {
        if mode_resp.hovered() || ui_kit::Menu::response_is_open(&mode_resp) {
            ui.painter().rect_filled(mode_rect.shrink(1.0), t.control_radius.saturating_sub(1), t.hover);
        }
        let ink = if mode == SearchMode::Name { t.form_dim } else { t.form_primary };
        let galley = ui.painter().layout_no_wrap(mode_text, egui::FontId::proportional(t.font_small), ink);
        let half_h = galley.rect.height() * 0.5;
        let pos = egui::pos2(mode_rect.left() + t.space_6, mode_rect.center().y - half_h);
        ui.painter().with_clip_rect(ui.clip_rect().intersect(mode_rect.shrink2(egui::vec2(2.0, 0.0)))).galley(pos, galley, ink);
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let x = ((divider_x * ppp).floor() + 0.5) / ppp;
        ui.painter().vline(x, (outer.top() + t.space_4)..=(outer.bottom() - t.space_4), egui::Stroke::new(1.0, t.border));
    }
    crate::scenario::publish_target("params:search:mode", mode_rect);
    let mode_resp = mode_resp.backing_on_hover_text(tr!("parameters.search.mode_tip"));

    let mut items = Vec::new();
    for m in SearchMode::CORE {
        let mut item = ui_kit::Item::action(&format!("mode:{}", m.key()), m.label(), "");
        item.checked = Some(d.workbench.search_mode == m);
        item.radio = true;
        item.aliases.push(format!("params:search:mode:{}", m.key()));
        items.push(item);
    }
    items.push(ui_kit::Item::heading(tr!("parameters.search.more_modes")));
    for m in SearchMode::EXTRA {
        let mut item = ui_kit::Item::action(&format!("mode:{}", m.key()), m.label(), "");
        item.checked = Some(d.workbench.search_mode == m);
        item.radio = true;
        item.aliases.push(format!("params:search:mode:{}", m.key()));
        items.push(item);
    }
    {
        let _names = solidcraft_ui_text::resolved_labels();
        if let Some(pick) = ui_kit::Menu::button_items(&mode_resp, &items)
            && let Some(key) = pick.id.strip_prefix("mode:")
            && let Some(chosen) = SearchMode::CORE.into_iter().chain(SearchMode::EXTRA).find(|m| m.key() == key)
        {
            match chosen {
                SearchMode::Unused => {
                    d.workbench.chip = FilterChip::Unused;
                    d.workbench.search_mode = SearchMode::Name;
                    d.reset_scroll = true;
                }
                SearchMode::Errors => {
                    d.workbench.chip = FilterChip::Errors;
                    d.workbench.search_mode = SearchMode::Name;
                    d.reset_scroll = true;
                }
                other => {
                    d.workbench.search_mode = other;
                    d.workbench.focus_search = true;
                    d.reset_scroll = true;
                }
            }
        }
    }

    // 2. Text input segment (`dialog:Filter`).
    let was_empty = d.filter.is_empty();
    let placeholder = d.workbench.search_mode.placeholder();
    let response = ui
        .scope_builder(egui::UiBuilder::new().max_rect(editor_rect).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(editor_rect));
            ui.spacing_mut().interact_size.y = height;
            let resp = ui.add_sized(
                editor_rect.size(),
                egui::TextEdit::singleline(&mut d.filter)
                    .id(input_id)
                    .frame(egui::Frame::NONE)
                    .align(egui::Align2::LEFT_CENTER)
                    .hint_text(placeholder)
                    .margin(egui::Margin { left: t.space_6 as i8, right: t.space_4 as i8, top: 0, bottom: 0 })
                    .font(egui::FontId::proportional(t.font_small))
                    .clip_text(true)
                    .text_color(t.form_ink),
            );
            resp.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::TextInput, ui.is_enabled(), placeholder);
                info.current_text_value = Some(d.filter.clone());
                info
            });
            resp
        })
        .inner;
    if std::mem::take(&mut d.workbench.focus_search) {
        response.request_focus();
    }
    crate::scenario::publish_target("dialog:Filter", editor_rect);
    if response.changed() {
        d.reset_scroll = true;
    }

    // Contextual autocomplete popup when focused in a structured mode.
    if response.has_focus() {
        let suggestions = suggestions_for(d);
        let mut accepted = false;
        if !suggestions.is_empty() {
            let color = t.form_ink;
            let options: Vec<_> =
                suggestions.iter().map(|s| ui_kit::PopupOption { text: s.value.as_str(), detail: s.detail.as_str(), kind: s.kind, color }).collect();
            if let Some(picked) = ui_kit::popup_list(ui.ctx(), input_id.with(("suggest", d.workbench.search_mode)), outer, None, &options, "")
                && let Some(chosen) = suggestions.get(picked)
            {
                accepted = commit_mode_chip(d, d.workbench.search_mode, &chosen.value);
                response.request_focus();
            }
        }
        if !accepted && enter_for(ui, true) && d.workbench.search_mode != SearchMode::Name {
            let text = d.filter.clone();
            if commit_mode_chip(d, d.workbench.search_mode, &text) {
                response.request_focus();
            }
        } else if was_empty && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) && pop_last_chip(d) {
            d.reset_scroll = true;
        }
    }

    let _ = response.backing_on_hover_text(tr!("parameters.search.syntax_tip"));

    // 3. Inline clear button (`×`) when any query, chip, or non-default mode is active.
    if has_clearable {
        let clear = ui
            .interact(clear_rect, ui.make_persistent_id("param_search_clear"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if ui.is_rect_visible(clear_rect) {
            if clear.hovered() {
                ui.painter().rect_filled(clear_rect.shrink(2.0), t.control_radius.saturating_sub(1), t.hover);
            }
            ui.painter().text(
                clear_rect.center(),
                egui::Align2::CENTER_CENTER,
                "×",
                egui::FontId::proportional(t.font_label),
                if clear.hovered() { t.form_ink } else { t.form_dim },
            );
        }
        crate::scenario::publish_target("params:search:clear", clear_rect);
        let clear = clear.backing_on_hover_text(tr!("parameters.search.clear_all"));
        if clear.clicked() {
            d.workbench.clear_filters(&mut d.filter);
        }
    }
}

/// Unified removable filter-chip strip directly below the toolbar (0 pt height when no chips/scope).
pub(in crate::params_dialog) fn active_filter_strip(ui: &mut egui::Ui, d: &mut ParamsDialog) {
    let has_scope = matches!(d.workbench.scope, Scope::Group(_));
    let has_type = d.workbench.chip != FilterChip::All;
    let has_tags = !d.workbench.tag_filters.is_empty();
    let has_extra = !d.workbench.search_filters.is_empty();
    if !has_scope && !has_type && !has_tags && !has_extra {
        return;
    }

    let t = Tokens::get();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_4;
        ui.spacing_mut().item_spacing.y = t.space_2;

        // Focus group breadcrumb chip.
        if let Scope::Group(id) = d.workbench.scope {
            let path = d.group_paths.get(&id).map_or("", String::as_str);
            let _names = solidcraft_ui_text::resolved_labels();
            let crumb = ui_kit::button(ui, format!("{}: {path}. ×", tr!("parameters.inspector.group")), ui_kit::Button::Normal)
                .backing_on_hover_text(tr!("parameters.tree.clear_focus"));
            crate::scenario::publish_target("params:tree:focus_clear", crumb.rect);
            if crumb.clicked() {
                actions::select_scope(d, Scope::All);
            }
        }

        // Type / Unused / Errors chip.
        if has_type {
            let _names = solidcraft_ui_text::resolved_labels();
            let label = format!("{}: {} ×", solidcraft_ui_text::tr_label("Type"), d.workbench.chip.label());
            let pill = ui_kit::button(ui, label, ui_kit::Button::Normal);
            crate::scenario::publish_target("params:search:chip:type", pill.rect);
            if pill.clicked() {
                d.workbench.chip = FilterChip::All;
                d.reset_scroll = true;
            }
        }

        // Tag chips (with AND/OR toggle when >= 2 tags are active).
        let active_tags: Vec<(String, String)> =
            d.workbench.tag_filters.iter().map(|k| (k.clone(), d.workbench.index.display_tag(k).to_owned())).collect();
        if active_tags.len() >= 2 {
            let mode_text = if d.workbench.tag_match_all { tr!("parameters.tags.all_match") } else { tr!("parameters.tags.any_match") };
            let toggle = ui_kit::button(ui, mode_text, ui_kit::Button::Normal);
            crate::scenario::publish_target("params:tags:mode", toggle.rect);
            if toggle.clicked() {
                d.workbench.tag_match_all = !d.workbench.tag_match_all;
                d.reset_scroll = true;
            }
        }
        for (lower, display) in active_tags {
            let _names = solidcraft_ui_text::resolved_labels();
            let pill = ui_kit::button(ui, format!("{}: {display} ×", tr!("parameters.tags.filter")), ui_kit::Button::Normal);
            crate::scenario::publish_target(&format!("params:tags:active:{lower}"), pill.rect);
            if pill.clicked() {
                d.workbench.tag_filters.remove(&lower);
                d.reset_scroll = true;
            }
        }

        // Additional structured chips (Group, Unit, Expr, Value, Comment, Deps, UsedBy).
        let mut remove_idx: Option<usize> = None;
        for (idx, filter) in d.workbench.search_filters.iter().enumerate() {
            let _names = solidcraft_ui_text::resolved_labels();
            let pill = ui_kit::button(ui, format!("{} ×", filter.chip_text()), ui_kit::Button::Normal);
            crate::scenario::publish_target(&format!("params:search:chip:{}", filter.handle_key()), pill.rect);
            if pill.clicked() {
                remove_idx = Some(idx);
            }
        }
        if let Some(idx) = remove_idx {
            d.workbench.search_filters.remove(idx);
            d.reset_scroll = true;
        }

        // Obvious Clear all action when 2+ chips/filters or query + chip are active.
        let chip_count = usize::from(has_scope) + usize::from(has_type) + d.workbench.tag_filters.len() + d.workbench.search_filters.len();
        if chip_count >= 2 || (!d.filter.trim().is_empty() && chip_count >= 1) {
            let clear = ui_kit::button(ui, tr!("parameters.search.clear_all"), ui_kit::Button::Normal);
            crate::scenario::publish_target("params:search:clear_all", clear.rect);
            if clear.clicked() {
                d.workbench.clear_filters(&mut d.filter);
                d.workbench.scope = Scope::All;
            }
        }
    });
}
