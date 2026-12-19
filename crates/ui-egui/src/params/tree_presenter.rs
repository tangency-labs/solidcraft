//! Option A Refined — Unified Single-Header Tree-Table Presenter + Responsive Inspector host.
//!
//! Renders the 2-row header/action toolbar, leftmost `⋮⋮` drag handles, `│ / ├─ / └─` tree
//! connector guides, first-class folder group rows (`Ungrouped`, `servo.`, nested `mounting.`,
//! `pcb.`, `Enclosure`, empty `Thermal 0`), continuous vertical `Name | Expression` divider,
//! full drag-and-drop (parameter reorder, parameter-to-group drop, group sibling reorder &
//! reparenting), and framed sibling Right/Bottom contextual inspector.

use std::collections::HashSet;

use serde_json::json;
use solidcraft_theme::Tokens;

use super::super::*;
use super::layout::{self, DEFAULT_WIDTH, InspectorDock, TYPE_FILTER_WIDTH};
use super::model::{FilterChip, Scope, tab};
use super::{actions, import_flow, inspector, tags_ui};

/// Drag payload for reordering sibling user parameter groups or reparenting via drag-and-drop.
#[derive(Clone, Debug)]
struct GroupDrag {
    id: u64,
    parent: Option<u64>,
    namespace: bool,
    name: String,
}

/// Tree visual context computed per visible band so every row paints exact `│`, `├─`, `└─` lines.
#[derive(Clone, Debug, Default)]
pub(in crate::params_dialog) struct BandTreeMeta {
    pub depth: usize,
    /// Whether this band has an immediately following child subgroup band at `depth + 1`, so the
    /// last parameter row inside this band uses `├─` instead of `└─` and keeps its vertical trunk.
    pub has_child_band_below: bool,
    /// For each ancestor level `0..depth`, whether a later band continues at that level (`│`).
    pub ancestor_continuing: Vec<bool>,
}

fn descendants_of(groups: &[solidcraft_engine::doc::UserParameterGroup], root: u64) -> HashSet<u64> {
    let mut set = HashSet::from([root]);
    for group in groups {
        if group.parent.is_some_and(|p| set.contains(&p)) {
            set.insert(group.id);
        }
    }
    set
}

pub(in crate::params_dialog) fn bands<'a>(d: &ParamsDialog, sections: &Sections<'a>) -> Vec<NamedBand<'a>> {
    if d.workbench.favorites {
        return vec![NamedBand { depth: 0, key: "fav".into(), label: tr!("parameters.redesign.key").into(), rows: sections.favorites.clone() }];
    }
    let filtered = d.workbench.filtered(&d.filter);
    let mut bands = named_bands(sections, &d.user_groups, filtered);
    bands.retain(|b| b.key != "fav");
    let dims: Vec<_> = sections.users.iter().copied().filter(|r| r.source != "user").collect();
    if let Some(first) = bands.first_mut() {
        first.label = tr!("parameters.sheet.ungrouped").to_owned();
        first.rows.retain(|r| r.source == "user");
    }
    if !dims.is_empty() {
        bands.push(NamedBand { depth: 0, key: "named-dimensions".into(), label: tr!("parameters.sheet.dimensions").to_owned(), rows: dims });
    }
    match d.workbench.scope {
        Scope::All => {}
        Scope::Group(id) => {
            let allowed = descendants_of(&d.user_groups, id);
            bands.retain(|b| group_id(&b.key).is_some_and(|g| allowed.contains(&g)));
            let depth = bands.first().map_or(0, |b| b.depth);
            for b in &mut bands {
                b.depth = b.depth.saturating_sub(depth);
            }
        }
    }
    let mut closed = None;
    bands.retain(|b| {
        if closed.is_some_and(|depth| b.depth > depth) {
            return false;
        }
        closed = (d.bands.get(&b.key) == Some(&false)).then_some(b.depth);
        !filtered || b.key != "user" || !b.rows.is_empty()
    });
    bands
}

/// Pre-compute ancestor trunk continuations and child-band presence for every visible band.
pub(in crate::params_dialog) fn band_tree_meta(bands: &[NamedBand<'_>]) -> Vec<BandTreeMeta> {
    let mut out = Vec::with_capacity(bands.len());
    for (idx, band) in bands.iter().enumerate() {
        let has_child_band_below = bands.get(idx + 1).is_some_and(|next| next.depth > band.depth);
        let mut ancestor_continuing = vec![false; band.depth];
        for (level, slot) in ancestor_continuing.iter_mut().enumerate() {
            // An ancestor trunk at `level` continues past `band` if a later band at `level + 1`
            // appears before any band returns to `<= level`.
            for later in &bands[idx + 1..] {
                if later.depth <= level {
                    break;
                }
                if later.depth == level + 1 {
                    *slot = true;
                    break;
                }
            }
        }
        out.push(BandTreeMeta { depth: band.depth, has_child_band_below, ancestor_continuing });
    }
    out
}

pub(in crate::params_dialog) fn toolbar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    d.redesign.selected.retain(|name| all.iter().any(|r| r.name == *name));
    if !d.redesign.restored {
        d.redesign.view = redesign::remembered_view(ui.ctx());
        d.redesign.restored = true;
    }
    if let Scope::Group(id) = d.workbench.scope
        && !d.group_paths.contains_key(&id)
    {
        d.workbench.scope = Scope::All;
    }
    let counts = d.workbench.index.tab_counts();
    let mut selected = tab(d);
    if header_row(app, ui, d, all, &counts, &mut selected) && redesign::finish_view_edit(app, ui.ctx(), d, all) {
        d.redesign.view = if selected == 2 { redesign::View::Dimensions } else { redesign::View::Named };
        d.workbench.favorites = selected == 0;
        d.redesign.compact = None;
        d.reset_scroll = true;
        d.redesign.naming = None;
        d.workbench.naming_created = None;
        d.renaming = None;
        d.redesign.selected.clear();
        d.workbench.inspected = None;
        d.forget_grids(ui.ctx());
    }
    redesign::remember_view(ui.ctx(), d.redesign.view);
    for (name, c) in ["favorites", "groups", "dimensions"].into_iter().zip(counts) {
        crate::scenario::publish_count(&format!("params:{name}:count"), c as f64);
    }
    // Compatibility alias for existing callers checking Named count.
    crate::scenario::publish_count("params:named:count", counts[1] as f64);
    if selected == 2 {
        ui_kit::text(ui, tr!("parameters.redesign.dimensions_hint"), ui_kit::Text::Hint("dimensions_hint"));
    }
}

