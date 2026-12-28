//! Unified intelligent parameter search bar, focus-safe suggestion popup controller, and
//! removable filter-chip strip.
//!
//! Replaces standalone search, Type filter, and Tags filter controls with a single integrated
//! input (`[ All ▾ | Search parameters… × ]`) featuring:
//! - Mode selector (`All`, `Name`, `Group`, `Tags`, `Type`, `Expression`, plus `Value`, `Unit`,
//!   `Comment`, `Dependencies`, `Used by`, `Unused`, `Errors`)
//! - Focus-safe, mouse- and keyboard-navigable autocomplete (`interactive_popup_list`) that
//!   captures pointer presses before `egui::TextEdit` surrenders focus (`#3257`), supports
//!   scrolling across arbitrarily large group/tag/parameter lists, and yields `Escape` popup
//!   dismissal before closing the Parameter Manager
//! - Stable `SearchFilter::GroupId(u64)` subtree chips that auto-expand target hierarchies,
//!   follow group renames/moves live, and prune cleanly on group deletion
//! - Optional prefix syntax (`name:`, `tag:`, `group:`, `type:`, `unit:`, `expr:`, `val:`, `dep:`, etc.)
//! - Full reset back to `All` mode on clear-all, preserving pre-search expansion & scroll state.

use solidcraft_theme::Tokens;

use super::super::*;
use super::actions;
use super::model::{FilterChip, Scope, SearchFilter, SearchMode, group_subtree_ids, tab};

#[derive(Clone, Debug)]
enum SuggestionTarget {
    GroupId(u64),
    Ungrouped,
    Text(String),
}

struct SearchSuggestion {
    value: String,
    detail: String,
    kind: &'static str,
    target: SuggestionTarget,
}

/// Dismiss an open Parameter Manager suggestion popup on `Escape` before `cancel_on_escape`
/// closes the entire dialog. Returns `true` when `Escape` was owned by an open suggestion list.
pub(crate) fn dismiss_open_popup(ctx: &egui::Context) -> bool {
    ui_kit::PopupList::dismiss_on_escape(ctx)
}

/// Dismiss the suggestion popup immediately after a suggestion or filter chip is committed so an
/// emptied focused input (`d.filter == ""`) does not immediately reopen the dropdown over results.
/// Typing, clicking the input, switching modes, or pressing `ArrowDown`/`ArrowUp` reopens it.
#[cfg(test)]
pub(in crate::params_dialog) fn dismiss_popup_after_commit(ctx: &egui::Context, editor_id: egui::Id, popup_id: egui::Id, post_commit_text: &str) {
    ui_kit::PopupList::dismiss_after_commit(ctx, editor_id, popup_id, post_commit_text);
}

/// Intercept `ArrowDown`, `ArrowUp`, and armed `Enter` / `Tab` BEFORE `egui::TextEdit` runs so
/// single-line editors do not swallow arrow keys or surrender focus on `Enter` / `Tab`.
#[cfg(test)]
pub(in crate::params_dialog) fn prepare_popup_input(ui: &egui::Ui, editor_id: egui::Id) {
    ui_kit::PopupList::prepare_input(ui, editor_id);
}

