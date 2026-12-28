//! Unified Single-Header Tree-Table Presenter + Responsive Adaptive Toolbar & Inspector Host.
//!
//! Features:
//! - Streamlined single-row adaptive toolbar (`Favorites | Groups | Dimensions`, `+ New Group`,
//!   unified intelligent search, consolidated `Import / Export ▾`, Inspector toggle, Overflow `…`).
//! - Contextual right-aligned `+ Add Parameter` on every editable group header (including `Ungrouped`),
//!   adapting cleanly across Wide / Medium / Narrow widths.
//! - Group count pills with full group-statistics tooltips.
//! - Hover/focus/reorder-mode `⋮⋮` drag handles without horizontal layout shift.
//! - Crisp half-pixel snapped `│ / ├─ / └─` tree guides and continuous `Name | Expression` divider.
//! - Interactive draggable vertical (Right) and horizontal (Bottom) table/inspector splitters.

use std::collections::{HashMap, HashSet};

use serde_json::json;
use solidcraft_theme::Tokens;

use super::super::*;
use super::layout::{self, DEFAULT_WIDTH, InspectorDock, LayoutTier};
use super::model::{Scope, SearchFilter, group_subtree_ids, row_kind, tab};
use super::{actions, import_flow, inspector, search_bar, tags_ui};

/// Drag payload for reordering sibling user parameter groups or reparenting via drag-and-drop.
#[derive(Clone, Debug)]
struct GroupDrag {
    id: u64,
    parent: Option<u64>,
    namespace: bool,
    name: String,
}

/// Tree visual context computed per visible band so every row paints exact `│`, `├─`, `└─` lines
/// and every group band displays accurate recursive subtree counts even when collapsed.
#[derive(Clone, Debug, Default)]
pub(in crate::params_dialog) struct BandTreeMeta {
    pub depth: usize,
    /// Whether this band has an immediately following child subgroup band at `depth + 1`, so the
    /// last parameter row inside this band uses `├─` instead of `└─` and keeps its vertical trunk.
    pub has_child_band_below: bool,
    /// For each ancestor level `0..depth`, whether a later band continues at that level (`│`).
    pub ancestor_continuing: Vec<bool>,
    /// Total visible parameters in this group and all of its descendant subgroups.
    pub recursive_count: usize,
    /// Total visible formula parameters in this group and all of its descendant subgroups.
    pub recursive_formulas: usize,
}

fn descendants_of(groups: &[solidcraft_engine::doc::UserParameterGroup], root: u64) -> HashSet<u64> {
    group_subtree_ids(groups, root).into_iter().collect()
}

/// Precompute `(recursive_total, recursive_formulas)` for every user parameter group ID from all
/// currently visible user rows (`sections.users`), independent of group expand/collapse state.
pub(in crate::params_dialog) fn compute_recursive_group_stats(
    groups: &[solidcraft_engine::doc::UserParameterGroup],
    user_rows: &[&Row],
) -> HashMap<u64, (usize, usize)> {
    let parent_by_id: HashMap<u64, Option<u64>> = groups.iter().map(|g| (g.id, g.parent)).collect();
    let mut stats: HashMap<u64, (usize, usize)> = HashMap::with_capacity(groups.len());
    for row in user_rows {
        if row.source != "user" {
            continue;
        }
        let is_fx = usize::from(matches!(row_kind(row), super::model::RowKind::Formula | super::model::RowKind::TextFormula));
        let mut cursor = row.user_group;
        for _ in 0..=groups.len() {
            let Some(gid) = cursor else { break };
            let entry = stats.entry(gid).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += is_fx;
            cursor = parent_by_id.get(&gid).copied().flatten();
        }
    }
    stats
}

pub(in crate::params_dialog) fn bands<'a>(d: &ParamsDialog, sections: &Sections<'a>) -> Vec<NamedBand<'a>> {
    if d.workbench.favorites {
        return vec![NamedBand { depth: 0, key: "fav".into(), label: tr!("parameters.redesign.key").into(), rows: sections.favorites.clone() }];
    }
    let filtered = d.workbench.filtered(&d.filter);
    let draft_group = d.adding.then_some(d.new_group);
    let pinned_groups: Vec<u64> = d
        .workbench
        .search_filters
        .iter()
        .filter_map(|f| match f {
            SearchFilter::GroupId(id) => Some(*id),
            _ => None,
        })
        .collect();
    let mut bands = named_bands_with_pinned(sections, &d.user_groups, filtered, draft_group, &pinned_groups);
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
    let keep_ungrouped = draft_group == Some(None) || d.workbench.search_filters.iter().any(|f| matches!(f, SearchFilter::Ungrouped));
    let mut closed = None;
    bands.retain(|b| {
        if closed.is_some_and(|depth| b.depth > depth) {
            return false;
        }
        closed = (d.bands.get(&b.key) == Some(&false)).then_some(b.depth);
        !filtered || b.key != "user" || !b.rows.is_empty() || keep_ungrouped
    });
    bands
}