fn vertical_divider(ui: &mut egui::Ui) {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.space_8, t.control_height), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let cx = rect.center().x;
        let top = rect.top() + t.space_4;
        let bottom = rect.bottom() - t.space_4;
        ui.painter().vline(cx, top..=bottom, egui::Stroke::new(1.0, t.border));
    }
}

fn filter_dropdown(ui: &mut egui::Ui, d: &mut ParamsDialog) {
    let page = tab(d);
    let chips = [
        ("all", tr!("ui.all"), FilterChip::All),
        ("formulas", tr!("parameters.sheet.formulas"), FilterChip::Formulas),
        ("literals", tr!("parameters.sheet.values"), FilterChip::Literals),
        ("text", tr!("ui.text"), FilterChip::Text),
        ("unused", tr!("parameters.sheet.unused"), FilterChip::Unused),
        ("errors", tr!("parameters.sheet.errors"), FilterChip::Errors),
    ];
    let mut label = String::new();
    let mut items = Vec::new();
    for (idx, (key, text, chip)) in chips.iter().enumerate() {
        let count = d.workbench.index.chip_count(page, idx);
        let text_with_count = format!("{text} ({count})");
        let mut item = ui_kit::Item::action(&format!("chip:{key}"), &text_with_count, "");
        item.checked = Some(d.workbench.chip == *chip);
        item.radio = true;
        if *chip == d.workbench.chip {
            label = if *chip == FilterChip::All { format!("{}: {}", tr!("Type"), tr!("ui.all")) } else { text_with_count.clone() };
        }
        items.push(item);
    }
    let button_label = format!("{label} ▾");
    let _names = solidcraft_ui_text::resolved_labels();
    let t = Tokens::get();
    let btn = ui
        .allocate_ui_with_layout(
            egui::vec2(TYPE_FILTER_WIDTH, t.control_height),
            egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| ui_kit::button(ui, &button_label, ui_kit::Button::Normal),
        )
        .inner;
    crate::scenario::publish_target("params:wb:type_filter", btn.rect);
    if let Some(pick) = ui_kit::Menu::button_items(&btn, &items)
        && let Some((_, _, chip)) = chips.iter().find(|(key, ..)| pick.id.strip_prefix("chip:") == Some(*key))
    {
        d.workbench.chip = *chip;
        d.reset_scroll = true;
    }
}

