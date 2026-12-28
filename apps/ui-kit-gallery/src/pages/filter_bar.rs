//! Reusable search & filter bar, suggestion popup controller, and removable filter-chip strip.

use super::{Group, Page};
use crate::{disabled, state};
use egui::vec2;
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

#[derive(Clone)]
struct FilterBarGalleryState {
    plain_query: String,
    scoped_query: String,
    scope_index: usize,
    chips_query: String,
    chips: Vec<String>,
    match_all: bool,
    active_query: String,
    empty_query: String,
    suggest_query: String,
    suggest_preview_open: bool,
    long_query: String,
    narrow_query: String,
    narrow_scope_index: usize,
    narrow_chips: Vec<String>,
    disabled_query: String,
}

impl Default for FilterBarGalleryState {
    fn default() -> Self {
        Self {
            plain_query: String::new(),
            scoped_query: String::new(),
            scope_index: 0,
            chips_query: String::new(),
            chips: vec!["Category: Audio".into(), "Tag: verified".into(), "Owner: core".into()],
            match_all: true,
            active_query: "telemetry".into(),
            empty_query: String::new(),
            suggest_query: String::new(),
            suggest_preview_open: false,
            long_query: "distributed-telemetry-pipeline-aggregator-region-west-04-metrics-v2".into(),
            narrow_query: "audio".into(),
            narrow_scope_index: 1,
            narrow_chips: vec!["Category: Audio".into(), "Tag: verified".into(), "Owner: core".into()],
            disabled_query: "readonly filter".into(),
        }
    }
}

const CORE_SCOPES: [(&str, &str); 5] = [
    ("all", "All"),
    ("category", "Category"),
    ("owner", "Owner"),
    ("tags", "Tags"),
    ("status", "Status"),
];

const EXTRA_SCOPES: [(&str, &str); 2] = [("region", "Region"), ("updated", "Updated")];

const SAMPLE_SUGGESTIONS: [(&str, &str, &str); 12] = [
    ("audio-mixer", "Stereo bus controller", "Audio"),
    ("audio-routing", "Low-latency channel graph", "Audio"),
    ("telemetry-ingest", "Streaming event collector", "Telemetry"),
    ("telemetry-metrics", "Counter and histogram sink", "Telemetry"),
    ("storage-cache", "Local write-through cache", "Storage"),
    ("storage-snapshot", "Incremental state archive", "Storage"),
    ("network-relay", "Regional message broker", "Network"),
    ("network-gateway", "Edge ingress router", "Network"),
    ("graphics-atlas", "Glyph and texture packer", "Graphics"),
    ("graphics-compositor", "Layered surface renderer", "Graphics"),
    ("status-health", "Periodic liveness probe", "Status"),
    ("status-audit", "Structured event ledger", "Status"),
];

fn scope_label(index: usize) -> &'static str {
    CORE_SCOPES
        .iter()
        .chain(EXTRA_SCOPES.iter())
        .nth(index)
        .map_or("All", |(_, label)| *label)
}

fn build_scope_items(selected: usize) -> Vec<ui_kit::Item> {
    let mut items = Vec::with_capacity(CORE_SCOPES.len() + EXTRA_SCOPES.len() + 1);
    for (idx, (key, label)) in CORE_SCOPES.iter().enumerate() {
        let mut item = ui_kit::Item::action(&format!("scope:{key}"), label, "");
        item.checked = Some(selected == idx);
        item.radio = true;
        items.push(item);
    }
    items.push(ui_kit::Item::heading("More fields"));
    for (offset, (key, label)) in EXTRA_SCOPES.iter().enumerate() {
        let idx = CORE_SCOPES.len() + offset;
        let mut item = ui_kit::Item::action(&format!("scope:{key}"), label, "");
        item.checked = Some(selected == idx);
        item.radio = true;
        items.push(item);
    }
    items
}

fn scope_index_from_id(id: &str) -> Option<usize> {
    let key = id.strip_prefix("scope:")?;
    CORE_SCOPES.iter().chain(EXTRA_SCOPES.iter()).position(|(k, _)| *k == key)
}