/// Pre-compute ancestor trunk continuations and child-band presence for every visible band in a
/// single reverse linear pass (`O(n * depth)` with `depth <= 8`).
pub(in crate::params_dialog) fn band_tree_meta(bands: &[NamedBand<'_>]) -> Vec<BandTreeMeta> {
    let mut out = vec![BandTreeMeta::default(); bands.len()];
    let mut continuing: Vec<bool> = Vec::new();
    let mut next_depth: Option<usize> = None;
    for (idx, band) in bands.iter().enumerate().rev() {
        let has_child_band_below = next_depth.is_some_and(|nd| nd > band.depth);
        let ancestor_continuing = (0..band.depth).map(|level| continuing.get(level).copied().unwrap_or(false)).collect();
        out[idx] =
            BandTreeMeta { depth: band.depth, has_child_band_below, ancestor_continuing, recursive_count: band.rows.len(), recursive_formulas: 0 };
        continuing.truncate(band.depth);
        if band.depth > 0 {
            continuing.resize(band.depth, false);
            continuing[band.depth - 1] = true;
        }
        next_depth = Some(band.depth);
    }
    out
}

/// Collect the names of dimension rows currently visible on the Dimensions tab, omitting rows
/// inside collapsed component folders (`component:{id}`) or collapsed feature bands (`model:{g}`).
pub(in crate::params_dialog) fn visible_dimension_names<'a>(app: &SolveApp, d: &ParamsDialog, sections: &Sections<'a>) -> HashSet<&'a str> {
    let components: Vec<_> = app.session.doc.components.iter().map(|c| (c.id, c.parent, c.name.as_str())).collect();
    let of_group: Vec<u64> = sections.groups.iter().map(|(_, m)| m.first().map_or(0, |r| r.component)).collect();
    let order = listing_order(&of_group, &components, app.preferences.params_group_by_component);
    let mut out = HashSet::new();
    fn collect<'a>(entries: &[Entry], groups: &[(&str, Vec<&'a Row>)], d: &ParamsDialog, out: &mut HashSet<&'a str>) {
        for entry in entries {
            match entry {
                Entry::Group(i) => {
                    if let Some((group, rows)) = groups.get(*i)
                        && d.bands.get(&format!("model:{group}")).copied().unwrap_or(!d.filter.is_empty())
                    {
                        out.extend(rows.iter().map(|r| r.name.as_str()));
                    }
                }
                Entry::Folder { id, entries, .. } => {
                    if d.bands.get(&format!("component:{id}")).copied().unwrap_or(true) {
                        collect(entries, groups, d, out);
                    }
                }
            }
        }
    }
    collect(&order, &sections.groups, d, &mut out);
    out
}

/// Resolve the exact engine command for moving user parameter `row` into `target_group`
/// (`None` = Ungrouped / root). Crossing a namespace boundary performs an atomic qualified
/// `parameters.rename`; ordinary folder moves use `parameters.group.assign`; moving a namespaced
/// parameter directly into an organizational folder is disallowed (must return to root first).
pub(in crate::params_dialog) fn move_param_command(
    d: &ParamsDialog,
    row: &Row,
    target_group: Option<u64>,
) -> Option<(&'static str, serde_json::Value)> {
    if row.source != "user" || row.user_group == target_group {
        return None;
    }
    let qualified = row.name.rsplit_once('.');
    let leaf = qualified.map_or(row.name.as_str(), |(_, leaf)| leaf);
    match target_group {
        None => {
            if qualified.is_some() {
                Some(("parameters.rename", json!({"name": row.name, "new_name": leaf})))
            } else {
                Some(("parameters.group.assign", json!({"name": row.name, "group": serde_json::Value::Null})))
            }
        }
        Some(gid) => {
            let group = d.user_groups.iter().find(|g| g.id == gid)?;
            let path = d.group_paths.get(&gid)?;
            if group.namespace {
                let new_name = format!("{path}.{leaf}");
                Some(("parameters.rename", json!({"name": row.name, "new_name": new_name})))
            } else if qualified.is_some() {
                None
            } else {
                Some(("parameters.group.assign", json!({"name": row.name, "group": gid})))
            }
        }
    }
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
    d.workbench.search_filters.retain(|f| !matches!(f, SearchFilter::GroupId(id) if !d.group_paths.contains_key(id)));
    let counts = d.workbench.index.tab_counts();
    let mut selected = tab(d);
    if header_row(app, ui, d, all, &counts, &mut selected)
        && redesign::finish_view_edit(app, ui.ctx(), d, all)
        && inspector::flush_live_drafts(app, ui.ctx(), d, all)
    {
        d.redesign.view = if selected == 2 { redesign::View::Dimensions } else { redesign::View::Named };
        d.workbench.favorites = selected == 0;
        d.redesign.compact = None;
        d.reset_scroll = true;
        d.redesign.naming = None;
        d.workbench.naming_created = None;
        d.renaming = None;
        d.redesign.selected.clear();
        d.workbench.clear_tag_draft();
        d.workbench.inspected = None;
        d.workbench.pre_filter_scroll = None;
        d.workbench.restore_scroll_y = None;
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
    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.space_6, t.control_height), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let cx = snap_half(rect.center().x, ppp);
        let top = rect.top() + t.space_4;
        let bottom = rect.bottom() - t.space_4;
        ui.painter().vline(cx, top..=bottom, egui::Stroke::new(1.0, t.border));
    }
}

fn io_menu_items() -> Vec<ui_kit::Item> {
    let mut import = ui_kit::Item::action("import", tr!("parameters.redesign.import"), "import_tray");
    import.aliases.push("params:import".to_owned());
    let mut export_json = ui_kit::Item::action("export_json", tr!("parameters.redesign.export_json"), "export_tray");
    export_json.aliases.push("params:export_json".to_owned());
    let mut export_flat = ui_kit::Item::action("export_flat_json", tr!("parameters.export.flat_json"), "export_tray");
    export_flat.aliases.push("params:export_flat_json".to_owned());
    let mut export_csv = ui_kit::Item::action("export_csv", tr!("parameters.redesign.export_csv"), "export_tray");
    export_csv.aliases.push("params:export_csv".to_owned());
    let mut export_struct_csv = ui_kit::Item::action("export_structured_csv", tr!("parameters.export.structured_csv"), "export_tray");
    export_struct_csv.aliases.push("params:export_structured_csv".to_owned());
    vec![import, export_json, export_flat, export_csv, export_struct_csv]
}