fn header_row(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row], counts: &[usize; 3], selected: &mut usize) -> bool {
    let labels = [tr!("Favorites"), tr!("parameters.sheet.groups"), tr!("parameters.redesign.dimensions")];
    let pages = ui_kit::PageSwitch::new("parameter_pages", &labels).counts(counts).targets(&[
        "params:view:favorites",
        "params:view:groups",
        "params:view:dimensions",
    ]);
    let t = Tokens::get();
    let avail = ui.available_width();
    let narrow = avail < t.control_height * 21.0;
    let has_tags = !d.workbench.index.doc_tags().is_empty() || !d.workbench.tag_filters.is_empty();
    let actions = [
        (tr!("parameters.redesign.export_json"), "export_tray", "json"),
        (tr!("parameters.redesign.export_csv"), "export_tray", "csv"),
        (tr!("parameters.redesign.import"), "import_tray", ""),
    ];
    let natural_page_width = pages.width(ui);
    let icons_only = avail < 1140.0;
    let labelled_width: f32 = actions.iter().map(|(label, icon, _)| ui_kit::icon_label_width(ui, label, Some(icon), false)).sum();
    let actions_width = if icons_only { t.control_height * actions.len() as f32 } else { labelled_width };
    let tags_w = if has_tags { 68.0 } else { 0.0 };
    let search_target = if narrow { t.space_24 * 5.0 + t.space_10 } else { t.space_24 * 5.2 };
    let extra_tools = t.control_height + t.form_close_size + TYPE_FILTER_WIDTH + tags_w + t.space_6 * 9.0;
    let stacked = natural_page_width + search_target + actions_width + extra_tools > avail;

    // Report a bounded header width so the dialog opens strictly at <= 880 pt (<= 900 pt ceiling).
    d.redesign.header_width = (DEFAULT_WIDTH - t.space_12 * 2.0 - t.space_16).max(t.form_card_width * 2.0);

    let mut changed = false;
    let mut pages = Some(pages);
    if stacked && let Some(switch) = pages.take() {
        changed = switch.show(ui, selected);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_4;
        if let Some(switch) = pages {
            changed = ui.allocate_ui(egui::vec2(natural_page_width, t.control_height + t.space_2), |ui| switch.show(ui, selected)).inner;
            vertical_divider(ui);
        }
        // Compatibility alias so existing tests clicking `params:view:named` reach Groups.
        if let Some(groups_rect) = crate::scenario::rect_of("params:view:groups") {
            crate::scenario::publish_target("params:view:named", groups_rect);
        }

        let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
        crate::scenario::publish_target("params:header:actions", more.rect);
        ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&more).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(
            |ui| {
                let ranges = ui_kit::checkbox(ui, tr!("parameters.redesign.cell_ranges"), &mut d.redesign.ranges);
                crate::scenario::publish_target("params:cell_ranges", ranges.rect);
                if ranges.changed() {
                    d.forget_grids(ui.ctx());
                }
                let show_comments = ui_kit::checkbox(ui, tr!("parameters.view.show_comments"), &mut d.workbench.show_comments_col);
                crate::scenario::publish_target("params:show_comments", show_comments.rect);
                group_checkbox(app, ui);
                ui_kit::divider(ui, "header_extra");
                if ui_kit::button(ui, tr!("parameters.export.flat_json"), ui_kit::Button::Normal).clicked() {
                    import_flow::start_export_json(app, Some(false));
                    ui.close();
                }
                if ui_kit::button(ui, tr!("parameters.export.structured_csv"), ui_kit::Button::Normal).clicked() {
                    import_flow::start_export_csv(app, true);
                    ui.close();
                }
                let manage_tags = ui_kit::button(ui, tr!("parameters.tags.manage"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:tags:manage_menu", manage_tags.rect);
                if manage_tags.clicked() {
                    d.workbench.manage_tags_open = true;
                    d.workbench.manage_tags_rename = None;
                    ui.close();
                }
                let select_all = ui_kit::button(ui, tr!("parameters.actions.select_visible"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:actions:select_visible", select_all.rect);
                if select_all.clicked() {
                    let visible = d.workbench.index.visible_rows(all);
                    let current_page = tab(d);
                    d.redesign.selected.clear();
                    for r in visible {
                        let on_page = match current_page {
                            0 => redesign::named(r) && r.favorite,
                            1 => redesign::named(r),
                            _ => !redesign::named(r),
                        };
                        if on_page {
                            d.redesign.selected.insert(r.name.clone());
                        }
                    }
                    ui.close();
                }
                if d.redesign.selected.len() >= 2 {
                    ui_kit::divider(ui, "bulk_naming");
                    let selected_rows: Vec<_> = all.iter().filter(|r| d.redesign.selected.contains(&r.name)).collect();
                    redesign::name_prefix(app, ui, d, &selected_rows);
                    ui_kit::divider(ui, "bulk_tags");
                    tags_ui::bulk_tag_controls(app, ui, d, &selected_rows);
                }
            },
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            // Right-to-left order gives crisp left-to-right alignment:
            // [Search] [Type: All ▾] [Tags ▾] [Inspector] [Import] [Export CSV] [Export JSON]
            for (label, icon, ext) in actions {
                let response = if icons_only {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                    ui_kit::icon_button_at(ui, rect, icon, label)
                } else {
                    ui_kit::icon_label_button(ui, label, icon, true, false)
                };
                let key = if ext.is_empty() { "params:import".to_owned() } else { format!("params:export_{ext}") };
                crate::scenario::publish_target(&key, response.rect);
                let response = if icons_only { response } else { response.backing_on_hover_text(label) };
                if response.clicked() {
                    match ext {
                        "" => import_flow::start_import(app),
                        "json" => import_flow::start_export_json(app, None),
                        _ => import_flow::start_export_csv(app, false),
                    }
                }
            }

            let insp_rect = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover()).0;
            let insp_btn = ui_kit::icon_button_at(ui, insp_rect, "list", tr!("parameters.inspector.toggle"));
            crate::scenario::publish_target("params:wb:inspector_toggle", insp_btn.rect);
            if insp_btn.clicked() {
                d.workbench.inspector_enabled = !d.workbench.inspector_enabled;
                if d.workbench.inspector_enabled && d.workbench.inspected.is_none() {
                    d.workbench.inspected = d.redesign.selected.iter().next().cloned();
                }
            }

            tags_ui::filter_dropdown(ui, d);
            filter_dropdown(ui, d);

            let search_w = search_target.min((ui.available_width() - t.space_6).max(t.space_24 * 2.0));
            ui.allocate_ui(egui::vec2(search_w, t.control_height), |ui| {
                let id = ui.make_persistent_id("parameter_filter");
                let response = ui_kit::search_field(ui, id, &mut d.filter, tr!("parameters.sheet.search"));
                if std::mem::take(&mut d.workbench.focus_search) {
                    response.request_focus();
                }
                crate::scenario::publish_target("dialog:Filter", response.rect);
                if response.changed() {
                    d.reset_scroll = true;
                }
                let _ = response.backing_on_hover_text("g:servo   t:critical   fx:   lit:   text:   fav:   u:mm   unused:   err:");
            });
        });
        changed
    })
    .inner
}

