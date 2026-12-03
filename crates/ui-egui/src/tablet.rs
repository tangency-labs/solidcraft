//! Touch-sized SolidCraft application controls. The shared ribbon, commands and
//! navigation bar keep the same tools and lifecycles as the desktop workspace.

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Container, Item, MenuItem, Surface};
use egui::{Rect, Sense, pos2, vec2};
use solidcraft_theme::Tokens;

/// Application controls remain available on Home and in every workspace.
pub(crate) fn chrome(app: &SolveApp) -> bool {
    app.preferences.tablet_layout && !app.embedded && !app.embed_editor
}

fn target() -> f32 {
    Tokens::get().space_24 * 2.0
}

fn header_icon(ui: &mut egui::Ui, rect: Rect, id: &str, icon: &str, label: &str, enabled: bool) -> egui::Response {
    let response = ui.push_id(id, |ui| ui.add_enabled_ui(enabled, |ui| ui_kit::icon_button_at(ui, rect, icon, label)).inner).inner;
    crate::scenario::publish_target(&format!("tablet:header:{id}"), rect);
    crate::scenario::publish_target(&format!("appbar:{id}"), rect);
    response
}

fn mode_tip(app: &SolveApp) -> &'static str {
    if crate::pencil::finger_uses_tool(app) {
        tr!(app, "ui.tablet.sketch_touch_tip")
    } else if app.preferences.pencil_mode {
        if crate::navigation_bar_view::canvas_caps(app).orbit { tr!(app, "ui.tablet.pencil_tip") } else { tr!(app, "ui.tablet.pencil_flat_tip") }
    } else {
        tr!(app, "ui.tablet.finger_tip")
    }
}

