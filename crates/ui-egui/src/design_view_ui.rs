//! What the user does with a design's views from the tab strip: the menus' rows, the handler for
//! the strip's view actions, and the notices a sheet view shows. The views themselves are
//! [`solidcraft_views`]; this file only maps a chosen row to a `documents::view_*` call.
//!
//! Plug-in point for sheets: when a sheet view exists, call [`deleted_sheet_notice`] while its
//! sheet is gone and [`stale_source_notice`] while its design has unsaved changes, draw the result
//! with [`show_notice`], and act on the [`NoticeChoice`] it returns.

use std::path::Path;

use crate::app_bar::TabAction;
use crate::ui_kit::Item;
use crate::{SolveApp, documents, new_window, ui_kit};
use solidcraft_views::ViewKind;

/// Menu row ids of a view's right-click menu ([`view_menu_definition`]).
pub const VIEW_RENAME: &str = "view.rename";
pub const VIEW_DUPLICATE: &str = "view.duplicate";
pub const VIEW_BESIDE: &str = "view.beside";
pub const VIEW_NEW_WINDOW: &str = "view.new_window";
pub const VIEW_MOVE_TO_WINDOW: &str = "view.move_to_window";
const WINDOW_PREFIX: &str = "view.window.";
pub const VIEW_RETURN: &str = "view.return";
pub const VIEW_CLOSE: &str = "view.close";
pub const VIEW_CLOSE_OTHERS: &str = "view.close_others";
pub const VIEW_CLOSE_RIGHT: &str = "view.close_right";
pub const DESIGN_CLOSE: &str = "design.close";

/// Menu row ids of the "+" menu ([`plus_menu`]); a row that opens a kind is `plus.` and its key.
pub const PLUS_DUPLICATE: &str = "plus.duplicate";
pub const PLUS_BESIDE: &str = "plus.beside";
/// A layout row is `layout.` and the preset's key ([`solidcraft_views::Preset::key`]).
const LAYOUT_PREFIX: &str = "layout.";
pub const PLUS_REOPEN: &str = "plus.reopen";

/// Menu row ids of the view switcher's footer.
pub const SWITCHER_OPEN: &str = "switcher.open";
pub const SWITCHER_REOPEN: &str = "switcher.reopen";
pub const SWITCHER_AS_TABS: &str = "switcher.as_tabs";

/// Shared menu definition for moving a view; window choices are filled by the caller.
pub(crate) fn move_to_window_menu() -> Item {
    let mut item = tab_menu_rules(
        tab_menu_item(VIEW_MOVE_TO_WINDOW, "multi_window.move_to_window", "", solidcraft_ui_kit::icons::window_icon(false)),
        &["needs_local_view"],
    );
    item.children = vec![tab_menu_item(VIEW_NEW_WINDOW, "multi_window.new_window", "", solidcraft_ui_kit::icons::window_icon(false))];
    item
}

pub(crate) fn tab_menu_item(id: &str, label: &str, key: &str, icon: &str) -> Item {
    // The key as the platform names it (Cmd on macOS); an empty key stays empty.
    Item::action(id, label, icon).key(&crate::ui_kit::chord_label(key))
}

pub(crate) fn tab_menu_rules(mut item: Item, rules: &[&str]) -> Item {
    let mut flags = serde_json::Map::new();
    for rule in rules {
        flags.insert((*rule).to_string(), serde_json::Value::Bool(true));
    }
    item.params = Some(serde_json::json!({"_tab_menu":flags}));
    item
}