fn dispatch_io_pick(app: &mut SolveApp, id: &str) {
    match id {
        "import" => import_flow::start_import(app),
        "export_json" => import_flow::start_export_json(app, None),
        "export_flat_json" => import_flow::start_export_json(app, Some(false)),
        "export_csv" => import_flow::start_export_csv(app, false),
        "export_structured_csv" => import_flow::start_export_csv(app, true),
        _ => {}
    }
}

fn show_io_dropdown(app: &mut SolveApp, ui: &mut egui::Ui, labelled: bool) {
    let t = Tokens::get();
    let label = tr!("parameters.io.menu");
    let btn = if labelled {
        let text = format!("{label} ▾");
        let _names = solidcraft_ui_text::resolved_labels();
        ui_kit::icon_label_button(ui, &text, "import_tray", true, false)
    } else {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height + t.space_8, t.control_height), egui::Sense::hover());
        let resp =
            ui.interact(rect, ui.make_persistent_id("params_io_menu_btn"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        if ui.is_rect_visible(rect) {
            let hot = resp.hovered() || ui_kit::Menu::response_is_open(&resp);
            if hot {
                ui.painter().rect_filled(rect, t.control_radius, t.hover);
            }
            let ink = if hot { t.form_ink } else { t.form_dim };
            let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_12, rect.center().y), egui::vec2(t.space_14, t.space_14));
            ui_kit::icons::paint_ink(ui.painter(), icon_rect, "import_tray", ink);
            let chevron_rect =
                egui::Rect::from_center_size(egui::pos2(rect.right() - t.space_8, rect.center().y), egui::vec2(t.space_10, t.space_10));
            ui_kit::dropdown_indicator(ui.painter(), chevron_rect, ink);
        }
        resp.backing_on_hover_text(label)
    };
    crate::scenario::publish_target("params:io:menu", btn.rect);
    let items = io_menu_items();
    let _names = solidcraft_ui_text::resolved_labels();
    if let Some(pick) = ui_kit::Menu::button_items(&btn, &items) {
        dispatch_io_pick(app, &pick.id);
    }
}

fn show_inspector_toggle(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row]) {
    let t = Tokens::get();
    let active = d.workbench.inspector_enabled;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
    if active && ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, t.control_radius, t.selected_bg);
    }
    let btn = ui_kit::icon_button_at(ui, rect, "list", tr!("parameters.inspector.toggle"));
    crate::scenario::publish_target("params:wb:inspector_toggle", btn.rect);
    if btn.clicked() {
        if d.workbench.inspector_enabled && !inspector::flush_live_drafts(app, ui.ctx(), d, all) {
            return;
        }
        d.workbench.inspector_enabled = !d.workbench.inspector_enabled;
        layout::remember_inspector_pref(ui.ctx(), d.workbench.inspector_enabled);
        if !d.workbench.inspector_enabled {
            d.workbench.clear_tag_draft();
        } else if d.workbench.inspected.is_none() {
            d.workbench.clear_tag_draft();
            d.workbench.inspected =
                d.redesign.selected.iter().next().cloned().or_else(|| all.iter().find(|r| redesign::named(r)).map(|r| r.name.clone()));
            if let Some(name) = &d.workbench.inspected {
                d.redesign.selected.insert(name.clone());
            }
        }
    }
}