/// A touch-sized header, using the same file actions and document switching as desktop.
pub(crate) fn app_bar(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    // A previous desktop ribbon must not leave a closed search field over this header.
    ui.ctx().data_mut(|data| data.remove::<Rect>(egui::Id::unique("sc_ribbon_search")));
    let host = Container::new(ui.ctx(), Surface::ApplicationBar);
    let panel = host.edge("sc_tablet_appbar", ui_kit::Edge::Top).exact_size(target() + t.space_8 * 2.0).show_separator_line(false);
    host.show_edge(ui, panel, host.edge_frame(t.app_bar), |ui| {
        let rect = ui.max_rect().shrink2(vec2(t.space_8, t.space_8));
        crate::scenario::publish_rect("tablet:header", rect);
        let idle = !app.file_load_holds();
        let shown = crate::toolbar::design_shown(app) && idle;
        // Keep the SolidCraft mark and five essential targets even in a 320 pt window.
        // Save and history move into their existing menus before any target gets smaller.
        let brand_name_width = ui.painter().layout_no_wrap("SolidCraft".into(), ui_kit::type_face::semibold(t.font_heading), t.app_bar_text).size().x;
        let full_brand_width = t.space_24 + t.space_12 + brand_name_width;
        let named_brand = rect.width() >= full_brand_width + target() * 8.0 + t.space_4 * 8.0;
        let brand_width = if named_brand { full_brand_width } else { t.space_24 + t.space_8 };
        let brand = Rect::from_min_size(rect.min, vec2(brand_width, target()));
        crate::app_bar::paint_brand(ui.painter(), brand, &solidcraft_look::glyphs::brand_mark, named_brand.then_some("SolidCraft"));
        crate::scenario::publish_rect("tablet:brand", brand);
        let available = rect.width() - brand_width - t.space_4;
        let save = available >= target() * 6.0 + t.space_4 * 5.0;
        let history = crate::toolbar::design_shown(app);
        let history_in_header = history && available >= target() * 8.0 + t.space_4 * 7.0;
        let leading = 2 + usize::from(save) + if history_in_header { 2 } else { 0 };
        let minimum = target() * (leading + 3) as f32 + t.space_4 * (leading + 2) as f32;
        let labeled_mode = available >= minimum + target() + t.space_16;
        let mode_width = if labeled_mode { target() * 2.0 + t.space_16 } else { target() };
        let left = brand.right() + t.space_4;
        let button = |index: f32| Rect::from_min_size(pos2(left + index * (target() + t.space_4), rect.top()), vec2(target(), target()));
        if header_icon(ui, button(0.0), "home", "home", tr!(app, "ui.start_page"), idle).clicked() {
            app.home.show(app.session.revision);
        }
        let file = header_icon(ui, button(1.0), "file", "open", tr!(app, "ui.file"), idle);
        ui.ctx().data_mut(|data| {
            data.insert_temp(egui::Id::unique("sc_file_menu_x"), file.rect.left());
            data.insert_temp(egui::Id::unique("sc_file_menu_anchor"), file.rect);
        });
        if file.clicked() {
            app.ui.palette_open = false;
            app.plugin_menu.open = false;
            let pass = ui.ctx().cumulative_pass_nr();
            ui.ctx().data_mut(|data| {
                let id = egui::Id::unique("sc_file_menu");
                let open = data.get_temp::<bool>(id).unwrap_or(false);
                data.insert_temp(id, !open);
                data.insert_temp(egui::Id::unique("sc_file_menu_opened"), pass);
            });
        }
        if save && header_icon(ui, button(2.0), "save", "save", tr!(app, "ui.save"), shown).clicked() {
            crate::toolbar::save(app);
        }
        // All design workspaces use the same history actions as the desktop application bar.
        if history_in_header {
            for (index, (id, label, action)) in
                [("undo", tr!(app, "ui.undo"), crate::toolbar::FileAction::Undo), ("redo", tr!(app, "ui.redo"), crate::toolbar::FileAction::Redo)]
                    .into_iter()
                    .enumerate()
            {
                let at = button((2 + usize::from(save) + index) as f32);
                if header_icon(ui, at, id, id, label, action.enabled(app)).clicked() {
                    action.run(app);
                }
            }
        }
        let settings = Rect::from_min_size(pos2(rect.right() - target(), rect.top()), vec2(target(), target()));
        let response = header_icon(ui, settings, "settings", "settings", tr!(app, "ui.preferences"), idle);
        crate::scenario::publish_target("titlebar:preferences", settings);
        if response.clicked() {
            crate::prefs::open_at(app, 0);
        }
        let mode = Rect::from_min_max(pos2(settings.left() - t.space_4 - mode_width, rect.top()), pos2(settings.left() - t.space_4, rect.bottom()));
        let label = if app.preferences.pencil_mode { tr!(app, "ui.tablet.pencil") } else { tr!(app, "ui.tablet.finger") };
        let mut item = action_item("input_mode", label, if app.preferences.pencil_mode { "edit" } else { "pan" }, idle);
        item.tip = Some(mode_tip(app).to_owned());
        let response = if labeled_mode {
            row_at(ui, &item, mode, app.preferences.pencil_mode)
        } else {
            if app.preferences.pencil_mode {
                ui.painter().rect_filled(mode, t.control_radius, t.selected_bg);
            }
            header_icon(ui, mode, "input_mode", &item.icon, mode_tip(app), idle)
        };
        crate::scenario::publish_target("tablet:input_mode", mode);
        if response.clicked() {
            app.preferences.pencil_mode = !app.preferences.pencil_mode;
        }
        let title =
            Rect::from_min_max(pos2(left + leading as f32 * (target() + t.space_4), rect.top()), pos2(mode.left() - t.space_4, rect.bottom()));
        let mut name = crate::documents::tab_name(app, &app.session);
        if app.session.is_dirty() {
            name.push_str(" *");
        }
        let mut item = action_item("documents", &name, "document_browser", idle);
        item.tip = Some(tr!(app, "ui.tablet.documents").to_owned());
        let response = row_at(ui, &item, title, false);
        crate::scenario::publish_target("tablet:header:documents", title);
        documents_menu(app, ui, &response, history && !history_in_header);
    });
}