/// Row 2 action toolbar matching the target Tree-Table header:
/// `[+ New Group] [+ Add Parameter] | [Reorder] [Delete]` on left, `[…]` overflow on right.
fn tree_action_bar(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let t = Tokens::get();
    let selected_users: Vec<&Row> = all.iter().filter(|r| d.redesign.selected.contains(&r.name) && r.source == "user").collect();
    let single_user = if selected_users.len() == 1 {
        selected_users.first().copied()
    } else {
        d.workbench.inspected.as_deref().and_then(|n| all.iter().find(|r| r.name == n && r.source == "user"))
    };
    let can_delete = !selected_users.is_empty() && selected_users.iter().all(|r| r.readers.is_empty());
    let can_reorder = single_user.is_some();

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_6;
        let create = ui_kit::icon_label_button(ui, tr!("parameters.tree.new_group"), "plus", true, false);
        crate::scenario::publish_target("params:user-group:create", create.rect);
        if create.clicked() {
            redesign::new_group(d);
        }

        let add = ui_kit::icon_label_button(ui, tr!("parameters.tree.add_parameter"), "plus", true, false);
        crate::scenario::publish_target("params:wb:add_scoped", add.rect);
        if add.clicked() && redesign::finish_view_edit(app, ui.ctx(), d, all) {
            let target = if let Scope::Group(id) = d.workbench.scope { Some(id) } else { None };
            actions::quick_add(app, d, target);
        }

        vertical_divider(ui);

        // Inline Reorder menu button (accessible non-drag alternative for reordering & moving).
        let reorder_btn = ui_kit::icon_label_button(ui, tr!("parameters.tree.reorder"), "reorder", can_reorder, false);
        crate::scenario::publish_target("params:tree:reorder", reorder_btn.rect);
        if let Some(active) = single_user {
            let group_peers: Vec<&Row> = all.iter().filter(|r| r.source == "user" && r.user_group == active.user_group).collect();
            let pos = group_peers.iter().position(|r| r.name == active.name);
            let prev = pos.and_then(|i| i.checked_sub(1)).and_then(|i| group_peers.get(i)).map(|r| r.name.clone());
            let next = pos.and_then(|i| group_peers.get(i + 1)).map(|r| r.name.clone());

            let mut move_places = Vec::new();
            let mut ungrouped_item = ui_kit::Item::action("assign:none", tr!("parameters.sheet.ungrouped"), "folder");
            ungrouped_item = ungrouped_item.on_if(active.user_group.is_some());
            move_places.push(ungrouped_item);
            for group in &d.user_groups {
                let path = d.group_paths.get(&group.id).map_or(group.name.as_str(), String::as_str);
                let mut item = ui_kit::Item::action(&format!("assign:{}", group.id), path, "folder");
                item = item.on_if(active.user_group != Some(group.id));
                move_places.push(item);
            }
            let items = [
                ui_kit::Item::action("param_up", tr!("parameters.tree.move_up"), "reorder").on_if(prev.is_some()),
                ui_kit::Item::action("param_down", tr!("parameters.tree.move_down"), "reorder").on_if(next.is_some()),
                ui_kit::Item::submenu("assign", tr!("parameters.hierarchy.move"), "folder", move_places),
            ];
            let _names = solidcraft_ui_text::resolved_labels();
            if let Some(pick) = ui_kit::Menu::button_items(&reorder_btn, &items) {
                match pick.id.as_str() {
                    "param_up" => {
                        if let Some(before) = prev {
                            d.error = app.run("parameters.move", json!({"name": active.name, "before": before})).err();
                        }
                    }
                    "param_down" => {
                        if let Some(after) = next {
                            d.error = app.run("parameters.move", json!({"name": active.name, "after": after})).err();
                        }
                    }
                    "assign:none" => {
                        d.error = app.run("parameters.group.assign", json!({"name": active.name, "group": serde_json::Value::Null})).err();
                    }
                    id_str if id_str.starts_with("assign:") => {
                        if let Some(gid) = id_str.strip_prefix("assign:").and_then(|s| s.parse::<u64>().ok()) {
                            d.error = app.run("parameters.group.assign", json!({"name": active.name, "group": gid})).err();
                        }
                    }
                    _ => {}
                }
            }
        }

        let delete_btn = ui_kit::icon_label_button(ui, tr!("ui.delete"), "delete", can_delete, false);
        crate::scenario::publish_target("params:tree:delete", delete_btn.rect);
        if delete_btn.clicked() && can_delete {
            let steps: Vec<(&str, serde_json::Value)> = selected_users.iter().map(|r| ("parameters.delete", json!({"name": r.name}))).collect();
            d.error = app.run_as_one(&steps).err();
            if d.error.is_none() {
                d.redesign.selected.clear();
                d.workbench.inspected = None;
            }
        }

        // Active Focus Group breadcrumb chip (Option B drill-down without tab overflow).
        if let Scope::Group(id) = d.workbench.scope {
            let path = d.group_paths.get(&id).map_or("", String::as_str);
            let _names = solidcraft_ui_text::resolved_labels();
            let crumb = ui_kit::button(ui, format!("{path}. ×"), ui_kit::Button::Normal).backing_on_hover_text(tr!("parameters.tree.clear_focus"));
            crate::scenario::publish_target("params:tree:focus_clear", crumb.rect);
            if crumb.clicked() {
                actions::select_scope(d, Scope::All);
            }
        }

        // Far-right overflow `…` housing Expand all, Collapse all, Manage tags, Flat JSON export.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
            crate::scenario::publish_target("params:tree:more", more.rect);
            let mut exp = ui_kit::Item::action("expand_all", tr!("parameters.tree.expand_all"), "list");
            exp.aliases.push("params:tree:expand_all".to_owned());
            let mut col = ui_kit::Item::action("collapse_all", tr!("parameters.tree.collapse_all"), "list");
            col.aliases.push("params:tree:collapse_all".to_owned());
            let items = [
                exp,
                col,
                ui_kit::Item::action("manage_tags", tr!("parameters.tags.manage"), "filter"),
                ui_kit::Item::action("export_flat", tr!("parameters.export.flat_json"), "export_tray"),
                ui_kit::Item::action("export_csv_struct", tr!("parameters.export.structured_csv"), "export_tray"),
            ];
            let _names = solidcraft_ui_text::resolved_labels();
            if let Some(pick) = ui_kit::Menu::button_items(&more, &items) {
                match pick.id.as_str() {
                    "expand_all" => actions::expand_all(d),
                    "collapse_all" => actions::collapse_all(d),
                    "manage_tags" => {
                        d.workbench.manage_tags_open = true;
                        d.workbench.manage_tags_rename = None;
                    }
                    "export_flat" => import_flow::start_export_json(app, Some(false)),
                    "export_csv_struct" => import_flow::start_export_csv(app, true),
                    _ => {}
                }
            }
        });
    });
}