fn normalize_tag_query(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn suggestions_for(d: &ParamsDialog) -> Vec<SearchSuggestion> {
    let query = d.filter.trim().to_lowercase();
    let mode = d.workbench.search_mode;
    match mode {
        SearchMode::Tags => {
            let tag_query = normalize_tag_query(&d.filter);
            d.workbench
                .index
                .doc_tags()
                .iter()
                .filter(|(name, _)| {
                    let lower = name.to_lowercase();
                    !d.workbench.tag_filters.contains(&lower) && (tag_query.is_empty() || lower.contains(&tag_query))
                })
                .map(|(name, count)| SearchSuggestion {
                    value: name.clone(),
                    detail: count.to_string(),
                    kind: tr!("parameters.tags.filter"),
                    target: SuggestionTarget::Text(name.clone()),
                })
                .collect()
        }
        SearchMode::Group => {
            let mut out = Vec::new();
            if tab(d) == 2 {
                for (group_name, count) in d.workbench.index.doc_model_groups() {
                    if (query.is_empty() || group_name.to_lowercase().contains(&query))
                        && !d.workbench.search_filters.iter().any(|f| matches!(f, SearchFilter::Group(g) if g.eq_ignore_ascii_case(group_name)))
                    {
                        out.push(SearchSuggestion {
                            value: group_name.clone(),
                            detail: count.to_string(),
                            kind: tr!("parameters.inspector.group"),
                            target: SuggestionTarget::Text(group_name.clone()),
                        });
                    }
                }
                return out;
            }
            let ungrouped = tr!("parameters.sheet.ungrouped");
            if (query.is_empty() || ungrouped.to_lowercase().contains(&query))
                && !d.workbench.search_filters.iter().any(|f| matches!(f, SearchFilter::Ungrouped))
            {
                out.push(SearchSuggestion {
                    value: ungrouped.to_owned(),
                    detail: String::new(),
                    kind: tr!("parameters.inspector.group"),
                    target: SuggestionTarget::Ungrouped,
                });
            }
            for group in &d.user_groups {
                if let Some(path) = d.group_paths.get(&group.id)
                    && (query.is_empty() || path.to_lowercase().contains(&query) || group.name.to_lowercase().contains(&query))
                    && !d.workbench.search_filters.iter().any(|f| match f {
                        SearchFilter::GroupId(id) => *id == group.id,
                        SearchFilter::Group(g) => g.eq_ignore_ascii_case(path),
                        _ => false,
                    })
                {
                    out.push(SearchSuggestion {
                        value: path.clone(),
                        detail: if group.namespace { format!("{path}.") } else { String::new() },
                        kind: tr!("parameters.inspector.group"),
                        target: SuggestionTarget::GroupId(group.id),
                    });
                }
            }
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
                    target: SuggestionTarget::Text(chip.label().to_owned()),
                })
                .collect()
        }
        SearchMode::Unit => d
            .workbench
            .index
            .doc_units()
            .iter()
            .filter(|(unit, _)| query.is_empty() || unit.to_lowercase().contains(&query))
            .map(|(unit, count)| SearchSuggestion {
                value: unit.clone(),
                detail: count.to_string(),
                kind: solidcraft_ui_text::tr_label("Unit"),
                target: SuggestionTarget::Text(unit.clone()),
            })
            .collect(),
        SearchMode::Dependencies => d
            .workbench
            .index
            .doc_param_names()
            .iter()
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
            .map(|name| SearchSuggestion {
                value: name.clone(),
                detail: String::new(),
                kind: tr!("parameters.inspector.dependencies"),
                target: SuggestionTarget::Text(name.clone()),
            })
            .collect(),
        SearchMode::UsedBy => d
            .workbench
            .index
            .doc_readers()
            .iter()
            .filter(|reader| query.is_empty() || reader.to_lowercase().contains(&query))
            .map(|reader| SearchSuggestion {
                value: reader.clone(),
                detail: String::new(),
                kind: tr!("parameters.inspector.used_by"),
                target: SuggestionTarget::Text(reader.clone()),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Snapshot pre-filter expansion state (if not yet snapshotted) and expand `gid`, its ancestor
/// chain, and its descendant subgroups so selecting a collapsed parent group reveals its contents.
pub(in crate::params_dialog) fn expand_filtered_group_subtree(d: &mut ParamsDialog, gid: u64) {
    if d.workbench.unfiltered.is_none() {
        d.workbench.unfiltered = Some(d.bands.clone());
        d.workbench.pre_filter_scroll = Some(d.workbench.last_scroll_y);
    }
    actions::reveal_group(d, Some(gid));
    for sub_id in group_subtree_ids(&d.user_groups, gid) {
        d.bands.insert(format!("user-group:{sub_id}"), true);
    }
}

fn commit_suggestion(d: &mut ParamsDialog, mode: SearchMode, suggestion: &SearchSuggestion) -> bool {
    match &suggestion.target {
        SuggestionTarget::GroupId(gid) => {
            expand_filtered_group_subtree(d, *gid);
            push_unique_filter(d, SearchFilter::GroupId(*gid))
        }
        SuggestionTarget::Ungrouped => {
            if d.workbench.unfiltered.is_none() {
                d.workbench.unfiltered = Some(d.bands.clone());
                d.workbench.pre_filter_scroll = Some(d.workbench.last_scroll_y);
            }
            d.bands.insert("user".to_owned(), true);
            push_unique_filter(d, SearchFilter::Ungrouped)
        }
        SuggestionTarget::Text(val) => commit_mode_chip(d, mode, val),
    }
}

fn commit_mode_chip(d: &mut ParamsDialog, mode: SearchMode, raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    match mode {
        SearchMode::Tags => {
            let canonical = normalize_tag_query(trimmed);
            if canonical.is_empty() {
                return false;
            }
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
                d.workbench.search_mode = SearchMode::All;
                d.filter.clear();
                d.reset_scroll = true;
                true
            } else {
                false
            }
        }
        SearchMode::Group => {
            let normalized = trimmed.trim_end_matches('.');
            if tab(d) != 2 {
                if normalized.eq_ignore_ascii_case(tr!("parameters.sheet.ungrouped")) || normalized.eq_ignore_ascii_case("ungrouped") {
                    if d.workbench.unfiltered.is_none() {
                        d.workbench.unfiltered = Some(d.bands.clone());
                        d.workbench.pre_filter_scroll = Some(d.workbench.last_scroll_y);
                    }
                    d.bands.insert("user".to_owned(), true);
                    return push_unique_filter(d, SearchFilter::Ungrouped);
                }
                let lower = normalized.to_lowercase();
                if let Some((&gid, _)) = d.group_paths.iter().find(|(_, path)| path.to_lowercase() == lower) {
                    expand_filtered_group_subtree(d, gid);
                    return push_unique_filter(d, SearchFilter::GroupId(gid));
                }
                let leaf_matches: Vec<u64> = d.user_groups.iter().filter(|g| g.name.to_lowercase() == lower).map(|g| g.id).collect();
                if let [gid] = leaf_matches.as_slice() {
                    expand_filtered_group_subtree(d, *gid);
                    return push_unique_filter(d, SearchFilter::GroupId(*gid));
                }
            }
            push_unique_filter(d, SearchFilter::Group(normalized.to_owned()))
        }
        SearchMode::Expression => push_unique_filter(d, SearchFilter::Expression(trimmed.to_owned())),
        SearchMode::Value => push_unique_filter(d, SearchFilter::Value(trimmed.to_owned())),
        SearchMode::Unit => push_unique_filter(d, SearchFilter::Unit(trimmed.to_owned())),
        SearchMode::Comment => push_unique_filter(d, SearchFilter::Comment(trimmed.to_owned())),
        SearchMode::Dependencies => push_unique_filter(d, SearchFilter::DependsOn(trimmed.to_owned())),
        SearchMode::UsedBy => push_unique_filter(d, SearchFilter::UsedBy(trimmed.to_owned())),
        SearchMode::All | SearchMode::Name | SearchMode::Unused | SearchMode::Errors => false,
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
    if d.workbench.search_mode != SearchMode::All {
        d.workbench.search_mode = SearchMode::All;
        return true;
    }
    false
}

/// Render the single unified search control (`[ All ▾ | Search parameters… × ]`) occupying `width`.
pub(in crate::params_dialog) fn show(ui: &mut egui::Ui, d: &mut ParamsDialog, width: f32) {
    let t = Tokens::get();
    let input_id = ui.make_persistent_id("parameter_filter");
    let mode = d.workbench.search_mode;
    let has_clearable = !d.filter.is_empty()
        || !d.workbench.search_filters.is_empty()
        || !d.workbench.tag_filters.is_empty()
        || d.workbench.chip != FilterChip::All
        || mode != SearchMode::All;

    let mut items = Vec::new();
    for m in SearchMode::CORE {
        let mut item = ui_kit::Item::action(&format!("mode:{}", m.key()), m.label(), "");
        item.checked = Some(mode == m);
        item.radio = true;
        item.aliases.push(format!("params:search:mode:{}", m.key()));
        items.push(item);
    }
    items.push(ui_kit::Item::heading(tr!("parameters.search.more_modes")));
    for m in SearchMode::EXTRA {
        let mut item = ui_kit::Item::action(&format!("mode:{}", m.key()), m.label(), "");
        item.checked = Some(mode == m);
        item.radio = true;
        item.aliases.push(format!("params:search:mode:{}", m.key()));
        items.push(item);
    }

    let suggestions = suggestions_for(d);
    let options: Vec<_> = suggestions
        .iter()
        .map(|s| ui_kit::PopupOption { text: s.value.as_str(), detail: s.detail.as_str(), kind: s.kind, color: t.form_ink })
        .collect();
    let popup_id = input_id.with(("suggest", mode));
    let request_focus = std::mem::take(&mut d.workbench.focus_search);
    let placeholder = mode.placeholder();

    let out = {
        let _names = solidcraft_ui_text::resolved_labels();
        ui_kit::FilterSearchBar::new(input_id, placeholder)
            .width(width.max(150.0))
            .scope(ui_kit::SearchBarScope::new(mode.short_label(), &items).active(mode != SearchMode::All).tooltip(tr!("parameters.search.mode_tip")))
            .suggestions(ui_kit::SearchBarSuggestions::new(popup_id, &options))
            .show_clear(has_clearable)
            .clear_tooltip(tr!("parameters.search.clear_all"))
            .input_tooltip(tr!("parameters.search.syntax_tip"))
            .request_focus(request_focus)
            .targets(ui_kit::SearchBarTargets {
                outer: None,
                scope: Some("params:search:mode"),
                input: Some("dialog:Filter"),
                clear: Some("params:search:clear"),
            })
            .show(ui, &mut d.filter)
    };

    if let Some(pick) = out.scope_picked
        && let Some(key) = pick.id.strip_prefix("mode:")
        && let Some(chosen) = SearchMode::CORE.into_iter().chain(SearchMode::EXTRA).find(|m| m.key() == key)
    {
        match chosen {
            SearchMode::Unused => {
                d.workbench.chip = FilterChip::Unused;
                d.workbench.search_mode = SearchMode::All;
                d.reset_scroll = true;
            }
            SearchMode::Errors => {
                d.workbench.chip = FilterChip::Errors;
                d.workbench.search_mode = SearchMode::All;
                d.reset_scroll = true;
            }
            other => {
                d.workbench.search_mode = other;
                d.workbench.focus_search = true;
                d.reset_scroll = true;
            }
        }
    }

    if out.cleared {
        d.workbench.clear_filters(&mut d.filter);
        return;
    }

    if out.changed {
        d.reset_scroll = true;
    }

    let mut accepted = false;
    if let Some(picked) = out.suggestion_picked
        && let Some(chosen) = suggestions.get(picked)
    {
        accepted = commit_suggestion(d, d.workbench.search_mode, chosen);
        let next_popup_id = input_id.with(("suggest", d.workbench.search_mode));
        ui_kit::PopupList::dismiss_after_commit(ui.ctx(), input_id, next_popup_id, &d.filter);
        out.response.request_focus();
    }

    if !accepted && out.committed_enter && !matches!(d.workbench.search_mode, SearchMode::All | SearchMode::Name) {
        let text = d.filter.clone();
        if commit_mode_chip(d, d.workbench.search_mode, &text) {
            let next_popup_id = input_id.with(("suggest", d.workbench.search_mode));
            ui_kit::PopupList::dismiss_after_commit(ui.ctx(), input_id, next_popup_id, &d.filter);
            out.response.request_focus();
        }
    } else if out.backspace_on_empty && pop_last_chip(d) {
        d.reset_scroll = true;
    }
}

/// Unified removable filter-chip strip directly below the toolbar (0 pt height when no chips/scope).
pub(in crate::params_dialog) fn active_filter_strip(ui: &mut egui::Ui, d: &mut ParamsDialog) {
    enum ChipAction {
        ClearScope,
        ClearType,
        RemoveTag(String),
        RemoveFilter(usize),
    }

    let has_scope = matches!(d.workbench.scope, Scope::Group(_));
    let has_type = d.workbench.chip != FilterChip::All;
    let has_tags = !d.workbench.tag_filters.is_empty();
    let has_extra = !d.workbench.search_filters.is_empty();
    if !has_scope && !has_type && !has_tags && !has_extra {
        return;
    }

    let mut entries: Vec<(String, Option<&'static str>, String, ChipAction)> = Vec::new();
    if let Scope::Group(id) = d.workbench.scope {
        let path = d.group_paths.get(&id).map_or("", String::as_str);
        entries.push((
            format!("{}: {path}.", tr!("parameters.inspector.group")),
            Some(tr!("parameters.tree.clear_focus")),
            "params:tree:focus_clear".to_owned(),
            ChipAction::ClearScope,
        ));
    }
    if has_type {
        entries.push((
            format!("{}: {}", solidcraft_ui_text::tr_label("Type"), d.workbench.chip.label()),
            None,
            "params:search:chip:type".to_owned(),
            ChipAction::ClearType,
        ));
    }
    let active_tags: Vec<(String, String)> =
        d.workbench.tag_filters.iter().map(|k| (k.clone(), d.workbench.index.display_tag(k).to_owned())).collect();
    for (lower, display) in &active_tags {
        entries.push((
            format!("{}: {display}", tr!("parameters.tags.filter")),
            None,
            format!("params:tags:active:{lower}"),
            ChipAction::RemoveTag(lower.clone()),
        ));
    }
    for (idx, filter) in d.workbench.search_filters.iter().enumerate() {
        entries.push((filter.chip_text(&d.group_paths), None, format!("params:search:chip:{}", filter.handle_key()), ChipAction::RemoveFilter(idx)));
    }

    let items: Vec<_> = entries
        .iter()
        .map(|(label, tip, target, _)| {
            let mut item = ui_kit::FilterChipItem::new(label.as_str()).target(target.as_str());
            if let Some(tip) = *tip {
                item = item.tooltip(tip);
            }
            item
        })
        .collect();

    let mut strip = ui_kit::FilterChipStrip::new(&items);
    if active_tags.len() >= 2 {
        let mode_text = if d.workbench.tag_match_all { tr!("parameters.tags.all_match") } else { tr!("parameters.tags.any_match") };
        strip = strip.toggle(ui_kit::FilterStripToggle::new(mode_text, d.workbench.tag_match_all).target("params:tags:mode"));
    }
    if entries.len() >= 2 || (!d.filter.trim().is_empty() && !entries.is_empty()) {
        strip = strip.clear_all(tr!("parameters.search.clear_all")).clear_all_target("params:search:clear_all");
    }

    let out = {
        let _names = solidcraft_ui_text::resolved_labels();
        strip.show(ui)
    };
    if out.toggled {
        d.workbench.tag_match_all = !d.workbench.tag_match_all;
        d.reset_scroll = true;
    }
    if let Some(idx) = out.removed
        && let Some((_, _, _, action)) = entries.get(idx)
    {
        match action {
            ChipAction::ClearScope => actions::select_scope(d, Scope::All),
            ChipAction::ClearType => {
                d.workbench.chip = FilterChip::All;
                d.reset_scroll = true;
            }
            ChipAction::RemoveTag(lower) => {
                d.workbench.tag_filters.remove(lower);
                d.reset_scroll = true;
            }
            ChipAction::RemoveFilter(filter_idx) => {
                if *filter_idx < d.workbench.search_filters.len() {
                    d.workbench.search_filters.remove(*filter_idx);
                    d.reset_scroll = true;
                }
            }
        }
    }
    if out.cleared_all {
        d.workbench.clear_filters(&mut d.filter);
        d.workbench.scope = Scope::All;
    }
}
