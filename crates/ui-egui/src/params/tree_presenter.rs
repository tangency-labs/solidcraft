//! Option A Refined — Unified Single-Header Tree-Table Presenter + Responsive Inspector host.
//!
//! All group framing lives cleanly inside this module so an alternate Tabbed or Card group
//! presenter can swap here without touching view-model caching, tags, editing, autocomplete,
//! interchange, or the shared contextual inspector.

use std::collections::HashSet;

use serde_json::json;
use solidcraft_theme::Tokens;

use super::super::*;
use super::layout::{self, DEFAULT_WIDTH, InspectorDock, TYPE_FILTER_WIDTH};
use super::model::{FilterChip, Scope, tab};
use super::{actions, import_flow, inspector, tags_ui};

/// Drag payload for reordering sibling user parameter groups via `parameters.group.reorder`.
#[derive(Clone, Debug)]
struct GroupDrag {
    id: u64,
    parent: Option<u64>,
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
        let text = format!("{text} ({count})");
        let mut item = ui_kit::Item::action(&format!("chip:{key}"), &text, "");
        item.checked = Some(d.workbench.chip == *chip);
        item.radio = true;
        if *chip == d.workbench.chip {
            label = if *chip == FilterChip::All { tr!("Type").to_owned() } else { text };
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
    let tags_w = if has_tags { 82.0 } else { 0.0 };
    let search_target = if narrow { t.space_24 * 5.0 + t.space_10 } else { t.space_24 * 6.5 };
    let extra_tools = t.control_height * 2.0 + t.form_close_size + TYPE_FILTER_WIDTH + tags_w + t.space_6 * 9.0;
    let stacked = natural_page_width + search_target + actions_width + extra_tools > avail;

    // Report a bounded header width so the dialog opens strictly at <= 880 pt (<= 900 pt ceiling).
    d.redesign.header_width = (DEFAULT_WIDTH - t.space_12 * 2.0 - t.space_16).max(t.form_card_width * 2.0);

    let mut changed = false;
    let mut pages = Some(pages);
    if stacked && let Some(switch) = pages.take() {
        changed = switch.show(ui, selected);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_6;
        if let Some(switch) = pages {
            changed = ui.allocate_ui(egui::vec2(natural_page_width, t.control_height + t.space_2), |ui| switch.show(ui, selected)).inner;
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
            // [Search] [Type ▾] [Tags ▾] [Inspector] [Import] [Export CSV] [Export JSON]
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

pub(in crate::params_dialog) fn body(app: &mut SolveApp, ui: &mut egui::Ui, d: &mut ParamsDialog, sections: &Sections<'_>, floor: f32, all: &[Row]) {
    let t = Tokens::get();
    let group_view = tab(d) == 1;
    if group_view {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = t.space_6;
            let create = ui_kit::icon_label_button(ui, tr!("cmd.parameters.group.create"), "folder", true, false);
            crate::scenario::publish_target("params:user-group:create", create.rect);
            if create.clicked() {
                redesign::new_group(d);
            }
            let add = ui_kit::icon_label_button(ui, tr!("ui.add_parameter"), "plus", true, false);
            crate::scenario::publish_target("params:wb:add_scoped", add.rect);
            if add.clicked() && redesign::finish_view_edit(app, ui.ctx(), d, all) {
                let target = if let Scope::Group(id) = d.workbench.scope { Some(id) } else { None };
                actions::quick_add(app, d, target);
            }
            if !d.user_groups.is_empty() {
                let exp = ui_kit::button(ui, tr!("parameters.tree.expand_all"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:tree:expand_all", exp.rect);
                if exp.clicked() {
                    actions::expand_all(d);
                }
                let col = ui_kit::button(ui, tr!("parameters.tree.collapse_all"), ui_kit::Button::Normal);
                crate::scenario::publish_target("params:tree:collapse_all", col.rect);
                if col.clicked() {
                    actions::collapse_all(d);
                }
            }
            // Active Focus Group breadcrumb chip (Option B drill-down without tab overflow).
            if let Scope::Group(id) = d.workbench.scope {
                let path = d.group_paths.get(&id).map_or("", String::as_str);
                let _names = solidcraft_ui_text::resolved_labels();
                let crumb =
                    ui_kit::button(ui, &format!("{path}. ×"), ui_kit::Button::Normal).backing_on_hover_text(tr!("parameters.tree.clear_focus"));
                crate::scenario::publish_target("params:tree:focus_clear", crumb.rect);
                if crumb.clicked() {
                    actions::select_scope(d, Scope::All);
                }
            }
        });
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
    let avail_w = ui.available_width().min((ui.clip_rect().right() - ui.cursor().left() - t.space_12).max(240.0));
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

/// Draw a user group band inside `ui_kit::Table` using `tree_group`, with tree connector lines,
/// namespace colour bar, inline `+` and `…` buttons, context menu, and sibling drag-to-reorder.
pub(in crate::params_dialog) fn draw_user_group_band(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    table: &mut ui_kit::Table<'_>,
    d: &mut ParamsDialog,
    salt: &str,
    label: &str,
    rows: &[&Row],
    depth: usize,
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
    let trail_w = t.control_height * 2.0 + t.space_4;

    let response = table.tree_group(
        ui,
        ui_kit::TreeBand {
            key: salt,
            label,
            count: rows.len(),
            depth,
            icon: "folder",
            colour_bar: is_namespace.then_some(t.form_primary),
            preserve_case: true,
            trailing_width: trail_w,
            tip: tip.as_deref(),
        },
        &mut open,
        |ui| {
            let more = ui_kit::compact_button(ui, "…", tr!("parameters.redesign.actions"), true, false);
            crate::scenario::publish_target(&format!("params:group:menu:{id}"), more.rect);
            menu_btn_response = Some(more);

            let (add_rect, _) = ui.allocate_exact_size(egui::vec2(t.control_height, t.control_height), egui::Sense::hover());
            let add_btn = ui_kit::icon_button_at(ui, add_rect, "plus", tr!("parameters.tree.add_in_group"));
            crate::scenario::publish_target(&format!("params:group:quick_add:{id}"), add_btn.rect);
            if add_btn.clicked() {
                quick_add_clicked = true;
            }
        },
    );
    d.bands.insert(salt.to_owned(), open);
    crate::scenario::publish_handle(&format!("params:user-group:{id}"), response.rect.center());

    // Sibling drag-to-reorder (`parameters.group.reorder`).
    let siblings: Vec<u64> = d.user_groups.iter().filter(|g| g.parent == parent_id).map(|g| g.id).collect();
    if siblings.len() > 1 {
        if response.drag_started_by(egui::PointerButton::Primary) {
            response.dnd_set_drag_payload(GroupDrag { id, parent: parent_id });
        }
        if response.container_contains_pointer()
            && let Some(drag) = egui::DragAndDrop::payload::<GroupDrag>(ui.ctx())
            && drag.parent == parent_id
            && drag.id != id
            && let Some(at) = ui.ctx().pointer_interact_pos()
        {
            let before = at.y < response.rect.center().y;
            let y = if before { response.rect.top() } else { response.rect.bottom() };
            ui.painter().hline(response.rect.x_range(), y, egui::Stroke::new(2.0, t.accent));
            if ui.input(|i| i.pointer.primary_released()) {
                egui::DragAndDrop::clear_payload(ui.ctx());
                let side = if before { "before" } else { "after" };
                d.group_action = Some(("parameters.group.reorder", json!({"group": drag.id, side: id})));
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
        actions::quick_add(app, d, Some(id));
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