pub(in crate::params_dialog) fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, sections: &Sections<'_>, floor: f32, all: &[Row]) {
    let t = Tokens::get();
    let group_view = tab(d) == 1;
    if group_view {
        tree_action_bar(app, ui, d, all);
    }
    tags_ui::active_filter_strip(ui, d);

    let filtered = d.workbench.filtered(&d.filter);
    if tab(d) == 1 {
        if filtered && d.workbench.unfiltered.is_none() {
            d.workbench.unfiltered = Some(d.bands.clone());
            d.bands.insert("user".to_owned(), true);
            for group in &d.user_groups {
                d.bands.insert(format!("user-group:{}", group.id), true);
            }
        } else if !filtered && let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
        }
    }

    let all_is_fresh = d.listed.as_ref().is_some_and(|((_, rev), _)| *rev == app.session.model_revision());
    if all_is_fresh {
        let visible_names: HashSet<&str> = if tab(d) == 2 {
            sections
                .groups
                .iter()
                .filter(|(g, _)| d.bands.get(&format!("model:{g}")).copied().unwrap_or(!d.filter.is_empty()))
                .flat_map(|(_, rows)| rows.iter().map(|r| r.name.as_str()))
                .collect()
        } else {
            bands(d, sections)
                .into_iter()
                .filter(|b| d.bands.get(&b.key) != Some(&false))
                .flat_map(|b| b.rows.into_iter().map(|r| r.name.as_str()))
                .collect()
        };
        d.redesign.selected.retain(|s| visible_names.contains(s.as_str()));
        if d.workbench.inspected.as_ref().is_some_and(|n| !d.redesign.selected.contains(n)) {
            d.workbench.inspected = None;
        }
    }

    let inspected = d
        .workbench
        .inspected
        .as_ref()
        .filter(|_| d.workbench.inspector_enabled && d.redesign.compact.is_none() && !d.redesign.ranges)
        .and_then(|n| all.iter().find(|r| r.name == *n));
    let avail_w = (ui.available_width().min((ui.clip_rect().right() - ui.cursor().left() - t.space_12).max(240.0)) - 2.0).max(240.0);
    let avail_h = ui.clip_rect().bottom() - ui.cursor().top() - t.space_12;
    let plan = layout::compute_layout(avail_w, avail_h, inspected.is_some());
    d.workbench.dock = plan.dock;

    match plan.dock {
        InspectorDock::Right => {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = t.space_8;
                show_table_pane(app, ui, d, sections, floor, all, egui::vec2(plan.table_width, plan.table_height));
                if let Some(row) = inspected {
                    inspector::show(app, ui, d, row, all, InspectorDock::Right, egui::vec2(plan.inspector_width, plan.inspector_height));
                }
            });
        }
        InspectorDock::Bottom => {
            show_table_pane(app, ui, d, sections, floor, all, egui::vec2(plan.table_width, plan.table_height));
            ui.add_space(t.space_6);
            if let Some(row) = inspected {
                inspector::show(app, ui, d, row, all, InspectorDock::Bottom, egui::vec2(plan.inspector_width, plan.inspector_height));
            }
        }
        InspectorDock::Hidden => {
            d.workbench.slider = None;
            // Render directly inside the Panel's single vertical ScrollArea (zero nested scrollbars).
            table(app, ui, d, sections, floor, all);
            if let Some(rect) = crate::scenario::rect_of("dialog:table:parameters:viewport") {
                crate::scenario::publish_rect("params:wb:sheet", rect);
            }
        }
    }
}

fn show_table_pane(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, sections: &Sections<'_>, floor: f32, all: &[Row], size: egui::Vec2) {
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_max_width(size.x);
        ui.spacing_mut().scroll.floating = true;
        let scroll = egui::ScrollArea::vertical()
            .id_salt(("parameter_rows", d.opening, tab(d), d.workbench.scope))
            .max_width(size.x)
            .max_height(size.y)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false]);
        let scroll = if d.reset_scroll { scroll.vertical_scroll_offset(0.0) } else { scroll };
        let output = scroll.show(ui, |ui| {
            ui.set_max_width(size.x);
            table(app, ui, d, sections, floor, all);
        });
        crate::scenario::publish_rect("params:wb:sheet", output.inner_rect);
    });
}

