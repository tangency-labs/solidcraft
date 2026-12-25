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

#[derive(Clone, Debug)]
struct SuggestPopupState {
    editor: egui::Id,
    popup: egui::Id,
    frame: u64,
    text: String,
    count: usize,
    selected: usize,
    armed: bool,
    accept: bool,
    dismissed: bool,
    rows: Vec<egui::Rect>,
    area_rect: egui::Rect,
}

fn suggest_popup_memory_id() -> egui::Id {
    egui::Id::unique("sc_params_suggest_popup_state")
}

fn active_suggest_popup(ctx: &egui::Context) -> Option<SuggestPopupState> {
    ctx.data(|d| d.get_temp::<SuggestPopupState>(suggest_popup_memory_id()))
        .filter(|p| p.count > 0 && !p.dismissed && p.frame.saturating_add(1) >= ctx.cumulative_frame_nr())
}

/// Dismiss an open Parameter Manager suggestion popup on `Escape` before `cancel_on_escape`
/// closes the entire dialog. Returns `true` when `Escape` was owned by an open suggestion list.
pub(crate) fn dismiss_open_popup(ctx: &egui::Context) -> bool {
    let Some(mut popup) = active_suggest_popup(ctx) else { return false };
    let esc_pressed = ctx.input(|i| {
        i.raw.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key { key: egui::Key::Escape, pressed: true, modifiers, .. }
                    if modifiers.matches_logically(egui::Modifiers::NONE)
            )
        })
    });
    if !esc_pressed {
        return false;
    }
    ctx.input_mut(|input| {
        let keep = |event: &egui::Event| {
            !matches!(
                event,
                egui::Event::Key { key: egui::Key::Escape, modifiers, .. }
                    if modifiers.matches_logically(egui::Modifiers::NONE)
            )
        };
        input.events.retain(keep);
        input.raw.events.retain(keep);
    });
    popup.dismissed = true;
    popup.armed = false;
    popup.accept = false;
    popup.rows.clear();
    let editor = popup.editor;
    ctx.data_mut(|d| d.insert_temp(suggest_popup_memory_id(), popup));
    ctx.memory_mut(|m| {
        m.move_focus(egui::FocusDirection::None);
        m.request_focus(editor);
    });
    true
}

/// Dismiss the suggestion popup immediately after a suggestion or filter chip is committed so an
/// emptied focused input (`d.filter == ""`) does not immediately reopen the dropdown over results.
/// Typing, clicking the input, switching modes, or pressing `ArrowDown`/`ArrowUp` reopens it.
pub(in crate::params_dialog) fn dismiss_popup_after_commit(ctx: &egui::Context, editor_id: egui::Id, popup_id: egui::Id, post_commit_text: &str) {
    let frame = ctx.cumulative_frame_nr();
    let text = post_commit_text.to_owned();
    ctx.data_mut(|d| {
        d.insert_temp(
            suggest_popup_memory_id(),
            SuggestPopupState {
                editor: editor_id,
                popup: popup_id,
                frame,
                text,
                count: 0,
                selected: 0,
                armed: false,
                accept: false,
                dismissed: true,
                rows: Vec::new(),
                area_rect: egui::Rect::NOTHING,
            },
        );
    });
}