fn show_overflow_menu(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, all: &[Row], include_narrow_actions: bool) {
    let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
    crate::scenario::publish_target("params:header:actions", more.rect);
    ui_kit::Container::new(ui.ctx(), ui_kit::Surface::Popup).menu(&more).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        if include_narrow_actions {
            if tab(d) == 1 {
                let create = ui_kit::button(ui, tr!("parameters.tree.new_group"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:user-group:create", create.rect);
                if create.clicked() {
                    redesign::new_group(d);
                    ui.close();
                }
            }
            let io_btn = ui_kit::button(ui, format!("{} ▸", tr!("parameters.io.menu")), ui_kit::Button::Normal);
            crate::scenario::publish_target("params:io:menu", io_btn.rect);
            let items = io_menu_items();
            let _names = solidcraft_ui_text::resolved_labels();
            if let Some(pick) = ui_kit::Menu::button_items(&io_btn, &items) {
                dispatch_io_pick(app, &pick.id);
                ui.close();
            }
            ui_kit::divider(ui, "narrow_header_actions");
        }
        if tab(d) == 1 {
            let reorder = ui_kit::checkbox(ui, tr!("parameters.tree.reorder_mode"), &mut d.workbench.reorder_mode);
            crate::scenario::publish_target("params:reorder_mode", reorder.rect);
            let expand = ui_kit::button(ui, tr!("parameters.tree.expand_all"), ui_kit::Button::Normal);
            crate::scenario::publish_target("params:tree:expand_all", expand.rect);
            if expand.clicked() {
                actions::expand_all(d);
                ui.close();
            }
            let collapse = ui_kit::button(ui, tr!("parameters.tree.collapse_all"), ui_kit::Button::Normal);
            crate::scenario::publish_target("params:tree:collapse_all", collapse.rect);
            if collapse.clicked() {
                actions::collapse_all(d);
                ui.close();
            }
            ui_kit::divider(ui, "tree_controls");
        }
        let select_all = ui_kit::button(ui, tr!("parameters.actions.select_visible"), ui_kit::Button::Normal);
        crate::scenario::publish_target("params:actions:select_visible", select_all.rect);
        if select_all.clicked() {
            let visible = d.workbench.index.visible_rows(all);
            let visible_sections = params::model::filtered_sections(&visible, d);
            d.redesign.selected.clear();
            if tab(d) == 2 {
                for name in visible_dimension_names(app, d, &visible_sections) {
                    d.redesign.selected.insert(name.to_owned());
                }
            } else {
                for band in bands(d, &visible_sections) {
                    if d.bands.get(&band.key) != Some(&false) {
                        for r in band.rows {
                            d.redesign.selected.insert(r.name.clone());
                        }
                    }
                }
            }
            ui.close();
        }
        if !d.workbench.index.doc_tags().is_empty() || !d.workbench.tag_filters.is_empty() {
            let manage_tags = ui_kit::button(ui, tr!("parameters.tags.manage"), ui_kit::Button::Normal);
            crate::scenario::publish_target("params:tags:manage_menu", manage_tags.rect);
            if manage_tags.clicked() {
                d.workbench.manage_tags_open = true;
                d.workbench.manage_tags_rename = None;
                ui.close();
            }
        }
        ui_kit::divider(ui, "view_prefs");
        let ranges = ui_kit::checkbox(ui, tr!("parameters.redesign.cell_ranges"), &mut d.redesign.ranges);
        crate::scenario::publish_target("params:cell_ranges", ranges.rect);
        if ranges.changed() {
            d.forget_grids(ui.ctx());
        }
        let show_comments = ui_kit::checkbox(ui, tr!("parameters.view.show_comments"), &mut d.workbench.show_comments_col);
        crate::scenario::publish_target("params:show_comments", show_comments.rect);
        group_checkbox(app, ui);
        let restore = ui_kit::button(ui, tr!("parameters.view.restore_size"), ui_kit::Button::Normal);
        crate::scenario::publish_target("params:view:restore_size", restore.rect);
        if restore.clicked() {
            d.workbench.restore_default_size = true;
            ui.close();
        }
        if d.redesign.selected.len() >= 2 {
            ui_kit::divider(ui, "bulk_naming");
            let selected_rows: Vec<_> = all.iter().filter(|r| d.redesign.selected.contains(&r.name)).collect();
            redesign::name_prefix(app, ui, d, &selected_rows);
            ui_kit::divider(ui, "bulk_tags");
            tags_ui::bulk_tag_controls(app, ui, d, &selected_rows);
        }
    });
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
    let tier = layout::resolve_tier(avail, d.workbench.tier);
    d.workbench.tier = Some(tier);
    let narrow_tier = tier == LayoutTier::Narrow;
    let natural_page_width = pages.width(ui);
    let show_new_group = tab(d) == 1 && !narrow_tier;
    let new_group_labelled = avail >= 740.0;
    let io_labelled = avail >= 1060.0;
    let new_group_w = if !show_new_group {
        0.0
    } else if new_group_labelled {
        ui_kit::icon_label_width(ui, tr!("parameters.tree.new_group"), Some("plus"), false) + t.space_8
    } else {
        t.control_height + t.space_6
    };
    let io_w = if narrow_tier {
        0.0
    } else if io_labelled {
        let lbl = format!("{} ▾", tr!("parameters.io.menu"));
        ui_kit::icon_label_width(ui, &lbl, Some("import_tray"), false) + t.space_6
    } else {
        t.control_height + t.space_12
    };
    let right_tools_w = io_w + t.control_height + t.form_close_size + t.space_6 * 4.0;
    let inline_search_space = avail - natural_page_width - new_group_w - right_tools_w - t.space_12;
    let split_search_row = narrow_tier || inline_search_space < 168.0;

    // Report a bounded header width so the dialog opens strictly at <= 880 pt (<= 900 pt ceiling).
    d.redesign.header_width = (DEFAULT_WIDTH - t.space_12 * 2.0 - t.space_16).max(t.form_card_width * 2.0);

    let changed = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_4;
            let page_w = natural_page_width.min((avail - t.control_height - t.form_close_size - t.space_16).max(160.0));
            let changed = ui.allocate_ui(egui::vec2(page_w, t.control_height + t.space_2), |ui| pages.show(ui, selected)).inner;
            if let Some(groups_rect) = crate::scenario::rect_of("params:view:groups") {
                crate::scenario::publish_target("params:view:named", groups_rect);
            }

            if show_new_group {
                vertical_divider(ui);
                let create = if new_group_labelled {
                    ui_kit::icon_label_button(ui, tr!("parameters.tree.new_group"), "plus", true, false)
                } else {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
                    ui_kit::icon_button_at(ui, rect, "plus", tr!("parameters.tree.new_group"))
                };
                crate::scenario::publish_target("params:user-group:create", create.rect);
                if create.clicked() {
                    redesign::new_group(d);
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = t.space_4;
                show_overflow_menu(app, ui, d, all, narrow_tier);
                show_inspector_toggle(app, ui, d, all);
                if !narrow_tier {
                    show_io_dropdown(app, ui, io_labelled);
                }
                if !split_search_row {
                    let search_w = (ui.available_width() - t.space_6).clamp(160.0, 420.0);
                    search_bar::show(ui, d, search_w);
                }
            });
            changed
        })
        .inner;

    if split_search_row {
        search_bar::show(ui, d, ui.available_width());
    }
    changed
}