/// Paint the leftmost 6-dot `⋮⋮` drag grip inside `rect` (app-geometry safe: no dual coordinate ops).
pub(in crate::params_dialog) fn paint_drag_grip(painter: &egui::Painter, rect: egui::Rect, color: egui::Color32) {
    let left = rect.left();
    let mid_y = rect.center().y;
    let x0 = left + 2.0;
    let x1 = left + 4.4;
    for dy in [-3.5_f32, 0.0, 3.5] {
        let py = mid_y + dy;
        painter.circle_filled(egui::pos2(x0, py), 0.95, color);
        painter.circle_filled(egui::pos2(x1, py), 0.95, color);
    }
}

/// Paint crisp `1 pt` tree connector guide lines (`│`, `├─`, `└─`) on a parameter row inside its
/// parent group band, aligned directly beneath the parent folder's disclosure chevron.
pub(in crate::params_dialog) fn paint_row_tree_lines(ui: &egui::Ui, rect: egui::Rect, meta: &BandTreeMeta, is_last_row_in_band: bool) {
    let t = Tokens::get();
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let stroke = egui::Stroke::new(1.0, t.border.gamma_multiply(0.85));
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let left = rect.left();
    let top = rect.top();
    let bottom = rect.bottom();
    let mid_y = (rect.center().y * ppp).round() / ppp;
    let step = t.space_14;

    // Continuing vertical `│` lines for outer ancestor groups.
    for (level, &continuing) in meta.ancestor_continuing.iter().enumerate() {
        if continuing {
            let gx = ((left + t.space_12 + level as f32 * step) * ppp).round() / ppp;
            painter.vline(gx, top..=bottom, stroke);
        }
    }

    // Current group's trunk (`├─` for intermediate row or parent with subgroups below, `└─` for last).
    let trunk_x = ((left + t.space_12 + meta.depth as f32 * step) * ppp).round() / ppp;
    let continues_down = !is_last_row_in_band || meta.has_child_band_below;
    let end_y = if continues_down { bottom } else { mid_y };
    painter.vline(trunk_x, top..=end_y, stroke);
    let tick_end = trunk_x + 9.0;
    painter.hline(trunk_x..=tick_end, mid_y, stroke);
}

/// Paint the continuous full-height vertical divider separating the left Tree/`Name` pane from
/// the right Data columns (`Expression | Value | Unit | Used by | …`) across header, groups,
/// and parameter rows.
pub(in crate::params_dialog) fn paint_name_expr_divider(ui: &egui::Ui) {
    let Some(viewport) = crate::scenario::rect_of("dialog:table:parameters:viewport") else { return };
    let Some(expr_col) = crate::scenario::rect_of("dialog:column:parameters:Expression") else { return };
    let t = Tokens::get();
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let divider_x = ((expr_col.left() - t.space_4) * ppp).round() / ppp;
    if divider_x <= viewport.left() + 8.0 || divider_x >= viewport.right() - 8.0 {
        return;
    }
    let top = viewport.top();
    let bottom = viewport.bottom();
    let stroke = egui::Stroke::new(1.0, t.border.gamma_multiply(0.9));
    ui.painter().with_clip_rect(ui.clip_rect().intersect(viewport)).vline(divider_x, top..=bottom, stroke);
}

/// Open the inline blank draft row under `group` (`None` for Ungrouped), refusing cleanly and
/// auto-expanding collapsed draft ancestors if an unfinished draft exists in another group.
fn begin_inline_add_in_group(app: &mut SolveApp, d: &mut ParamsDialog, group: Option<u64>) {
    let missing = d.new_group.is_some_and(|id| app.session.doc.user_parameter_groups.group(id).is_err());
    if d.adding && d.new_group != group && !missing && has_draft(d) {
        if let Some(mut id) = d.new_group {
            for _ in 0..16 {
                d.bands.insert(format!("user-group:{id}"), true);
                let Ok(g) = app.session.doc.user_parameter_groups.group(id) else { break };
                let Some(parent) = g.parent else { break };
                id = parent;
            }
        } else {
            d.bands.insert("user".to_owned(), true);
        }
        d.filter.clear();
        refuse_add(app, d, tr!("parameters.hierarchy.finish_draft").to_owned());
    } else {
        if missing {
            d.new_refused = None;
        }
        actions::reveal_group(d, group);
        d.new_group = group;
        d.adding = true;
    }
    d.focus_new = true;
}

/// Handle dropping a dragged parameter onto any folder group header (`None` = Ungrouped, `Some(id)` = group).
fn handle_parameter_drop_on_group(ui: &egui::Ui, d: &mut ParamsDialog, response: &egui::Response, target_group: Option<u64>) {
    if !response.container_contains_pointer() {
        return;
    }
    let Some(drag) = egui::DragAndDrop::payload::<ParameterDrag>(ui.ctx()) else { return };
    let t = Tokens::get();
    let rect = response.rect.shrink2(egui::vec2(2.0, 1.0));
    ui.painter().rect_filled(rect, t.radius_sm, t.selected_bg.gamma_multiply(0.65));
    ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    if ui.input(|i| i.pointer.primary_released()) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        let group_val = match target_group {
            Some(id) => json!(id),
            None => serde_json::Value::Null,
        };
        d.group_action = Some(("parameters.group.assign", json!({"name": drag.name, "group": group_val})));
    }
}