/// A view's right-click actions, grouped with ordinary separator nodes.
pub(crate) fn view_menu_definition() -> Vec<Item> {
    let local = |item| tab_menu_rules(item, &["needs_local_view"]);
    let other_local = |item| tab_menu_rules(item, &["needs_local_view", "needs_others"]);
    vec![
        local(tab_menu_item(VIEW_RENAME, "Rename view", "F2", "rename")),
        local(tab_menu_item(VIEW_DUPLICATE, "Duplicate view", "", "duplicate")),
        Item::sep(),
        local(tab_menu_item("view.compass", "view_compass.visibility", "", "")),
        local(tab_menu_item(VIEW_BESIDE, "Show beside", "", "tiles")),
        other_local(tab_menu_item("view.place", "design_view.place", "", "tiles")),
        move_to_window_menu(),
        tab_menu_rules(tab_menu_item(VIEW_RETURN, "view_menu.return", "", solidcraft_ui_kit::icons::window_icon(true)), &["needs_remote_view"]),
        Item::sep(),
        tab_menu_item(VIEW_CLOSE, "Close view", "Ctrl+W", "close"),
        other_local(tab_menu_item(VIEW_CLOSE_OTHERS, "Close other views", "", "")),
        other_local(tab_menu_item(VIEW_CLOSE_RIGHT, "Close views to the right", "", "")),
        Item::sep(),
        tab_menu_item(DESIGN_CLOSE, "Close design", "Ctrl+Shift+W", "close"),
    ]
}

pub(crate) fn window_menu_entries(app: &SolveApp) -> Vec<(String, String)> {
    crate::view_windows::window_choices(app).iter().map(|choice| (format!("{WINDOW_PREFIX}{}", choice.id), choice.label.clone())).collect()
}

pub(crate) fn window_menu_rows(app: &SolveApp, entries: &[(String, String)]) -> Vec<Item> {
    let current = app.view_windows.current_window();
    let mut new = tab_menu_item(VIEW_NEW_WINDOW, "multi_window.new_window", "", solidcraft_ui_kit::icons::window_icon(false));
    if !crate::view_windows::can_create(app) {
        new.enabled = false;
        new.tip = Some(tr!(app, "multi_window.too_many").to_string());
    }
    [new, Item::sep(), Item::heading(tr!(app, "multi_window.open_windows"))]
        .into_iter()
        .chain(entries.iter().map(|(id, label)| {
            let here = window_menu_target(id) == Some(current);
            let label = if here { tr!(app, "view_layout.this_window") } else { label };
            let mut item = tab_menu_item(id, label, "", solidcraft_ui_kit::icons::window_icon(here));
            item.checked = Some(here);
            item
        }))
        .collect()
}

pub(crate) fn window_menu_target(id: &str) -> Option<u32> {
    id.strip_prefix(WINDOW_PREFIX)?.parse().ok()
}

pub(crate) fn view_menu_rows(app: &SolveApp, window_rows: &[Item]) -> Vec<Item> {
    let pop_out = app.view_windows.is_child();
    let can_move = crate::view_windows::supports_pop_out(app);
    view_menu_definition()
        .into_iter()
        .filter(|row| (row.id != VIEW_MOVE_TO_WINDOW || can_move) && (row.id != DESIGN_CLOSE || !pop_out))
        .map(|mut row| {
            if row.id == VIEW_MOVE_TO_WINDOW {
                row.children = window_rows.to_vec();
            }
            row
        })
        .collect()
}

/// The plus menu retains the original view glyphs and their theme-derived colours.
pub fn plus_menu(app: &SolveApp, dark: bool) -> Vec<Item> {
    let view_kind_item = |id: &'static str, label: &'static str, icon: &'static str| {
        let mut item = tab_menu_item(id, label, "", icon);
        let ink = crate::workspace::view_icon_colour(label, dark);
        item.icon = ui_kit::ItemIcon::paint_named(icon, move |p, r, opacity| {
            let mut p = p.clone();
            p.multiply_opacity(opacity);
            crate::app_bar::paint_view_glyph(&p, r, icon, ink);
        });
        item
    };
    let mode_item = |id: &'static str, label: &'static str, icon: &'static str, active: bool| {
        let mut item = tab_menu_item(id, label, "", icon);
        item.checked = Some(active);
        item
    };
    vec![
        Item::heading("Open as a view"),
        view_kind_item("plus.model", "Model", "model"),
        view_kind_item("plus.sheet", "Sheet", "sheet"),
        view_kind_item("plus.render", "Render", "render"),
        view_kind_item("plus.animation", "Animation", "animation"),
        Item::sep(),
        mode_item("plus.mcad", "MCAD", "ws_mcad", app.ui.active_mode == crate::ActiveMode::Mcad),
        mode_item("plus.sim", "SIM", "ws_sim", app.ui.active_mode == crate::ActiveMode::Sim),
        mode_item("plus.ecad", "ECAD", "ws_ecad", app.ui.active_mode == crate::ActiveMode::Ecad),
        mode_item("plus.cam", "CAM", "ws_cam", app.ui.active_mode == crate::ActiveMode::Cam),
        mode_item("plus.data", "DATA", "ws_data", app.ui.active_mode == crate::ActiveMode::Data),
        mode_item("plus.tree", "TREE", "ws_tree", app.ui.active_mode == crate::ActiveMode::Tree),
        Item::sep(),
        tab_menu_item(PLUS_BESIDE, "Another angle of this view", "", "tiles"),
        tab_menu_item(PLUS_DUPLICATE, "Duplicate this view", "", "duplicate"),
        tab_menu_item(PLUS_REOPEN, "Reopen closed view", "Ctrl+Shift+T", "reopen"),
    ]
}