pub(in crate::params_dialog) fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, sections: &Sections<'_>, floor: f32, all: &[Row]) {
    let t = Tokens::get();
    search_bar::active_filter_strip(ui, d);

    let filtered = d.workbench.filtered(&d.filter);
    if tab(d) == 1 {
        if filtered && d.workbench.unfiltered.is_none() {
            d.workbench.unfiltered = Some(d.bands.clone());
            d.workbench.pre_filter_scroll = Some(d.workbench.last_scroll_y);
            d.bands.insert("user".to_owned(), true);
            for group in &d.user_groups {
                d.bands.insert(format!("user-group:{}", group.id), true);
            }
        } else if !filtered && let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
            if let Some(prev_y) = d.workbench.pre_filter_scroll.take() {
                d.workbench.restore_scroll_y = Some(prev_y);
                d.reset_scroll = false;
            }
        }
    }

    let all_is_fresh = d.listed.as_ref().is_some_and(|((_, rev), _)| *rev == app.session.model_revision());
    if all_is_fresh && (!d.redesign.selected.is_empty() || d.workbench.inspected.is_some()) {
        let visible_names: HashSet<&str> = if tab(d) == 2 {
            visible_dimension_names(app, d, sections)
        } else {
            bands(d, sections)
                .into_iter()
                .filter(|b| d.bands.get(&b.key) != Some(&false))
                .flat_map(|b| b.rows.into_iter().map(|r| r.name.as_str()))
                .collect()
        };
        d.redesign.selected.retain(|s| visible_names.contains(s.as_str()));
        if d.workbench.inspected.as_ref().is_some_and(|n| !d.redesign.selected.contains(n)) {
            d.workbench.clear_tag_draft();
            d.workbench.inspected = None;
        }
    }

    let has_compact_fav_toggle =
        d.redesign.view == redesign::View::Named && (d.workbench.favorites || all.iter().any(|r| redesign::named(r) && r.favorite));
    let error_rows = all.iter().filter(|r| r.error.is_some()).count();
    let bottom_chrome = (if has_compact_fav_toggle { t.control_height + t.space_8 } else { 0.0 })
        + (error_rows.min(3) as f32 * (t.font_body + t.space_8))
        + (if d.redesign.toast.is_some() { t.control_height + t.space_4 } else { 0.0 });
    let avail_w = (ui.available_width().min((ui.clip_rect().right() - ui.cursor().left() - t.space_12).max(240.0)) - 2.0).max(240.0);
    let avail_h = (ui.clip_rect().bottom() - ui.cursor().top() - t.space_12 - bottom_chrome).max(t.control_height * 5.0);
    let tier = layout::resolve_tier(avail_w, d.workbench.tier);
    d.workbench.tier = Some(tier);

    // Narrow layout defaults to a collapsed inspector on first open unless user explicitly enabled it.
    if !d.workbench.inspector_initialized {
        d.workbench.inspector_initialized = true;
        if let Some(pref) = layout::remembered_inspector_pref(ui.ctx()) {
            d.workbench.inspector_enabled = pref;
        } else if tier == LayoutTier::Narrow {
            d.workbench.inspector_enabled = false;
        }
    }

    let inspected = d
        .workbench
        .inspected
        .as_ref()
        .filter(|_| d.workbench.inspector_enabled && d.redesign.compact.is_none() && !d.redesign.ranges)
        .and_then(|n| all.iter().find(|r| r.name == *n));

    let custom_right = layout::persisted_right_width(ui.ctx());
    let custom_bottom = layout::persisted_bottom_height(ui.ctx());
    let plan = layout::compute_layout(avail_w, avail_h, inspected.is_some(), d.workbench.tier, custom_right, custom_bottom);
    d.workbench.tier = Some(plan.tier);
    d.workbench.dock = plan.dock;

    match plan.dock {
        InspectorDock::Right => {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                show_table_pane(app, ui, d, sections, floor, all, egui::vec2(plan.table_width, plan.table_height));
                layout::vertical_splitter(ui, plan.table_height, plan.inspector_width, avail_w);
                if let Some(row) = inspected {
                    inspector::show(app, ui, d, row, all, InspectorDock::Right, egui::vec2(plan.inspector_width, plan.inspector_height));
                }
            });
        }
        InspectorDock::Bottom => {
            show_table_pane(app, ui, d, sections, floor, all, egui::vec2(plan.table_width, plan.table_height));
            layout::horizontal_splitter(ui, plan.table_width, plan.inspector_height, avail_h);
            if let Some(row) = inspected {
                inspector::show(app, ui, d, row, all, InspectorDock::Bottom, egui::vec2(plan.inspector_width, plan.inspector_height));
            }
        }
        InspectorDock::Hidden => {
            d.workbench.slider = None;
            // Render directly inside the Panel's single vertical ScrollArea (zero nested scrollbars).
            // When search just cleared and queued `restore_scroll_y`, request one follow-up frame so
            // `Panel` applies the saved offset against the restored unfiltered content height.
            if d.workbench.restore_scroll_y.is_some() {
                ui.ctx().request_repaint();
            }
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
        let scroll = if let Some(y) = d.workbench.restore_scroll_y.take() {
            scroll.vertical_scroll_offset(y)
        } else if d.reset_scroll {
            scroll.vertical_scroll_offset(0.0)
        } else {
            scroll
        };
        let output = scroll.show(ui, |ui| {
            ui.set_max_width(size.x);
            table(app, ui, d, sections, floor, all);
        });
        d.workbench.last_scroll_y = output.state.clamped_offset().y;
        crate::scenario::publish_rect("params:wb:sheet", output.inner_rect);
    });
}