/// Draw the `Ungrouped` folder row using `table.tree_group` so it matches user groups as a
/// first-class tree node (`[⋮⋮] [▾] [📁] Ungrouped [count]`) with drop-to-ungroup and inline `+`.
pub(in crate::params_dialog) fn draw_ungrouped_band(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    label: &str,
    rows: &[&Row],
) -> (egui::Response, bool) {
    let t = Tokens::get();
    let mut open = *d.bands.entry("user".to_owned()).or_insert(true);
    let mut add_clicked = false;
    let btn_side = (t.control_height - t.space_4).max(20.0);
    let trail_w = btn_side + t.space_4;

    let response = table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: "user",
            label,
            count: rows.len(),
            depth: 0,
            icon: "folder",
            colour_bar: None,
            preserve_case: true,
            trailing_width: trail_w,
            tip: None,
        },
        &mut open,
        |ui| {
            let (add_rect, _) = ui.allocate_exact_size(egui::vec2(btn_side, btn_side), egui::Sense::hover());
            let add_btn = ui_kit::icon_button_at(ui, add_rect, "plus", tr!("parameters.tree.add_in_group"));
            crate::scenario::publish_target("dialog:table:user:add", add_btn.rect);
            crate::scenario::publish_target("dialog:table:parameters:add", add_btn.rect);
            if add_btn.clicked() {
                add_clicked = true;
            }
        },
    );
    d.bands.insert("user".to_owned(), open);

    // Subtle `⋮⋮` gutter alignment matching user group rows.
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(response.rect));
    paint_drag_grip(&painter, response.rect, t.form_dim.gamma_multiply(0.45));

    // Allow dropping any dragged parameter onto `Ungrouped` to unassign its group.
    handle_parameter_drop_on_group(ui, d, &response, None);

    if add_clicked {
        begin_inline_add_in_group(app, d, None);
    }

    (response, open)
}

/// Draw a user group folder band inside `ui_kit::Table` using `tree_group`, with `⋮⋮` drag grip,
/// folder icon, rounded pill count, inline `+` and `…` buttons, context menu, parameter drop
/// highlight, sibling drag-to-reorder (`parameters.group.reorder`), and drag-to-reparent.
#[allow(clippy::too_many_arguments)]
pub(in crate::params_dialog) fn draw_user_group_band(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    salt: &str,
    label: &str,
    rows: &[&Row],
    meta: &BandTreeMeta,
    id: u64,
) -> (egui::Response, bool) {
    let t = Tokens::get();
    let group_meta = d.user_groups.iter().find(|g| g.id == id).cloned();
    let is_namespace = group_meta.as_ref().is_some_and(|g| g.namespace);
    let parent_id = group_meta.as_ref().and_then(|g| g.parent);
    let tip = d.group_paths.get(&id).cloned();
    let mut open = *d.bands.entry(salt.to_owned()).or_insert(true);
    let mut quick_add_clicked = false;
    let mut menu_btn_response: Option<egui::Response> = None;
    let btn_side = (t.control_height - t.space_4).max(20.0);
    let trail_w = btn_side * 2.0 + t.space_8;

    let response = table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: salt,
            label,
            count: rows.len(),
            depth: meta.depth,
            icon: "folder",
            colour_bar: None,
            preserve_case: true,
            trailing_width: trail_w,
            tip: tip.as_deref(),
        },
        &mut open,
        |ui| {
            let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
            crate::scenario::publish_target(&format!("params:group:menu:{id}"), more.rect);
            menu_btn_response = Some(more);

            let (add_rect, _) = ui.allocate_exact_size(egui::vec2(btn_side, btn_side), egui::Sense::hover());
            let add_btn = ui_kit::icon_button_at(ui, add_rect, "plus", tr!("parameters.tree.add_in_group"));
            crate::scenario::publish_target(&format!("params:group:quick_add:{id}"), add_btn.rect);
            crate::scenario::publish_target(&format!("dialog:table:user-group:{id}:add"), add_btn.rect);
            if add_btn.clicked() {
                quick_add_clicked = true;
            }
        },
    );
    d.bands.insert(salt.to_owned(), open);
    crate::scenario::publish_handle(&format!("params:user-group:{id}"), response.rect.center());

    // Paint the leftmost 6-dot `⋮⋮` drag grip on every group row.
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(response.rect));
    let grip_color = if response.hovered() { t.form_ink.gamma_multiply(0.8) } else { t.form_dim.gamma_multiply(0.65) };
    paint_drag_grip(&painter, response.rect, grip_color);

    // Allow dropping any dragged parameter onto this group header (`parameters.group.assign`).
    handle_parameter_drop_on_group(ui, d, &response, Some(id));

    // Group drag-to-reorder (top/bottom 25% of sibling) and drag-to-reparent (middle 50% of compatible group).
    let siblings: Vec<u64> = d.user_groups.iter().filter(|g| g.parent == parent_id).map(|g| g.id).collect();
    if let Some(meta_group) = &group_meta {
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.dnd_set_drag_payload(GroupDrag { id, parent: parent_id, namespace: is_namespace, name: meta_group.name.clone() });
        }
        if response.container_contains_pointer()
            && let Some(drag) = egui::DragAndDrop::payload::<GroupDrag>(ui.ctx())
            && drag.id != id
            && let Some(at) = ui.ctx().pointer_interact_pos()
        {
            let height = response.rect.height().max(1.0);
            let top = response.rect.top();
            let bottom = response.rect.bottom();
            let same_parent = drag.parent == parent_id;
            let rel_y = at.y - top;
            let edge_band = height * 0.28;
            let can_reparent = drag.namespace == is_namespace && !descendants_of(&d.user_groups, drag.id).contains(&id);

            if same_parent && (rel_y <= edge_band || rel_y >= height - edge_band || !can_reparent) {
                let before = at.y < response.rect.center().y;
                let y = if before { top } else { bottom };
                ui.painter().hline(response.rect.x_range(), y, egui::Stroke::new(2.0, t.accent));
                if ui.input(|i| i.pointer.primary_released()) {
                    egui::DragAndDrop::clear_payload(ui.ctx());
                    let side = if before { "before" } else { "after" };
                    d.group_action = Some(("parameters.group.reorder", json!({"group": drag.id, side: id})));
                }
            } else if can_reparent {
                let highlight = response.rect.shrink2(egui::vec2(2.0, 1.0));
                ui.painter().rect_filled(highlight, t.radius_sm, t.selected_bg.gamma_multiply(0.65));
                ui.painter().rect_stroke(highlight, t.radius_sm, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
                if ui.input(|i| i.pointer.primary_released()) {
                    egui::DragAndDrop::clear_payload(ui.ctx());
                    d.group_action = Some(("parameters.group.rename", json!({"group": drag.id, "name": drag.name, "parent": id})));
                }
            }
        }
    }

    // Group context menu on right-click OR inline `…` button.
    let menu_anchor = menu_btn_response.as_ref();
    let open_from_button = menu_anchor.is_some_and(|r| r.clicked() || ui_kit::Menu::response_is_open(r));
    let open_from_context = ui_kit::Menu::context_active(&response);
    if open_from_button || open_from_context {
        show_group_menu(app, d, &response, menu_anchor, open_from_button, id, &siblings);
    }

    if quick_add_clicked {
        begin_inline_add_in_group(app, d, Some(id));
    }

    (response, open)
}