/// Intercept `ArrowDown`, `ArrowUp`, and armed `Enter` / `Tab` BEFORE `egui::TextEdit` runs so
/// single-line editors do not swallow arrow keys or surrender focus on `Enter` / `Tab`.
pub(in crate::params_dialog) fn prepare_popup_input(ui: &egui::Ui, editor_id: egui::Id) {
    let ctx = ui.ctx();
    if !ctx.memory(|m| m.has_focus(editor_id)) {
        return;
    }
    let stored = ctx.data(|d| d.get_temp::<SuggestPopupState>(suggest_popup_memory_id())).filter(|p| p.editor == editor_id);
    let Some(mut popup) = stored else {
        return;
    };
    let is_live_open = popup.count > 0 && !popup.dismissed && popup.frame.saturating_add(1) >= ctx.cumulative_frame_nr();
    if !is_live_open && !popup.dismissed {
        return;
    }
    let text_mutated_this_frame = ctx.input(|i| {
        i.raw.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Key { key: egui::Key::Backspace | egui::Key::Delete, pressed: true, .. }
            )
        })
    });
    if text_mutated_this_frame {
        return;
    }
    let mut consumed = false;
    ctx.input_mut(|input| {
        let mut owned = Vec::new();
        for event in &input.raw.events {
            if let egui::Event::Key { key, pressed: true, modifiers, .. } = event
                && *modifiers == egui::Modifiers::NONE
            {
                if popup.dismissed {
                    match key {
                        egui::Key::ArrowDown | egui::Key::ArrowUp => {
                            popup.dismissed = false;
                            popup.armed = true;
                            popup.selected = 0;
                        }
                        _ => continue,
                    }
                } else {
                    match key {
                        egui::Key::ArrowDown | egui::Key::ArrowUp if popup.count == 0 => {
                            // Reopened after a commit before `interactive_popup_list` populates
                            // options: defer movement until the current count is known.
                            popup.selected = 0;
                        }
                        egui::Key::ArrowDown if !popup.armed => {
                            popup.armed = true;
                            popup.selected = 0;
                        }
                        egui::Key::ArrowUp if !popup.armed => {
                            popup.armed = true;
                            popup.selected = popup.count - 1;
                        }
                        egui::Key::ArrowDown => {
                            popup.selected = (popup.selected % popup.count + 1) % popup.count;
                        }
                        egui::Key::ArrowUp => {
                            popup.selected = (popup.selected % popup.count + popup.count - 1) % popup.count;
                        }
                        egui::Key::Enter | egui::Key::Tab if popup.armed && popup.count > 0 => {
                            popup.accept = true;
                        }
                        _ => continue,
                    }
                }
                owned.push(*key);
                consumed = true;
            }
        }
        if !owned.is_empty() {
            let keep = |event: &egui::Event| {
                !matches!(
                    event,
                    egui::Event::Key { key, modifiers, .. }
                        if owned.contains(key) && *modifiers == egui::Modifiers::NONE
                )
            };
            input.events.retain(keep);
            input.raw.events.retain(keep);
        }
    });
    if consumed {
        ctx.memory_mut(|m| {
            m.move_focus(egui::FocusDirection::None);
            m.request_focus(editor_id);
        });
        ctx.data_mut(|d| d.insert_temp(suggest_popup_memory_id(), popup));
    }
}