pub fn layout_menu() -> Vec<Item> {
    [
        ("layout.single", "Single view"),
        ("layout.side_by_side", "Two side by side"),
        ("layout.stacked", "Two stacked"),
        ("layout.large_and_two", "One large and two small"),
        ("layout.grid", "Two by two"),
        ("fill.angle", "A new angle of this view"),
        ("fill.standard", "Standard angles: front, right, top"),
        ("fill.picker", "Empty cells that ask"),
    ]
    .into_iter()
    .map(|(id, label)| tab_menu_item(id, label, "", ""))
    .collect()
}

/// The id of the shown design's view at place `index`.
fn view_id(app: &SolveApp, index: usize) -> Option<u64> {
    documents::strip_view_id(app, index)
}

/// Carry out one of the strip's view actions. False for an action that is not a view action.
pub fn handle(app: &mut SolveApp, ctx: &egui::Context, action: TabAction) -> bool {
    match action {
        TabAction::SelectView(i) => {
            if let Some(id) = view_id(app, i) {
                documents::view_activate(app, id);
            }
        }
        TabAction::CollapseViews(collapsed) => documents::view_collapse(app, collapsed),
        TabAction::ReturnView(i) => {
            if let Some(id) = view_id(app, i) {
                let window = app.view_windows.current_window();
                move_to_window(app, id, serde_json::json!(window));
            }
        }
        TabAction::CloseView(i) => {
            if let Some(id) = view_id(app, i) {
                documents::view_close(app, id);
            }
        }
        TabAction::NewView => {
            documents::view_open(app, ViewKind::Model, None, false);
        }
        TabAction::ReorderView { from, to } => {
            let local_index = |i| {
                let id = view_id(app, i)?;
                app.docs.views.views().iter().position(|view| view.id == id)
            };
            if let Some((from, to)) = local_index(from).zip(local_index(to)) {
                documents::view_move(app, from, to);
            }
        }
        TabAction::ViewMenu { view, id } => return view_menu(app, view, &id),
        TabAction::PlusMenu { id } => return plus_row(app, &id),
        TabAction::LayoutMenu { id } => return crate::view_setups_ui::handle(app, ctx, &id) || layout_action(app, &id),
        TabAction::SwitcherMenu { id } => return switcher_menu(app, &id),
        TabAction::TearOff(i) => {
            if !app.file_picker_busy() {
                documents::switch(app, i);
                if app.docs.active == i {
                    open_new_window(app, None);
                }
            }
        }
        _ => return false,
    }
    true
}