fn show_group_menu(
    app: &mut SolveApp,
    d: &mut ParamsDialog,
    band_response: &egui::Response,
    button_response: Option<&egui::Response>,
    from_button: bool,
    id: u64,
    siblings: &[u64],
) {
    let Some(current) = d.user_groups.iter().find(|g| g.id == id).cloned() else { return };
    let mut excluded = std::collections::BTreeSet::from([id]);
    let destination = |parent: Option<u64>, label: &str| {
        let mut item = ui_kit::Item::action(&format!("parent:{}", parent.unwrap_or_default()), label, "folder");
        item.params = Some(json!({"group": id, "name": current.name, "parent": parent}));
        item.on_if(parent != current.parent)
    };
    let mut places = vec![destination(None, tr!("parameters.hierarchy.root"))];
    for group in &d.user_groups {
        if group.parent.is_some_and(|p| excluded.contains(&p)) {
            excluded.insert(group.id);
        } else if group.namespace == current.namespace
            && group.id != id
            && let Some(path) = d.group_paths.get(&group.id)
        {
            places.push(destination(Some(group.id), path));
        }
    }
    let pos = siblings.iter().position(|&sid| sid == id);
    let prev_sibling = pos.and_then(|i| i.checked_sub(1)).and_then(|i| siblings.get(i).copied());
    let next_sibling = pos.and_then(|i| siblings.get(i + 1).copied());

    let mut move_up = ui_kit::Item::action("reorder_up", tr!("parameters.tree.move_up"), "reorder").on_if(prev_sibling.is_some());
    move_up.aliases.push(format!("params:group:up:{id}"));
    if let Some(target) = prev_sibling {
        move_up.params = Some(json!({"group": id, "before": target}));
    }
    let mut move_down = ui_kit::Item::action("reorder_down", tr!("parameters.tree.move_down"), "reorder").on_if(next_sibling.is_some());
    move_down.aliases.push(format!("params:group:down:{id}"));
    if let Some(target) = next_sibling {
        move_down.params = Some(json!({"group": id, "after": target}));
    }

    let items = [
        ui_kit::Item::action("add_param", tr!("parameters.tree.add_in_group"), "plus"),
        ui_kit::Item::action("child", tr!("parameters.hierarchy.child"), "folder"),
        ui_kit::Item::action("focus", tr!("parameters.tree.focus_group"), "list"),
        ui_kit::Item::action("rename", tr!("cmd.parameters.group.rename"), "rename"),
        ui_kit::Item::submenu("parent", tr!("parameters.hierarchy.move"), "folder", places),
        move_up,
        move_down,
        ui_kit::Item::action("delete", tr!("cmd.parameters.group.delete"), "delete"),
    ];
    let picked = {
        let _names = solidcraft_ui_text::resolved_labels();
        if from_button && let Some(btn) = button_response {
            ui_kit::Menu::button_items(btn, &items)
        } else {
            ui_kit::Menu::context_items(band_response, &items)
        }
    };
    if let Some(picked) = picked {
        match picked.id.as_str() {
            "add_param" => {
                d.group_action = Some(("__quick_add__", json!({"group": id})));
            }
            "focus" => {
                actions::select_scope(d, Scope::Group(id));
            }
            "rename" | "child" => {
                d.error = None;
                let child = picked.id == "child";
                let impact = if !child && current.namespace { Some(actions::namespace_rename_impact(app, d, id)) } else { None };
                d.group_name = Some(redesign::GroupNameDraft {
                    id: (!child).then_some(id),
                    name: if child { String::new() } else { current.name.clone() },
                    parent: if child { Some(id) } else { current.parent },
                    namespace: current.namespace,
                    focus: true,
                    impact,
                });
            }
            "reorder_up" | "reorder_down" => {
                if let Some(params) = picked.params {
                    d.group_action = Some(("parameters.group.reorder", params));
                }
            }
            "delete" => d.group_action = Some(("parameters.group.delete", json!({"group": id}))),
            key if key.starts_with("parent:") => {
                if let Some(params) = picked.params {
                    d.group_action = Some(("parameters.group.rename", params));
                }
            }
            _ => {}
        }
    }
}