pub const FILTER_BAR: Page = Page {
    id: "filter-bar",
    title: "Filter bar",
    group: Group::Inputs,
    items: &[
        "FilterSearchBar",
        "SearchBarMetrics",
        "SearchBarScope",
        "SearchBarSuggestions",
        "SearchBarTargets",
        "SearchBarLayout",
        "FilterSearchBarOutput",
        "FilterChipStrip",
        "FilterChipItem",
        "FilterStripToggle",
        "FilterChipStripOutput",
        "PopupList",
        "Chip",
        "ChipKind",
        "nav_chip",
        "removable_chip",
        "inline_search_input",
        "inline_search_input_padded",
    ],
    what: "A unified search and filter bar with an optional category dropdown, padded text editor, crisp vector clear button, focus-safe suggestion popup, and wrapping removable filter-chip strip.",
    usage: r#"
let out = ui_kit::FilterSearchBar::new(id, "Search items…")
    .scope(ui_kit::SearchBarScope::new(scope_label, &scope_items).active(scope_index != 0))
    .suggestions(ui_kit::SearchBarSuggestions::new(popup_id, &options))
    .show_clear(!query.is_empty() || !chips.is_empty())
    .show(ui, &mut query);

let strip = ui_kit::FilterChipStrip::new(&chip_items)
    .toggle(ui_kit::FilterStripToggle::new("Match all", match_all))
    .clear_all("Clear all")
    .show(ui);
"#,
    dos: &[
        "Keep the outer search bar as one unified bordered field with a subtle hairline divider after the scope dropdown.",
        "Call `PopupList::dismiss_on_escape(ctx)` before dialog-level Escape cancellation so Escape closes suggestions first.",
        "Use `FilterChipStrip` directly under the bar so empty filter state takes 0 pt height and active chips wrap cleanly.",
    ],
    donts: &[
        "Don't draw a second inner box around the scope selector or text input.",
        "Don't append a literal \"×\" character to chip text: use `Chip::removable` or `FilterChipStrip` for vector close marks.",
        "Don't call `ctx.cumulative_frame_nr()` inside `ctx.data_mut(...)`: `PopupList::dismiss_after_commit` keeps locks disjoint.",
    ],
    demo: |ui, d| {
        let scene_id = egui::Id::unique("gallery_filter_scene");
        let mut scene = ui.ctx().data(|data| data.get_temp::<usize>(scene_id)).unwrap_or(0).min(5);
        let state_id = egui::Id::unique("gallery_filter_bar_state");
        let mut s = ui.ctx().data(|data| data.get_temp::<FilterBarGalleryState>(state_id)).unwrap_or_default();
        let t = Tokens::get();

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("View:").size(t.font_small).color(t.text_dim));
            ui.scope(|ui| {
                ui.set_width(ui.available_width().min(540.0));
                ui_kit::segmented(
                    ui,
                    &mut scene,
                    &["All", "Empty", "Active", "Dropdown", "Suggest", "Chips"],
                    ui_kit::Segments { dense: true, ..Default::default() },
                );
            });
        });
        ui.add_space(t.space_8);

        // 1. Plain search (leading search icon, no category dropdown).
        if scene == 0 || scene == 1 {
            state(ui, "Plain search (leading icon, no category dropdown)", |ui| {
                let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_plain"), "Search catalog…").show(ui, &mut s.plain_query);
                if out.cleared {
                    d.said("plain search cleared");
                } else if out.changed {
                    d.said(format!("plain query = {:?}", s.plain_query));
                }
            });
        }

        // 2. Search with category dropdown.
        if scene == 0 || scene == 3 {
            state(ui, "Search with category dropdown (All, Category, Owner, Tags, Status)", |ui| {
                let items = build_scope_items(s.scope_index);
                let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_scoped"), "Filter by selected field…")
                    .scope(
                        ui_kit::SearchBarScope::new(scope_label(s.scope_index), &items)
                            .active(s.scope_index != 0)
                            .tooltip("Choose search scope"),
                    )
                    .show_clear(!s.scoped_query.is_empty() || s.scope_index != 0)
                    .show(ui, &mut s.scoped_query);
                if let Some(pick) = out.scope_picked
                    && let Some(idx) = scope_index_from_id(&pick.id)
                {
                    s.scope_index = idx;
                    d.said(format!("scope = {}", scope_label(idx)));
                }
                if out.cleared {
                    s.scope_index = 0;
                    d.said("scoped search reset to All");
                }
            });
        }

        // 3. Search with filter chips + match toggle + clear all + action nav chip preview.
        if scene == 0 || scene == 5 {
            state(ui, "Search with removable filter chips, match-mode toggle, and action chips", |ui| {
                let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_chips"), "Add or narrow filters…")
                    .show_clear(!s.chips_query.is_empty() || !s.chips.is_empty())
                    .show(ui, &mut s.chips_query);
                if out.cleared {
                    s.chips.clear();
                    d.said("cleared query and chips");
                }
                if out.backspace_on_empty && s.chips.pop().is_some() {
                    d.said("popped last filter chip via Backspace");
                }
                if !s.chips.is_empty() {
                    ui.add_space(t.space_6);
                    let chip_items: Vec<_> = s.chips.iter().map(|label| ui_kit::FilterChipItem::new(label.as_str())).collect();
                    let strip = ui_kit::FilterChipStrip::new(&chip_items)
                        .toggle(ui_kit::FilterStripToggle::new(if s.match_all { "Match all" } else { "Match any" }, s.match_all))
                        .clear_all("Clear all")
                        .show(ui);
                    if let Some(idx) = strip.removed {
                        let removed = s.chips.remove(idx);
                        d.said(format!("removed chip {removed}"));
                    }
                    if strip.toggled {
                        s.match_all = !s.match_all;
                        d.said(if s.match_all { "match all" } else { "match any" });
                    }
                    if strip.cleared_all {
                        s.chips.clear();
                        s.chips_query.clear();
                        d.said("cleared all chips");
                    }
                } else {
                    ui.add_space(t.space_6);
                    if ui_kit::Chip::action("Restore sample chips").show(ui).clicked() {
                        s.chips = vec!["Category: Audio".into(), "Tag: verified".into(), "Owner: core".into()];
                    }
                }
                ui.add_space(t.space_6);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(t.space_4, t.space_4);
                    if ui_kit::nav_chip(ui, "Workspace/Services/Audio/MixerNode", true).clicked() {
                        d.said("clicked action nav chip");
                    }
                    if ui_kit::removable_chip(ui, "Channel: primary", false).clicked() {
                        d.said("clicked standalone removable chip");
                    }
                });
            });
        }

        // 4. Active search with refined clear button.
        if scene == 0 || scene == 2 {
            state(ui, "Active search with refined clear button (14 pt vector cross, 30 pt target)", |ui| {
                let items = build_scope_items(0);
                let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_active"), "Search items…")
                    .scope(ui_kit::SearchBarScope::new("All", &items))
                    .clear_tooltip("Clear active query")
                    .show(ui, &mut s.active_query);
                if out.cleared {
                    d.said("active query cleared");
                }
                if s.active_query.is_empty() {
                    ui.add_space(t.space_4);
                    if ui_kit::Chip::action("Restore \"telemetry\"").show(ui).clicked() {
                        s.active_query = "telemetry".into();
                    }
                }
            });
        }

        // 5. Empty search (resting state with 0 pt chip strip).
        if scene == 0 || scene == 1 {
            state(ui, "Empty search (resting placeholder and 0 pt empty chip strip)", |ui| {
                let items = build_scope_items(0);
                ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_empty"), "Search items…")
                    .scope(ui_kit::SearchBarScope::new("All", &items))
                    .show(ui, &mut s.empty_query);
                let _ = ui_kit::FilterChipStrip::new(&[]).show(ui);
            });
        }

        // 6. Search with live interactive suggestions (12 generic items > 8 visible rows, scrollable).
        if scene == 0 || scene == 4 {
            state(ui, "Search with live interactive suggestions (12 items, scrollable; arrows, Enter/Tab, Esc, click)", |ui| {
                let input_id = ui.make_persistent_id("fb_suggest");
                let popup_id = input_id.with("suggestions");
                let lower = s.suggest_query.trim().to_lowercase();
                let filtered: Vec<_> = SAMPLE_SUGGESTIONS
                    .iter()
                    .copied()
                    .filter(|(name, detail, kind)| {
                        lower.is_empty()
                            || name.to_lowercase().contains(&lower)
                            || detail.to_lowercase().contains(&lower)
                            || kind.to_lowercase().contains(&lower)
                    })
                    .collect();
                let options: Vec<_> = filtered
                    .iter()
                    .map(|&(name, detail, kind)| ui_kit::PopupOption { text: name, detail, kind, color: t.form_ink })
                    .collect();

                let mut request_focus = false;
                ui.horizontal(|ui| {
                    let preview_label = if s.suggest_preview_open { "Hide suggestions preview" } else { "Preview open suggestions" };
                    if ui_kit::Chip::action(preview_label).selected(s.suggest_preview_open).show(ui).clicked() {
                        s.suggest_preview_open = !s.suggest_preview_open;
                        if s.suggest_preview_open {
                            request_focus = true;
                        }
                    }
                });
                ui.add_space(t.space_4);

                let out = ui_kit::FilterSearchBar::new(input_id, "Type or press ↓ for suggestions…")
                    .suggestions(ui_kit::SearchBarSuggestions::new(popup_id, &options))
                    .request_focus(request_focus)
                    .show(ui, &mut s.suggest_query);
                if let Some(idx) = out.suggestion_picked
                    && let Some(&(name, _, _)) = filtered.get(idx)
                {
                    s.suggest_query = name.to_owned();
                    ui_kit::PopupList::dismiss_after_commit(ui.ctx(), input_id, popup_id, &s.suggest_query);
                    s.suggest_preview_open = false;
                    d.said(format!("picked suggestion {name}"));
                } else if out.committed_enter {
                    d.said(format!("submitted query {:?}", s.suggest_query));
                }
                if s.suggest_preview_open && !ui_kit::PopupList::is_open_for(ui.ctx(), input_id) && !options.is_empty() {
                    ui_kit::popup_list(
                        ui.ctx(),
                        popup_id.with("preview"),
                        out.layout.outer,
                        Some(0),
                        &options,
                        "↑ ↓ choose · Enter / Tab complete · Esc dismiss",
                    );
                }
                if s.suggest_preview_open || ui_kit::PopupList::is_open_for(ui.ctx(), input_id) {
                    ui.allocate_space(vec2(ui.available_width(), ui_kit::row_height() * 8.0));
                }
            });
        }

        // 7. Long query (horizontal scroll and clean right clipping left of clear button).
        if scene == 0 || scene == 2 {
            state(ui, "Long query (clipped cleanly before clear button)", |ui| {
                let items = build_scope_items(0);
                let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_long"), "Search…")
                    .scope(ui_kit::SearchBarScope::new("All", &items))
                    .show(ui, &mut s.long_query);
                if out.cleared {
                    d.said("long query cleared");
                }
            });
        }

        // 8. Narrow container (220 pt wide, responsive mode clamp + wrapping chips).
        if scene == 0 || scene == 2 || scene == 5 {
            state(ui, "Narrow container (220 pt wide, responsive mode clamp and wrapping chips)", |ui| {
                ui.allocate_ui(vec2(220.0, 0.0), |ui| {
                    let items = build_scope_items(s.narrow_scope_index);
                    let out = ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_narrow"), "Filter…")
                        .width(220.0)
                        .scope(
                            ui_kit::SearchBarScope::new(scope_label(s.narrow_scope_index), &items)
                                .active(s.narrow_scope_index != 0)
                                .tooltip("Narrow scope"),
                        )
                        .show_clear(!s.narrow_query.is_empty() || !s.narrow_chips.is_empty())
                        .show(ui, &mut s.narrow_query);
                    if let Some(pick) = out.scope_picked
                        && let Some(idx) = scope_index_from_id(&pick.id)
                    {
                        s.narrow_scope_index = idx;
                    }
                    if out.cleared {
                        s.narrow_chips.clear();
                        s.narrow_scope_index = 0;
                    }
                    if !s.narrow_chips.is_empty() {
                        ui.add_space(t.space_4);
                        let chip_items: Vec<_> = s.narrow_chips.iter().map(|l| ui_kit::FilterChipItem::new(l.as_str())).collect();
                        let strip = ui_kit::FilterChipStrip::new(&chip_items).show(ui);
                        if let Some(idx) = strip.removed {
                            s.narrow_chips.remove(idx);
                        }
                    }
                });
            });
        }

        // 9. Disabled state.
        if scene == 0 || scene == 5 {
            disabled(ui, |ui| {
                let items = build_scope_items(0);
                ui_kit::FilterSearchBar::new(ui.make_persistent_id("fb_disabled"), "Search…")
                    .scope(ui_kit::SearchBarScope::new("All", &items))
                    .show(ui, &mut s.disabled_query);
                ui.add_space(t.space_6);
                let disabled_chips = [ui_kit::FilterChipItem::new("Category: Audio"), ui_kit::FilterChipItem::new("Status: active")];
                ui_kit::FilterChipStrip::new(&disabled_chips).clear_all("Clear all").show(ui);
            });
        }

        ui.ctx().data_mut(|data| {
            data.insert_temp(scene_id, scene);
            data.insert_temp(state_id, s);
        });
    },
};