fn view_menu(app: &mut SolveApp, index: usize, id: &str) -> bool {
    let Some(view) = view_id(app, index) else { return false };
    match id {
        VIEW_RENAME => {
            documents::view_rename_start(app, view);
        }
        "view.compass" => {
            let Some(current) = app.docs.views.get(view) else { return false };
            let on = !current.compass;
            return app.run("view.set_compass", serde_json::json!({"view": view, "on": on})).is_ok();
        }
        VIEW_DUPLICATE => {
            return app.run("tab.view.duplicate", serde_json::json!({"id": view})).is_ok();
        }
        VIEW_BESIDE => {
            let beside = (view != app.docs.views.active().id).then_some(view);
            return documents::view_beside(app, beside, solidcraft_views::Edge::Right).is_some();
        }
        "view.place" => {
            app.docs.view_placement = Some((app.docs.active_tab(), view));
        }
        VIEW_NEW_WINDOW => move_to_window(app, view, serde_json::json!("new")),
        VIEW_RETURN => {
            let window = app.view_windows.current_window();
            move_to_window(app, view, serde_json::json!(window));
        }

        id if let Some(window) = window_menu_target(id) => move_to_window(app, view, serde_json::json!(window)),
        VIEW_CLOSE => {
            if !crate::view_windows::defer_close_view(app, view) {
                documents::view_close(app, view);
            }
        }
        VIEW_CLOSE_OTHERS | VIEW_CLOSE_RIGHT => {
            let command = if id == VIEW_CLOSE_OTHERS { "tab.view.close_others" } else { "tab.view.close_right" };
            let window = app.view_windows.current_window();
            return app.run(command, serde_json::json!({"id": view, "window": window})).is_ok();
        }
        DESIGN_CLOSE => documents::close(app, app.docs.active, false),
        _ => return false,
    }
    true
}

pub(crate) fn window_layout(app: &SolveApp) -> solidcraft_ui_kit::view_layout_menu::LayoutMenu {
    use solidcraft_ui_kit::view_layout_menu::{LayoutMenu, LayoutText, LayoutView, LayoutWindow};
    use solidcraft_views::CameraLinkMode;

    let choices = crate::view_windows::window_choices(app);
    let views = crate::view_windows::layout_views(app);
    let windows = choices
        .iter()
        .map(|choice| LayoutWindow {
            id: choice.id,
            name: choice.name.clone(),
            display: choice.display_label.clone(),
            views: views
                .iter()
                .filter(|(owner, _)| *owner == choice.id)
                .map(|(_, view)| LayoutView {
                    id: view.id,
                    name: crate::i18n::tr_name(&view.name),
                    kind: view.kind.key().to_owned(),
                    accent: crate::workspace::view_icon_colour(documents::kind_word(view.kind), solidcraft_theme::is_dark()),
                })
                .collect(),
        })
        .collect();
    let visible = documents::visible_view_ids(app);
    let models = visible.iter().filter(|id| app.docs.views.get(**id).is_some_and(|view| view.kind == ViewKind::Model)).count();
    let link = match app.docs.views.camera_link() {
        CameraLinkMode::Off => "off",
        CameraLinkMode::Orientation => "orientation",
        CameraLinkMode::Zoom => "zoom",
        CameraLinkMode::Both => "both",
    };
    let saved = crate::view_setups::names(app);
    let matching_saved = crate::view_setups::matching_name(app);
    LayoutMenu {
        text: LayoutText {
            heading: tr!("view_layout.heading").to_owned(),
            summary_single: template!("view_layout.summary_single").to_owned(),
            summary: template!("view_layout.summary").to_owned(),
            this_window: tr!("view_layout.this_window").to_owned(),
            show: tr!("view_layout.show").to_owned(),
            bring: tr!("view_layout.bring").to_owned(),
            windows: template!("view_layout.windows").to_owned(),
            link: tr!("view_layout.link").to_owned(),
            off: tr!("view_layout.off").to_owned(),
            orientation: tr!("view_layout.orientation").to_owned(),
            zoom: tr!("view_layout.zoom").to_owned(),
            both: tr!("view_layout.both").to_owned(),
            new_cells: tr!("view_layout.new_cells").to_owned(),
            detach: tr!("view_layout.detach").to_owned(),
            equal: tr!("view_layout.equal").to_owned(),
            reset: tr!("view_layout.reset").to_owned(),
            clean: tr!("view_layout.clean").to_owned(),
            save: tr!("view_layout.save").to_owned(),
            saved: tr!("view_layout.saved").to_owned(),
            manage: tr!("view_layout.manage").to_owned(),
        },
        saved,
        matching_saved,
        design: crate::i18n::tr_name(&documents::tab_name(app, &app.session)),
        window: app.view_windows.current_window(),
        native: crate::view_windows::supports_pop_out(app) && crate::view_windows::can_create(app),
        visible: visible.len(),
        link: link.to_owned(),
        can_link: models >= 2,
        clean: crate::view_windows::is_clean(app),
        windows,
    }
}