/// Render a focus-safe, scrollable `ui_kit::popup_list` attached to `response` (`editor_id`).
///
/// Captures primary presses on suggestion rows before `TextEdit` focus loss can tear down the
/// popup (`#3257`), preserves editor focus while dragging/clicking the popup's own scrollbar,
/// and supports `ArrowUp` / `ArrowDown` + `Enter` / `Tab` + `Escape`.
#[allow(clippy::too_many_arguments)]
pub(in crate::params_dialog) fn interactive_popup_list(
    ui: &egui::Ui,
    editor_id: egui::Id,
    response: &egui::Response,
    popup_id: egui::Id,
    anchor_rect: egui::Rect,
    current_text: &str,
    options: &[ui_kit::PopupOption<'_>],
    hint: &str,
) -> Option<usize> {
    let ctx = ui.ctx();
    if ui_kit::text_menu_open(ctx, editor_id) {
        return None;
    }

    let picked_by_press = editor_id.with("suggest_picked_by_press");
    let scrolling_chrome = editor_id.with("suggest_scrolling_chrome");

    let prev_visible = active_suggest_popup(ctx).filter(|p| p.editor == editor_id && p.popup == popup_id);
    let press_pos = ctx.input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
    let pressed_row = press_pos.and_then(|pos| prev_visible.as_ref()?.rows.iter().position(|r| r.contains(pos)));
    let pressed_in_popup_chrome = press_pos
        .is_some_and(|pos| pressed_row.is_none() && prev_visible.as_ref().is_some_and(|p| p.area_rect.is_positive() && p.area_rect.contains(pos)));
    if pressed_in_popup_chrome {
        ctx.data_mut(|d| d.insert_temp(scrolling_chrome, true));
        response.request_focus();
    }
    let holding_popup_chrome = ctx.data(|d| d.get_temp::<bool>(scrolling_chrome)).unwrap_or(false);
    if holding_popup_chrome {
        if ctx.input(|i| i.pointer.any_down()) {
            response.request_focus();
        } else {
            ctx.data_mut(|d| d.remove::<bool>(scrolling_chrome));
            response.request_focus();
        }
    }

    let released_after_press = ctx.data(|d| d.get_temp::<bool>(picked_by_press)).is_some() && ctx.input(|i| i.pointer.any_released());
    if released_after_press {
        ctx.data_mut(|d| d.remove::<bool>(picked_by_press));
        response.request_focus();
    }

    let has_focus = ctx.memory(|m| m.has_focus(editor_id)) || pressed_row.is_some() || pressed_in_popup_chrome || holding_popup_chrome;
    if !has_focus {
        if ctx.data(|d| d.get_temp::<SuggestPopupState>(suggest_popup_memory_id())).is_some_and(|p| p.editor == editor_id) {
            ctx.data_mut(|d| d.remove::<SuggestPopupState>(suggest_popup_memory_id()));
        }
        return None;
    }

    let previous = ctx.data(|d| d.get_temp::<SuggestPopupState>(suggest_popup_memory_id())).filter(|p| p.editor == editor_id && p.popup == popup_id);
    let reopened = response.changed() || response.clicked();
    let dismissed = previous.as_ref().is_some_and(|p| p.dismissed && p.text == current_text) && !reopened;

    let mut state = match previous {
        Some(mut p) if p.text == current_text => {
            p.dismissed = dismissed;
            p
        }
        _ => SuggestPopupState {
            editor: editor_id,
            popup: popup_id,
            frame: 0,
            text: current_text.to_owned(),
            count: 0,
            selected: 0,
            armed: false,
            accept: false,
            dismissed,
            rows: Vec::new(),
            area_rect: egui::Rect::NOTHING,
        },
    };

    if ctx.dragged_id().is_some_and(|id| id != editor_id) && !holding_popup_chrome {
        state.dismissed = true;
    }

    state.frame = ctx.cumulative_frame_nr();
    state.count = options.len();
    state.selected = state.selected.min(options.len().saturating_sub(1));

    if options.is_empty() || state.dismissed {
        state.accept = false;
        state.armed = false;
        state.rows.clear();
        state.area_rect = egui::Rect::NOTHING;
        ctx.data_mut(|d| d.insert_temp(suggest_popup_memory_id(), state));
        return None;
    }

    let mut picked = if let Some(row_idx) = pressed_row {
        (row_idx < options.len()).then_some(row_idx)
    } else if state.accept && state.armed {
        (state.selected < options.len()).then_some(state.selected)
    } else {
        None
    };
    state.accept = false;

    let footer = if hint.is_empty() { solidcraft_ui_text::tr_label("↑ ↓ choose · Enter / Tab complete · Esc dismiss") } else { hint };
    if let Some(clicked_idx) = ui_kit::popup_list(ctx, popup_id, anchor_rect, state.armed.then_some(state.selected), options, footer)
        && picked.is_none()
        && !released_after_press
    {
        picked = (clicked_idx < options.len()).then_some(clicked_idx);
    }

    state.rows = ctx.data(|d| d.get_temp::<Vec<egui::Rect>>(popup_id.with("rows"))).unwrap_or_default();
    state.area_rect = crate::scenario::rect_of("dialog:suggestions").unwrap_or(egui::Rect::NOTHING);
    ctx.data_mut(|d| d.insert_temp(suggest_popup_memory_id(), state));

    if let Some(chosen_idx) = picked {
        response.request_focus();
        if pressed_row.is_some() && !ctx.input(|i| i.pointer.primary_released()) {
            ctx.data_mut(|d| d.insert_temp(picked_by_press, true));
        }
        ctx.data_mut(|d| d.remove::<SuggestPopupState>(suggest_popup_memory_id()));
        return Some(chosen_idx);
    }
    None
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
    let height = t.control_height;
    let width = width.max(150.0);
    let input_id = ui.make_persistent_id("parameter_filter");
    prepare_popup_input(ui, input_id);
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
    let mode_label = mode.short_label();
    let mode_font = egui::FontId::proportional(t.font_body);
    let mode_galley = ui.painter().layout_no_wrap(mode_label.to_owned(), mode_font.clone(), t.form_ink);
    let mode_w = (mode_galley.size().x + t.space_12 + t.space_14).clamp(48.0, (width * 0.45).max(84.0));
    let mode_rect = egui::Rect::from_min_size(outer.min, egui::vec2(mode_w, height));

    let has_clearable = !d.filter.is_empty()
        || !d.workbench.search_filters.is_empty()
        || !d.workbench.tag_filters.is_empty()
        || d.workbench.chip != FilterChip::All
        || d.workbench.search_mode != SearchMode::All;
    let clear_w = if has_clearable { (height - t.space_2).max(20.0) } else { 0.0 };
    let clear_rect = egui::Rect::from_min_max(egui::pos2(outer.right() - clear_w, outer.top()), outer.max);
    let divider_x = mode_rect.right();
    let editor_rect = egui::Rect::from_min_max(
        egui::pos2(divider_x + 1.0, outer.top()),
        egui::pos2((clear_rect.left() - 2.0).max(divider_x + 24.0), outer.bottom()),
    );

    // 1. Mode selector segment (`All ▾` / `Name ▾` / `Group ▾`).
    let mode_resp =
        ui.interact(mode_rect, ui.make_persistent_id("param_search_mode_btn"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if ui.is_rect_visible(mode_rect) {
        if mode_resp.hovered() || ui_kit::Menu::response_is_open(&mode_resp) {
            ui.painter().rect_filled(mode_rect.shrink(1.0), t.control_radius.saturating_sub(1), t.hover);
        }
        let ink = if mode == SearchMode::All { t.form_dim } else { t.form_primary };
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let galley = ui.painter().layout_no_wrap(mode_label.to_owned(), mode_font, ink);
        let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
        let y = ((mode_rect.center().y - galley.size().y * 0.5 - rise) * ppp).round() / ppp;
        let pos = egui::pos2(mode_rect.left() + t.space_8, y);
        let text_clip =
            egui::Rect::from_min_max(mode_rect.min, egui::pos2((mode_rect.right() - t.space_14).max(mode_rect.left()), mode_rect.bottom()));
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_clip)).galley(pos, galley, ink);
        let chevron_rect =
            egui::Rect::from_center_size(egui::pos2(mode_rect.right() - t.space_8, mode_rect.center().y), egui::vec2(t.space_10, t.space_10));
        ui_kit::dropdown_indicator(ui.painter(), chevron_rect, ink);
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
    }

    // 2. Text input segment (`dialog:Filter`).
    let was_empty = d.filter.is_empty();
    let placeholder = d.workbench.search_mode.placeholder();
    let response = ui_kit::inline_search_input(ui, editor_rect, input_id, &mut d.filter, placeholder);
    if std::mem::take(&mut d.workbench.focus_search) {
        ui.ctx().data_mut(|m| m.remove::<SuggestPopupState>(suggest_popup_memory_id()));
        response.request_focus();
        ui.ctx().request_repaint();
    }
    crate::scenario::publish_target("dialog:Filter", editor_rect);
    if response.changed() {
        d.reset_scroll = true;
    }

    // 3. Focus-safe contextual autocomplete popup (runs even on the click frame where TextEdit blurred!).
    let suggestions = suggestions_for(d);
    let mut accepted = false;
    let popup_id = input_id.with(("suggest", d.workbench.search_mode));
    if !suggestions.is_empty() {
        let color = t.form_ink;
        let current_text = d.filter.clone();
        let options: Vec<_> =
            suggestions.iter().map(|s| ui_kit::PopupOption { text: s.value.as_str(), detail: s.detail.as_str(), kind: s.kind, color }).collect();
        if let Some(picked) = interactive_popup_list(ui, input_id, &response, popup_id, outer, &current_text, &options, "")
            && let Some(chosen) = suggestions.get(picked)
        {
            accepted = commit_suggestion(d, d.workbench.search_mode, chosen);
            let next_popup_id = input_id.with(("suggest", d.workbench.search_mode));
            dismiss_popup_after_commit(ui.ctx(), input_id, next_popup_id, &d.filter);
            response.request_focus();
        }
    } else {
        let _ = interactive_popup_list(ui, input_id, &response, popup_id, outer, &d.filter, &[], "");
    }

    if !accepted
        && enter_for(ui, response.has_focus() || response.lost_focus())
        && !matches!(d.workbench.search_mode, SearchMode::All | SearchMode::Name)
    {
        let text = d.filter.clone();
        if commit_mode_chip(d, d.workbench.search_mode, &text) {
            let next_popup_id = input_id.with(("suggest", d.workbench.search_mode));
            dismiss_popup_after_commit(ui.ctx(), input_id, next_popup_id, &d.filter);
            response.request_focus();
        }
    } else if response.has_focus() && was_empty && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Backspace)) && pop_last_chip(d) {
        d.reset_scroll = true;
    }

    let _ = response.backing_on_hover_text(tr!("parameters.search.syntax_tip"));

    // 4. Inline clear button (`×`) when any query, chip, or non-default mode is active.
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

        // Additional structured chips (GroupId, Ungrouped, Group, Unit, Expr, Value, Comment, Deps, UsedBy).
        let mut remove_idx: Option<usize> = None;
        for (idx, filter) in d.workbench.search_filters.iter().enumerate() {
            let _names = solidcraft_ui_text::resolved_labels();
            let pill = ui_kit::button(ui, format!("{} ×", filter.chip_text(&d.group_paths)), ui_kit::Button::Normal);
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