/// Snap a logical coordinate onto a physical pixel center so `1–1.25 pt` strokes never blur.
fn snap_half(v: f32, ppp: f32) -> f32 {
    ((v * ppp).floor() + 0.5) / ppp
}

/// Paint the leftmost 6-dot `⋮⋮` drag grip anchored to `table_left` (DPI-snapped & aligned across
/// group headers and parameter rows).
pub(in crate::params_dialog) fn paint_drag_grip(painter: &egui::Painter, table_left: f32, mid_y: f32, ppp: f32, color: egui::Color32) {
    let x0 = snap_half(table_left + 4.5, ppp);
    let x1 = snap_half(table_left + 7.5, ppp);
    for dy in [-3.6_f32, 0.0, 3.6] {
        let py = snap_half(mid_y + dy, ppp);
        painter.circle_filled(egui::pos2(x0, py), 1.2, color);
        painter.circle_filled(egui::pos2(x1, py), 1.2, color);
    }
}

/// Fixed leading star-control slot width inside hierarchical tree parameter rows (`18.0 pt`),
/// keeping parameter labels invariant across hover, selection, and favourite states.
pub(in crate::params_dialog) const TREE_STAR_SLOT: f32 = 18.0;

/// Paint crisp half-pixel snapped tree connector guide lines (`│`, `├─`, `└─`) on a committed
/// parameter row via the shared `ui_kit::paint_tree_connector` primitive, aligned to `0.0 pt`
/// beneath the parent folder's disclosure chevron.
pub(in crate::params_dialog) fn paint_row_tree_lines(
    ui: &egui::Ui,
    row_rect: egui::Rect,
    meta: &BandTreeMeta,
    is_last_row_in_band: bool,
    has_draft_below: bool,
) {
    let t = Tokens::get();
    let table_left = row_rect.left() - t.space_4;
    let spec = ui_kit::TreeRowSpec {
        depth: meta.depth,
        ancestor_continuing: &meta.ancestor_continuing,
        is_last_child: is_last_row_in_band && !has_draft_below,
        has_child_below: meta.has_child_band_below || has_draft_below,
        state: ui_kit::TreeRowState::Committed,
        connector_style: None,
        leading_slot_width: Some(TREE_STAR_SLOT),
    };
    let _ = ui_kit::paint_tree_connector(ui, table_left, row_rect, &spec);
}

/// Paint a calm dotted tree connector (`TreeRowState::Draft`) for an uncommitted inline draft
/// parameter row while keeping ancestor continuation trunks (`0..depth`) solid.
pub(in crate::params_dialog) fn paint_draft_tree_lines(ui: &egui::Ui, row_rect: egui::Rect, meta: &BandTreeMeta) {
    let t = Tokens::get();
    let table_left = row_rect.left() - t.space_4;
    let spec = ui_kit::TreeRowSpec {
        depth: meta.depth,
        ancestor_continuing: &meta.ancestor_continuing,
        is_last_child: !meta.has_child_band_below,
        has_child_below: meta.has_child_band_below,
        state: ui_kit::TreeRowState::Draft,
        connector_style: None,
        leading_slot_width: Some(TREE_STAR_SLOT),
    };
    let _ = ui_kit::paint_tree_connector(ui, table_left, row_rect, &spec);
}

/// Paint the continuous full-height vertical divider separating the left Tree/`Name` pane from
/// the right Data columns (`Expression | Value | Unit | Used by | …`), strictly bounded inside
/// the actual drawn table card rect (`table_rect`).
pub(in crate::params_dialog) fn paint_name_expr_divider(ui: &egui::Ui, table_rect: egui::Rect) {
    let Some(expr_col) = crate::scenario::rect_of("dialog:column:parameters:Expression") else { return };
    let t = Tokens::get();
    // `ui_kit::table_custom` wraps its `CardSurface` in `outer_margin(t.space_12)`; shrink to the
    // drawn card bounds so the vertical divider never overhangs past the rounded table border.
    let bounds = table_rect.shrink(t.space_12).intersect(ui.clip_rect());
    if !bounds.is_positive() {
        return;
    }
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let divider_x = snap_half(expr_col.left() - t.space_4, ppp);
    if divider_x <= bounds.left() + 8.0 || divider_x >= bounds.right() - 8.0 {
        return;
    }
    let top = (bounds.top() + 1.0).min(bounds.bottom());
    let bottom = (bounds.bottom() - 1.0).max(top);
    let stroke = egui::Stroke::new(1.0, t.form_dim.gamma_multiply(0.45));
    ui.painter().with_clip_rect(bounds).vline(divider_x, top..=bottom, stroke);
}