fn layout_action(app: &mut SolveApp, id: &str) -> bool {
    use serde_json::json;
    let window = app.view_windows.current_window();
    let (command, args) = match id {
        "layout.equal" => ("tab.view.equal_sizes", json!({"window": window})),
        "layout.reset_cameras" => ("tab.view.reset_cameras", json!({"window": window})),
        "layout.clean" => ("tab.window.clean", json!({"window": window})),
        _ if let Some(mode) = id.strip_prefix("layout.link.") => ("tab.view.link", json!({"window": window, "mode": mode})),
        _ if let Some(target) = id.strip_prefix("win.focus.").and_then(|value| value.parse::<u32>().ok()) => {
            ("tab.window.focus", json!({"window": target}))
        }
        _ if let Some(source) = id.strip_prefix("win.bring.").and_then(|value| value.parse::<u32>().ok()) => {
            if let Err(reason) = crate::view_windows::bring_views(app, source) {
                show_move_error(app, reason);
            }
            return true;
        }
        _ if let Some(view) = id.strip_prefix("win.detach.").and_then(|value| value.parse::<u64>().ok()) => {
            move_to_window(app, view, json!("new"));
            return true;
        }
        _ => return plus_row(app, id),
    };
    if let Err(reason) = app.run(command, args) {
        show_move_error(app, reason);
    }
    true
}

fn plus_row(app: &mut SolveApp, id: &str) -> bool {
    if crate::sheet_views::menu_action(app, id) {
        return true;
    }
    match id {
        "plus.mcad" => { app.ui.active_mode = crate::ActiveMode::Mcad; return true; }
        "plus.sim" => { app.ui.active_mode = crate::ActiveMode::Sim; return true; }
        "plus.ecad" => { app.ui.active_mode = crate::ActiveMode::Ecad; return true; }
        "plus.cam" => { app.ui.active_mode = crate::ActiveMode::Cam; return true; }
        "plus.data" => { app.ui.active_mode = crate::ActiveMode::Data; return true; }
        "plus.tree" => { app.ui.active_mode = crate::ActiveMode::Tree; return true; }
        _ => {}
    }
    if let Some(kind) = id.strip_prefix("plus.").and_then(ViewKind::from_key) {
        // A Model view is another angle on the design, so "+ Model" always opens a new one; the
        // Render workspace is one place, so it is reused.
        let reuse = kind == ViewKind::Render && app.preferences.design_reuse_views;
        documents::view_open(app, kind, None, reuse);
        return true;
    }
    if let Some(fill) = documents::LayoutFill::ALL.into_iter().find(|fill| fill.key() == id) {
        app.docs.layout_fill = fill;
        return true;
    }
    if let Some(preset) = id.strip_prefix(LAYOUT_PREFIX).and_then(solidcraft_views::Preset::from_key) {
        let window = app.view_windows.current_window();
        if let Err(reason) = app.run("tab.view.layout", serde_json::json!({"layout": preset.key(), "window": window})) {
            show_move_error(app, reason);
        }
        return true;
    }
    match id {
        PLUS_BESIDE => {
            documents::view_beside(app, None, solidcraft_views::Edge::Right);
        }
        PLUS_DUPLICATE => {
            let active = app.docs.views.active().id;
            documents::view_duplicate(app, active);
        }
        PLUS_REOPEN => {
            documents::view_reopen(app);
        }
        _ => return false,
    }
    true
}

fn switcher_menu(app: &mut SolveApp, id: &str) -> bool {
    match id {
        SWITCHER_OPEN => {
            documents::view_open(app, ViewKind::Model, None, false);
        }
        SWITCHER_REOPEN => {
            documents::view_reopen(app);
        }
        VIEW_NEW_WINDOW => {
            let view = app.docs.views.active().id;
            move_to_window(app, view, serde_json::json!("new"));
        }
        id if let Some(window) = window_menu_target(id) => {
            move_to_window(app, app.docs.views.active().id, serde_json::json!(window));
        }
        SWITCHER_AS_TABS => app.preferences.design_views_as_tabs = true,
        _ => return false,
    }
    true
}