fn documents_menu(app: &mut SolveApp, ui: &egui::Ui, response: &egui::Response, history: bool) {
    let popup = Container::new(ui.ctx(), Surface::Popup).menu(response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let mut document = None;
    let mut view = None;
    let mut close_document = false;
    let mut new_view = false;
    let mut close_view = false;
    let mut edit = None;
    let mut panel = None;
    popup.show(|ui| {
        let t = Tokens::get();
        if app.file_load_holds() || app.file_picker_busy() {
            ui.disable();
        }
        ui.set_width((target() * 6.0).min(ui.ctx().content_rect().width() - t.space_24));
        egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.6).show(ui, |ui| {
            if history {
                ui_kit::Menu::separator(ui);
                for (id, label, icon, action) in [
                    ("document:undo", tr!(app, "ui.undo"), "undo", crate::toolbar::FileAction::Undo),
                    ("document:redo", tr!(app, "ui.redo"), "redo", crate::toolbar::FileAction::Redo),
                ] {
                    if row(ui, &action_item(id, label, icon, action.enabled(app)), false).clicked() {
                        edit = Some(action);
                        ui.close();
                    }
                }
            }
            ui_kit::Menu::separator(ui);
            for (id, selected) in [("view.browser", crate::browser::panel_open(app)), ("view.timeline", crate::timeline::panel_open(app))] {
                let mut item = crate::context_menu::cmd(app, id, crate::command_label(id));
                item.enabled &= crate::toolbar::design_shown(app);
                let response = row(ui, &item, selected);
                if response.clicked() {
                    panel = Some((item, response.rect.center()));
                    ui.close();
                }
            }
            ui_kit::Menu::separator(ui);
            ui_kit::Menu::heading(ui, tr!(app, "ui.tablet.documents"));
            for (index, (mut name, dirty)) in crate::documents::tabs_info(app).into_iter().enumerate() {
                if dirty {
                    name.push_str(" *");
                }
                let item = action_item(&format!("document:{index}"), &name, "document_browser", true);
                if row(ui, &item, index == app.docs.active).clicked() {
                    document = Some(index);
                    ui.close();
                }
            }
            ui_kit::Menu::separator(ui);
            ui_kit::Menu::heading(ui, tr!(app, "ui.tablet.views"));
            for entry in app.docs.views.views() {
                let item = action_item(&format!("view:{}", entry.id), &entry.name, "home", true);
                if row(ui, &item, entry.id == app.docs.views.active().id).clicked() {
                    view = Some(entry.id);
                    ui.close();
                }
            }
            for (id, label, icon, enabled) in [
                ("view:new", tr!(app, "Open another view"), "plus", true),
                ("view:close", tr!(app, "design_view.close_view"), "close", app.docs.views.len() > 1),
            ] {
                if row(ui, &action_item(id, label, icon, enabled), false).clicked() {
                    new_view = id == "view:new";
                    close_view = id == "view:close";
                    ui.close();
                }
            }
            ui_kit::Menu::separator(ui);
            if row(ui, &action_item("document:close", tr!(app, "Close design"), "close", true), false).clicked() {
                close_document = true;
                ui.close();
            }
        });
    });
    if let Some(index) = document {
        crate::documents::switch(app, index);
    }
    if let Some(id) = view {
        app.home.open = false;
        crate::documents::view_activate(app, id);
    }
    if new_view {
        app.home.open = false;
        crate::design_view_ui::handle(app, ui.ctx(), crate::app_bar::TabAction::NewView);
    }
    if close_view {
        let id = app.docs.views.active().id;
        crate::documents::view_close(app, id);
    }
    if let Some(action) = edit {
        action.run(app);
    }
    if let Some((item, at)) = panel {
        crate::context_menu::run_item(app, &item, at);
    }
    if close_document {
        let index = app.docs.active;
        crate::documents::close(app, index, false);
    }
}