/// Open the inline blank draft row under `group` (`None` for Ungrouped), refusing cleanly and
/// auto-expanding collapsed draft ancestors if an unfinished draft exists in another group.
pub(in crate::params_dialog) fn begin_inline_add_in_group(app: &mut SolveApp, d: &mut ParamsDialog, group: Option<u64>) {
    let missing = d.new_group.is_some_and(|id| app.session.doc.user_parameter_groups.group(id).is_err());
    if d.adding && d.new_group != group && !missing && has_draft(d) {
        d.workbench.clear_filters(&mut d.filter);
        if let Some(previous) = d.workbench.unfiltered.take() {
            d.bands = previous;
        }
        actions::reveal_group(d, d.new_group);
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
    let Some(drag_row) = d.listed.as_ref().and_then(|(_, rows)| rows.iter().find(|r| r.name == drag.name)).cloned() else {
        return;
    };
    let Some((command, params)) = move_param_command(d, &drag_row, target_group) else {
        return;
    };
    let t = Tokens::get();
    let rect = response.rect.shrink2(egui::vec2(2.0, 1.0));
    ui.painter().rect_filled(rect, t.radius_sm, t.selected_bg.gamma_multiply(0.65));
    ui.painter().rect_stroke(rect, t.radius_sm, egui::Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
    if ui.input(|i| i.pointer.primary_released()) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        d.group_action = Some((command, params));
    }
}

/// Adaptive presentation of the right-aligned contextual `+ Add Parameter` action on group headers.
#[derive(Clone, Copy)]
enum HeaderAddStyle {
    Full,
    Compact,
    IconOnly,
}

fn header_add_style(avail_w: f32) -> HeaderAddStyle {
    if avail_w >= 560.0 {
        HeaderAddStyle::Full
    } else if avail_w >= 430.0 {
        HeaderAddStyle::Compact
    } else {
        HeaderAddStyle::IconOnly
    }
}

fn header_add_button_width(ui: &egui::Ui, style: HeaderAddStyle) -> f32 {
    let t = Tokens::get();
    match style {
        HeaderAddStyle::Full => {
            let label = tr!("parameters.tree.add_parameter");
            let text_w = ui.painter().layout_no_wrap(label.to_owned(), egui::FontId::proportional(t.font_body), t.form_dim).size().x;
            text_w + t.space_12 + t.space_16 + t.space_6
        }
        HeaderAddStyle::Compact => {
            let label = tr!("parameters.tree.add_short");
            let text_w = ui.painter().layout_no_wrap(label.to_owned(), egui::FontId::proportional(t.font_body), t.form_dim).size().x;
            text_w + t.space_12 + t.space_16 + t.space_6
        }
        HeaderAddStyle::IconOnly => (t.control_height - t.space_2).max(22.0),
    }
}

fn draw_header_add_button(ui: &mut egui::Ui, style: HeaderAddStyle, width: f32, salt: &str) -> egui::Response {
    let t = Tokens::get();
    let h = (t.control_height - t.space_2).max(22.0);
    let tip = tr!("parameters.tree.add_in_group");
    match style {
        HeaderAddStyle::IconOnly => {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(h, h), egui::Sense::hover());
            ui_kit::icon_button_at(ui, rect, "plus", tip)
        }
        HeaderAddStyle::Full | HeaderAddStyle::Compact => {
            let label = match style {
                HeaderAddStyle::Full => tr!("parameters.tree.add_parameter"),
                HeaderAddStyle::Compact => tr!("parameters.tree.add_short"),
                HeaderAddStyle::IconOnly => "",
            };
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::hover());
            let resp = ui
                .interact(rect, ui.make_persistent_id(("group_add_btn", salt)), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if ui.is_rect_visible(rect) {
                let hot = resp.hovered() || resp.has_focus();
                if hot {
                    ui.painter().rect_filled(rect, t.control_radius, t.hover);
                }
                let ink = if hot { t.form_ink } else { t.form_dim };
                let icon_rect =
                    egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_10, rect.center().y), egui::vec2(t.space_12, t.space_12));
                ui_kit::icons::paint_ink(ui.painter(), icon_rect, "plus", ink);
                let ppp = ui.ctx().pixels_per_point().max(0.5);
                let galley = ui.painter().layout_no_wrap(label.to_owned(), egui::FontId::proportional(t.font_body), ink);
                let rise = egui::galley_cap_ink_rise(ui.painter(), &galley);
                let center_y = rect.center().y;
                let half_h = galley.size().y * 0.5;
                let y = ((center_y - half_h - rise) * ppp).round() / ppp;
                let text_pos = egui::pos2(icon_rect.right() + t.space_4, y);
                ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(text_pos, galley, ink);
                if resp.has_focus() {
                    ui.painter().rect_stroke(rect, t.control_radius, egui::Stroke::new(1.5, t.form_primary), egui::StrokeKind::Inside);
                }
            }
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            resp.backing_on_hover_text(tip)
        }
    }
}

fn group_stats_tooltip(title: &str, total_count: usize, direct_count: usize, formulas: usize, subgroup_count: usize) -> String {
    let mut parts = vec![title.to_owned()];
    if subgroup_count > 0 && direct_count > 0 && direct_count < total_count {
        let total = total_count.to_string();
        let direct = direct_count.to_string();
        parts.push(tr!("parameters.sheet.group_count_direct", total = &total, direct = &direct));
    } else {
        parts.push(format!("{total_count} {}", tr!("parameters.sheet.all").to_lowercase()));
    }
    if formulas > 0 {
        parts.push(format!("{formulas} {}", tr!("parameters.sheet.formulas").to_lowercase()));
    }
    if subgroup_count > 0 {
        parts.push(format!("{subgroup_count} {}", tr!("parameters.sheet.groups").to_lowercase()));
    }
    parts.join(" · ")
}