pub(crate) fn move_to_window(app: &mut SolveApp, view: u64, window: serde_json::Value) {
    if let Err(reason) = app.run("tab.view.move_to_window", serde_json::json!({"view": view, "window": window})) {
        show_move_error(app, reason);
    }
}

pub(crate) fn show_move_error(app: &mut SolveApp, reason: String) {
    let message = match reason.as_str() {
        "last_view_of_main_window" => tr!(app, "multi_window.last_view").to_owned(),
        "too_many_windows" => tr!(app, "multi_window.too_many").to_owned(),
        "windows_unavailable" => tr!(app, "multi_window.unavailable").to_owned(),
        _ => reason,
    };
    app.set_status(message, true);
}

/// Move the shown design to a new window (on the view named `view`, a [`ViewKind::key`]). A design
/// that is not saved says so and stays; one that starts the new window leaves this one.
fn open_new_window(app: &mut SolveApp, view: Option<&str>) {
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let name = crate::i18n::tr_name(&documents::tab_name(app, &app.session));
    let path = app.session.path.clone().filter(|_| !new_window::needs_save_first(app.session.path.as_deref(), app.session.is_dirty()));
    let Some(path) = path else {
        app.set_localized_status(tr!("ui.new_window.save_first", name = &name), false);
        return;
    };
    match new_window::open_in_new_window(Path::new(&path), view) {
        Ok(()) => {
            documents::close(app, app.docs.active, true);
            app.set_localized_status(tr!("ui.new_window.opened", name = &name), false);
        }
        Err(error) => {
            let reason = if error == "ui.new_window.unsupported" { solidcraft_ui_text::tr_by_id(&error).to_string() } else { error };
            app.set_status(tr!("ui.new_window.failed", error = &reason), true);
        }
    }
}

/// The line "Closing the design closes its N views. Closing a single view never asks." the close
/// prompt shows for a design with several views; empty for a design with one.
pub fn closing_detail(views: usize) -> String {
    if views < 2 {
        return String::new();
    }
    tr!("design_view.close_design_detail", n = &views.to_string())
}

/// A band over a view saying something the user may act on, in the words shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    /// A second line; empty when the title says it all.
    pub body: String,
    pub primary: String,
    pub secondary: String,
}

/// Which button of a [`Notice`] was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeChoice {
    Primary,
    Secondary,
}

/// The notice for a sheet view whose sheet `sheet` was deleted: Undo delete (primary) brings it
/// back, Close view (secondary) lets the view go.
pub fn deleted_sheet_notice(sheet: &str) -> Notice {
    Notice {
        title: tr!("design_view.sheet_deleted", name = sheet),
        body: tr!("design_view.sheet_deleted_body").to_string(),
        primary: tr!("design_view.undo_delete").to_string(),
        secondary: tr!("design_view.close_view").to_string(),
    }
}

/// The notice for a sheet view whose design `design` has unsaved changes the sheet does not show:
/// Save (primary) writes them, Follow live (secondary) makes the sheet show them.
pub fn stale_source_notice(design: &str) -> Notice {
    Notice {
        title: tr!("design_view.source_unsaved", name = design),
        body: String::new(),
        primary: tr!("design_view.save_design", name = design),
        secondary: tr!("design_view.follow_live").to_string(),
    }
}