/// A small, always-visible row; the shared navigation bar still owns its menus and commands.
pub(crate) fn navigation_layout(content: Rect, shown: impl Fn(&crate::navigation_bar::Slot) -> bool) -> ui_kit::nav_bar_layout::BarLayout {
    let t = Tokens::get();
    let mut bar = ui_kit::nav_bar_layout::BarLayout {
        rect: Rect::NOTHING,
        slots: Vec::new(),
        overflow: Vec::new(),
        more: Rect::NOTHING,
        labels: false,
        values: false,
    };
    let slots: Vec<_> = ["fit", "home", "selection_mode", "visual_style", "display"]
        .into_iter()
        .filter_map(crate::navigation_bar::find)
        .filter(|slot| shown(slot))
        .collect();
    let height = target() + t.space_8 * 2.0;
    let room = content.width() - t.space_8 * 4.0;
    if !content.is_finite() || slots.is_empty() || room < target() || content.height() < height + t.space_8 * 2.0 {
        return bar;
    }
    let slot_width = |slot: &crate::navigation_bar::Slot| target() + if slot.kind == ui_kit::NavigationKind::Menu { t.space_12 } else { 0.0 };
    let total = slots.iter().map(|slot| slot_width(slot)).sum::<f32>() + t.space_4 * slots.len().saturating_sub(1) as f32;
    let more = total > room;
    let mut visible = slots.len();
    let mut used = total;
    if more {
        visible = 0;
        used = target();
        for slot in &slots {
            let extra = slot_width(slot) + t.space_4;
            if used + extra > room {
                break;
            }
            used += extra;
            visible += 1;
        }
    }
    let width = used + t.space_8 * 2.0;
    bar.rect = Rect::from_min_size(pos2(content.center().x - width / 2.0, content.bottom() - height - t.space_8), vec2(width, height));
    let mut x = bar.rect.left() + t.space_8;
    for (index, slot) in slots.into_iter().enumerate() {
        if index < visible {
            let width = slot_width(slot);
            let at = pos2(x, bar.rect.top() + t.space_8);
            bar.slots.push((slot, Rect::from_min_size(at, vec2(width, target()))));
            x += width + t.space_4;
        } else {
            bar.overflow.push(slot);
        }
    }
    if more {
        bar.more = Rect::from_min_size(pos2(x, bar.rect.top() + t.space_8), vec2(target(), target()));
    }
    bar
}

fn action_item(id: &str, label: &str, icon: &str, enabled: bool) -> Item {
    Item { id: id.into(), label: solidcraft_ui_text::tr_label(label).into(), icon: icon.into(), enabled, ..Default::default() }
}

/// Uses the kit's menu-row painter at a larger hit rectangle. This preserves
/// its typography, icons, disabled state, focus and accessibility semantics.
fn row(ui: &mut egui::Ui, item: &Item, selected: bool) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), target()), Sense::hover());
    row_at(ui, item, rect, selected)
}

fn row_at(ui: &mut egui::Ui, item: &Item, rect: Rect, selected: bool) -> egui::Response {
    let response = ui.interact(rect, ui.scope_id().with(&item.id), if item.enabled { Sense::click() } else { Sense::hover() });
    let mut row = MenuItem::from_item(item, selected);
    row.shortcut = "";
    row.publish_handle = false;
    row.paint(ui, rect, &response, 0.0);
    if ui.clip_rect().contains_rect(rect) {
        crate::scenario::publish_target(&format!("tablet:{}", item.id), rect);
    }
    response.backing_on_hover_text(item.tip.as_deref().unwrap_or(&item.label))
}

#[cfg(test)]
mod tests {
    use crate::scenario::Harness;

    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.tablet_layout = true;
        h.frames(5);
        h
    }

    #[test]
    fn tablet_layout_toggle_preserves_saved_desktop_panel_choices() {
        let mut h = harness();
        h.app.preferences.tablet_layout = false;
        h.app.preferences.ribbon_tabs_only = true;
        h.frames(5);
        let panels = crate::panel_runtime::preferences_value(&h.app);
        let visibility = (h.app.ui.show_browser, h.app.ui.show_timeline);
        h.app.preferences.tablet_layout = true;
        h.frames(5);
        assert_eq!(crate::panel_runtime::preferences_value(&h.app), panels);
        assert_eq!((h.app.ui.show_browser, h.app.ui.show_timeline), visibility);
        h.app.preferences.tablet_layout = false;
        h.frames(5);
        assert_eq!(crate::panel_runtime::preferences_value(&h.app), panels);
        assert_eq!((h.app.ui.show_browser, h.app.ui.show_timeline), visibility);
        assert!(crate::toolbar::tabs_only(&h.app));
        assert!(!h.app.shell.cards.is_empty());
    }
}