/// Draw the `Ungrouped` folder row using `table.tree_group` with count pill,
/// group-stats tooltip, drop-to-ungroup, and right-aligned `+ Add Parameter`.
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
    let style = header_add_style(ui.available_width());
    let add_w = header_add_button_width(ui, style);
    let trail_w = add_w + t.space_6;
    let formulas = rows.iter().filter(|r| matches!(row_kind(r), super::model::RowKind::Formula | super::model::RowKind::TextFormula)).count();
    let tip = group_stats_tooltip(label, rows.len(), rows.len(), formulas, 0);

    let response = table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: "user",
            label,
            count: rows.len(),
            show_count: true,
            depth: 0,
            continuing_levels: &[],
            icon: "folder",
            colour_bar: None,
            preserve_case: true,
            trailing_width: trail_w,
            tip: Some(&tip),
        },
        &mut open,
        |ui| {
            let add_btn = draw_header_add_button(ui, style, add_w, "user");
            crate::scenario::publish_target("dialog:table:user:add", add_btn.rect);
            crate::scenario::publish_target("dialog:table:parameters:add", add_btn.rect);
            if add_btn.clicked() {
                add_clicked = true;
            }
        },
    );
    d.bands.insert("user".to_owned(), open);

    // Allow dropping any dragged parameter onto `Ungrouped` to unassign its group.
    handle_parameter_drop_on_group(ui, d, &response, None);

    if add_clicked {
        begin_inline_add_in_group(app, d, None);
    }

    (response, open)
}

/// Draw a user group folder band inside `ui_kit::Table` using `tree_group`, with hover/focus/
/// reorder-mode `⋮⋮` drag grip, folder icon, recursive count pill, stats tooltip,
/// right-aligned `+ Add Parameter` and `…` buttons, context menu, parameter drop highlight,
/// sibling drag-to-reorder (`parameters.group.reorder`), and drag-to-reparent.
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
    let subgroup_count = d.user_groups.iter().filter(|g| g.parent == Some(id)).count();
    let path_title = d.group_paths.get(&id).map_or(label, String::as_str);
    let total_count = meta.recursive_count;
    let tip = group_stats_tooltip(path_title, total_count, rows.len(), meta.recursive_formulas, subgroup_count);
    let mut open = *d.bands.entry(salt.to_owned()).or_insert(true);
    let mut quick_add_clicked = false;
    let mut menu_btn_response: Option<egui::Response> = None;
    let style = header_add_style(ui.available_width());
    let add_w = header_add_button_width(ui, style);
    let trail_w = t.control_height + add_w + t.space_10;

    let response = table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: salt,
            label,
            count: total_count,
            show_count: true,
            depth: meta.depth,
            continuing_levels: &meta.ancestor_continuing,
            icon: "folder",
            colour_bar: None,
            preserve_case: true,
            trailing_width: trail_w,
            tip: Some(&tip),
        },
        &mut open,
        |ui| {
            let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
            crate::scenario::publish_target(&format!("params:group:menu:{id}"), more.rect);
            menu_btn_response = Some(more);

            let add_btn = draw_header_add_button(ui, style, add_w, salt);
            crate::scenario::publish_target(&format!("params:group:quick_add:{id}"), add_btn.rect);
            crate::scenario::publish_target(&format!("dialog:table:user-group:{id}:add"), add_btn.rect);
            if add_btn.clicked() {
                quick_add_clicked = true;
            }
        },
    );
    d.bands.insert(salt.to_owned(), open);
    crate::scenario::publish_handle(&format!("params:user-group:{id}"), response.rect.center());

    // Reveal the leftmost 6-dot `⋮⋮` drag grip ONLY on hover, focus, active group drag, or Reorder mode.
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(response.rect));
    let show_grip =
        response.hovered() || response.has_focus() || d.workbench.reorder_mode || egui::DragAndDrop::has_payload_of_type::<GroupDrag>(ui.ctx());
    if show_grip {
        let grip_color = if response.hovered() || response.has_focus() { t.form_ink } else { t.text_dim };
        paint_drag_grip(&painter, response.rect.left(), response.rect.center().y, ppp, grip_color);
    }

    // Allow dropping any dragged parameter onto this group header (`parameters.group.assign` / atomic rename).
    handle_parameter_drop_on_group(ui, d, &response, Some(id));

    // Group drag-to-reorder (top/bottom 28% of sibling) and drag-to-reparent (middle of compatible group).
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

    let has_children = d.user_groups.iter().any(|g| g.parent == Some(id));
    let has_namespace_members =
        current.namespace && d.listed.as_ref().is_some_and(|(_, all)| all.iter().any(|r| r.source == "user" && r.user_group == Some(id)));
    let mut delete_item = ui_kit::Item::action("delete", tr!("cmd.parameters.group.delete"), "delete").on_if(!has_children && !has_namespace_members);
    if has_children {
        delete_item.tip = Some(tr!("parameters.tree.delete_blocked_children").to_owned());
    } else if has_namespace_members {
        delete_item.tip = Some(tr!("parameters.tree.delete_blocked_namespace").to_owned());
    }

    let items = [
        ui_kit::Item::action("add_param", tr!("parameters.tree.add_in_group"), "plus"),
        ui_kit::Item::action("child", tr!("parameters.hierarchy.child"), "folder"),
        ui_kit::Item::action("focus", tr!("parameters.tree.focus_group"), "list"),
        ui_kit::Item::action("rename", tr!("cmd.parameters.group.rename"), "rename"),
        ui_kit::Item::submenu("parent", tr!("parameters.hierarchy.move"), "folder", places),
        move_up,
        move_down,
        delete_item,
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