/// Draw `notice` as a warning band with its two buttons; the button pressed this frame.
pub fn show_notice(ui: &mut egui::Ui, notice: &Notice) -> Option<NoticeChoice> {
    let t = solidcraft_theme::Tokens::get();
    ui_kit::banner(ui, ui_kit::AssistantTone::Warning, |ui| {
        ui.add(egui::Label::new(egui::RichText::new(&notice.title).color(t.form_ink)).wrap());
        if !notice.body.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&notice.body).size(t.font_label).color(t.form_dim)).wrap());
        }
        let mut chosen = None;
        ui.horizontal(|ui| {
            if ui_kit::button(ui, notice.primary.as_str(), ui_kit::Button::Small).clicked() {
                chosen = Some(NoticeChoice::Primary);
            }
            if ui_kit::button(ui, notice.secondary.as_str(), ui_kit::Button::Small).clicked() {
                chosen = Some(NoticeChoice::Secondary);
            }
        });
        chosen
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Services;

    #[test]
    fn tearing_off_a_tab_stops_when_a_file_picker_refuses_the_switch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        documents::switch(&mut h.app, 0);
        h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
        h.app.pick_open(|_, _| {});
        assert!(h.app.file_picker_busy());
        h.app.status = None;
        assert!(handle(&mut h.app, &h.ctx, TabAction::TearOff(1)));
        assert_eq!(h.app.docs.active, 0);
        assert!(h.app.status.is_none(), "the refused switch does not try to open the active design");
    }

    #[test]
    fn menu_ids_are_unique_and_plus_rows_name_every_kind() {
        let app = SolveApp::new(solidcraft_engine::Session::default(), Services::default());
        let plus = plus_menu(&app, false);
        let layouts = layout_menu();
        let view = view_menu_definition();
        let ids: Vec<&str> = view.iter().chain(plus.iter()).chain(layouts.iter()).filter(|r| !r.is_sep()).map(|r| r.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len());
        for kind in ViewKind::ALL {
            assert!(plus.iter().any(|r| r.id.strip_prefix("plus.") == Some(kind.key()) && r.icon == kind.key()));
        }
        assert!(plus[0].is_heading(), "the menu opens with a header");
        assert!(plus.iter().filter(|r| r.is_heading()).count() == 1, "and has no other");
    }

    #[test]
    fn view_menu_groups_are_set_apart_by_lines() {
        let view = view_menu_definition();
        let starts: Vec<&str> = view.windows(2).filter(|pair| pair[0].is_sep()).map(|pair| pair[1].id.as_str()).collect();
        assert_eq!(starts, ["view.compass", VIEW_CLOSE, DESIGN_CLOSE]);
    }

    #[test]
    fn tab_and_view_menu_rows_name_their_keys_as_the_platform_names_them() {
        let close = view_menu_definition().into_iter().find(|item| item.id == VIEW_CLOSE).expect("the view menu closes a view");
        assert_eq!(close.shortcut, crate::ui_kit::chord_label("Ctrl+W"), "the row names its key for the platform");
        let app = SolveApp::new(solidcraft_engine::Session::default(), Services::default());
        let reopen = plus_menu(&app, false).into_iter().find(|item| item.id == PLUS_REOPEN).expect("the plus menu reopens a view");
        assert_eq!(reopen.shortcut, crate::ui_kit::chord_label("Ctrl+Shift+T"), "and so does that one");
    }

    #[test]
    fn close_design_detail_only_for_several_views() {
        assert_eq!(closing_detail(1), "");
        assert!(!closing_detail(4).is_empty());
    }

    #[test]
    fn notices_carry_their_title_body_and_two_choices() {
        for n in [deleted_sheet_notice("Sheet 2"), stale_source_notice("Bracket v3")] {
            assert!(!n.title.is_empty());
            assert!(!n.primary.is_empty() && !n.secondary.is_empty() && n.primary != n.secondary);
        }
    }

    /// Moving a design to a new window names the design as it is in German: a name that reads
    /// like an engine sentence is not translated.
    #[test]
    fn german_new_window_status_keeps_a_stitch_diagnostic_design_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        std::sync::Arc::make_mut(&mut h.app.session.doc).name = sentence.to_string();
        open_new_window(&mut h.app, None);
        let said = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        let language = solidcraft_ui_text::Locale::for_language("de");
        let name = crate::i18n::tr_name(&documents::tab_name(&h.app, &h.app.session));
        assert!(name.contains(sentence), "{name}");
        assert_eq!(said, tr!(language, "ui.new_window.save_first", name = &name));
        assert!(!said.contains(&stitch), "{said}");
    }
}
