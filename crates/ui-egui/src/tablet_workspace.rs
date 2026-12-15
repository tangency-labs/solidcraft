//! Tablet shell for the shared command catalogue. Only placement lives here:
//! commands, variants, availability and tool lifecycle belong to their modules.
use crate::SolveApp;
use crate::ui_intent::{ActionRef, ActionSetPurpose, Availability, Node, NodeId, NodeKind, Priority};
use crate::ui_kit::{self, Container, Item, Surface, present::resolve, touch};
use egui::{Id, Rect, pos2, vec2};
use solidcraft_theme::Tokens;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Documents,
    Menu,
    Workspace,
    Tabs,
}

#[derive(Clone, Default)]
struct State {
    document: u64,
    tab: String,
    section: Option<NodeId>,
    tucked: bool,
    icons_only: bool,
    tool_active: bool,
    before_tool: bool,
    sheet: Option<Sheet>,
    path: Vec<String>,
}

fn state_id() -> Id {
    Id::unique("sc_tablet_workspace")
}
fn state(ctx: &egui::Context) -> State {
    ctx.data_mut(|d| d.get_temp::<State>(state_id()).unwrap_or_default())
}
fn store(ctx: &egui::Context, value: State) {
    ctx.data_mut(|d| d.insert_temp(state_id(), value));
}

pub(crate) fn active(app: &SolveApp) -> bool {
    crate::tablet::chrome(app) && crate::plugin_workspaces::active_id(app).is_none()
}

fn tool_active(app: &SolveApp) -> bool {
    app.tool.is_some() || app.dialog.is_some()
}

fn sync(app: &SolveApp, value: &mut State) {
    if value.document != app.session.uid {
        *value = State { document: app.session.uid, icons_only: value.icons_only, ..Default::default() };
    }
    if value.tab != app.ui.tab {
        value.tab.clone_from(&app.ui.tab);
        value.section = None;
    }
    let active = tool_active(app);
    if active != value.tool_active {
        if active {
            value.before_tool = value.tucked;
            if app.preferences.tablet_auto_hide_tools {
                value.tucked = true;
            }
        } else {
            value.tucked = value.before_tool;
        }
        value.tool_active = active;
    }
}

/// The same rectangles are used before panel layout and during painting. Side
/// chrome must never enter shell.cards, which is reserved for horizontal bands.
fn geometry(content: Rect, right: bool, tucked: bool, icons_only: bool) -> (Rect, Rect, Rect) {
    let t = Tokens::get();
    let gap = t.space_8;
    let disc = touch::bar_height();
    let width = if tucked || icons_only { disc } else { (t.space_24 * 9.0).min((content.width() - disc * 2.0).max(disc)) };
    let x = if right { content.right() - t.space_16 - width } else { content.left() + t.space_16 };
    let top = content.top() + touch::bar_height() + gap * 4.0;
    let bottom = (content.bottom() - disc - gap * 3.0).max(top + disc).min(content.bottom());
    let rail = Rect::from_min_size(pos2(x, top), vec2(width, if tucked { (disc * 2.0).min(content.height()) } else { (bottom - top).max(0.0) }));
    let y = (content.bottom() - disc - gap).max(content.top());
    let browser = Rect::from_min_size(pos2(content.left() + gap, y), vec2(disc, disc));
    let history = Rect::from_min_size(pos2(content.right() - gap - disc, y), vec2(disc, disc));
    (rail.intersect(content), browser.intersect(content), history.intersect(content))
}

/// Docked panels leave the floating header and the tucked tool handle clear.
/// This inset belongs only to panel placement: rendering and picking keep the
/// full viewport, including the space between the floating controls.
pub(crate) fn panel_top(content: Rect) -> f32 {
    (geometry(content, false, true, false).0.bottom() + Tokens::get().space_8).min(content.bottom())
}

pub(crate) fn prepare(app: &mut SolveApp, ctx: &egui::Context, content: Rect) {
    if !active(app) {
        return;
    }
    let mut value = state(ctx);
    sync(app, &mut value);
    // Opening a real Browser/History panel must not place a tool list over its rows.
    let tucked = value.tucked || crate::browser::panel_open(app) || crate::timeline::panel_open(app);
    let mut content = content;
    if crate::status_bar::shown(app) {
        content.max.y = (content.bottom() - app.module_status_height()).max(content.top());
    }
    let header = header_layout(app, ctx);
    crate::shell::register_panel(app, "touch:header", Some(header.bar));
    crate::shell::register_panel(app, "touch:history_controls", header.history);
    let (rail, browser, history) = geometry(content, app.preferences.tablet_tools_right, tucked, value.icons_only && value.section.is_none());
    for (name, rect) in [("touch:tools", rail), ("touch:browser", browser), ("touch:history", history)] {
        crate::shell::register_panel(app, name, Some(rect));
    }
    store(ctx, value);
}

fn item(id: &str, label: impl Into<String>, icon: &str) -> Item {
    Item { id: id.into(), label: label.into(), icon: icon.into(), enabled: true, ..Default::default() }
}

fn workspace(app: &SolveApp) -> &'static str {
    if crate::render_workspace::active(app) {
        "render"
    } else if crate::drawing_workspace::active(app) || crate::workspace::sheet_scope(app) {
        "drawing"
    } else {
        "design"
    }
}

fn button(ui: &mut egui::Ui, rect: Rect, item: &Item) -> egui::Response {
    let id = Id::unique(("tablet", &item.id));
    let response = if rect.width() <= touch::bar_height() && !item.icon.is_empty() {
        touch::icon_button_at(ui, id, item, rect)
    } else {
        touch::action_row_at(ui, id, item, rect)
    };
    if ui.clip_rect().contains_rect(rect) {
        crate::scenario::publish_target(&format!("tablet:{}", item.id), rect);
    }
    response
}

struct HeaderLayout {
    bar: Rect,
    history: Option<Rect>,
    brand: Option<Rect>,
    document_width: f32,
    workspace_width: f32,
}

fn document_name(app: &SolveApp) -> String {
    let mut name = crate::documents::tab_name(app, &app.session);
    if app.session.is_dirty() {
        name.push_str(" *");
    }
    name
}

fn workspace_label(app: &SolveApp) -> &str {
    app.tr_by_id(match workspace(app) {
        "render" => "ui.touch.render",
        "drawing" => "ui.touch.drawing",
        _ => "ui.touch.design",
    })
}

fn header_layout(app: &SolveApp, ctx: &egui::Context) -> HeaderLayout {
    let t = Tokens::get();
    let content = ctx.content_rect().shrink(t.space_8);
    let unit = touch::target_size();
    let label_width = |text: &str| ctx.fonts_mut(|f| f.layout_no_wrap(text.into(), ui_kit::type_face::semibold(t.font_label), t.form_ink).size().x);
    let workspace_width = (label_width(workspace_label(app)) + t.space_16 * 2.0).max(unit);
    let document_width = (label_width(&document_name(app)) + t.space_16 * 2.0).clamp(unit, unit * 4.0);
    let fixed = unit * 3.0 + t.space_16 * 3.0 + t.space_2 * 2.0;
    // Keep Undo/Redo beside the existing orientation control at the far right.
    // Compact windows keep both actions in Menu rather than shrinking touch targets.
    let navigator = crate::viewport::axis_view_size(crate::view_gizmo::style(app));
    let history_width = unit * 2.0 + t.space_8 + t.space_2;
    let history_left = content.right() - navigator - t.space_16 - history_width;
    let history = (history_left - t.space_16 - content.left() >= fixed + unit * 2.0)
        .then(|| Rect::from_min_size(pos2(history_left, content.top() + t.space_8), vec2(history_width, touch::bar_height())));
    let right = history.map_or(content.right(), |r| r.left() - t.space_16);
    let width = (fixed + document_width + workspace_width).min(right - content.left());
    let workspace_width = workspace_width.min((width - fixed - unit).max(unit));
    let document_width = (width - fixed - workspace_width).max(unit);
    let left = (content.center().x - width / 2.0).clamp(content.left(), (right - width).max(content.left()));
    let bar = Rect::from_min_size(pos2(left, content.top() + t.space_8), vec2(width, touch::bar_height()));
    let brand = (bar.left() - content.left() >= unit + t.space_8).then(|| {
        Rect::from_center_size(pos2(bar.left() - t.space_24 - t.space_8, bar.center().y), vec2(t.space_24 + t.space_8, t.space_24 + t.space_8))
    });
    HeaderLayout { bar, history, brand, document_width, workspace_width }
}

fn header_button(ui: &mut egui::Ui, rect: Rect, item: &Item, caption: Option<&str>) -> egui::Response {
    let response = touch::bar_button_at(ui, Id::unique(("tablet", &item.id)), item, rect, caption);
    if ui.clip_rect().contains_rect(rect) {
        crate::scenario::publish_target(&format!("tablet:{}", item.id), rect);
    }
    response
}

pub(crate) fn app_bar(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let ctx = ui.ctx().clone();
    let layout = header_layout(app, &ctx);
    let mut value = state(&ctx);
    sync(app, &mut value);
    let idle = !app.file_load_holds() && !app.file_picker_busy();
    let unit = touch::target_size();
    let host = Container::floating_card(Surface::Chrome);
    let frame = touch::bar_frame(&ctx).inner_margin(0.0);
    // Only the two actual cards own input. No full-width edge panel or invisible
    // Area may cover the model between the header, history controls and navigator.
    host.area(Id::unique("sc_tablet_appbar")).fixed_pos(layout.bar.min).order(egui::Order::Background).constrain(false).show(&ctx, |ui| {
        ui.set_width(layout.bar.width());
        ui.set_height(layout.bar.height());
        if let Some(brand) = layout.brand {
            solidcraft_look::glyphs::brand_mark_silhouette(ui.painter(), brand.center(), brand.height(), t.form_dim.gamma_multiply(0.3));
        }
        Container::paint_frame(ui.painter(), frame, layout.bar);
        ui.set_clip_rect(ui.clip_rect().intersect(layout.bar));
        let mut x = layout.bar.left() + t.space_8;
        let y = layout.bar.center().y - unit / 2.0;
        let home = Item { enabled: idle, ..item("header:home", tr!(app, "ui.start_page"), "home") };
        if header_button(ui, Rect::from_min_size(pos2(x, y), vec2(unit, unit)), &home, None).clicked() {
            app.home.show(app.session.revision);
        }
        x += unit;
        // Separators occupy their own spacing, leaving each adjacent target whole.
        let divider = |ui: &egui::Ui, x| {
            ui.painter().vline(
                x,
                (layout.bar.center().y - t.space_12)..=(layout.bar.center().y + t.space_12),
                t.control_border_stroke(t.dialog_rule),
            );
        };
        divider(ui, x + t.space_8);
        x += t.space_16;
        let name = document_name(app);
        let doc_rect = Rect::from_min_size(pos2(x, y), vec2(layout.document_width, unit));
        let doc_item = Item { enabled: idle, lazy_children: true, ..item("header:documents", &name, "") };
        let doc = header_button(ui, doc_rect, &doc_item, Some(&name));
        crate::scenario::publish_target("tablet:header:file", doc.rect);
        x += layout.document_width + t.space_2;
        if doc.clicked() {
            value.sheet = Some(Sheet::Documents);
            value.path.clear();
        }
        let workspace_rect = Rect::from_min_size(pos2(x, y), vec2(layout.workspace_width, unit));
        let ws = Item {
            enabled: idle && !app.home.open,
            lazy_children: true,
            selected: true,
            ..item("header:workspace", tr!(app, "ui.change_workspace"), "")
        };
        if header_button(ui, workspace_rect, &ws, Some(workspace_label(app))).clicked() {
            value.sheet = Some(Sheet::Workspace);
            value.path.clear();
        }
        x += layout.workspace_width;
        divider(ui, x + t.space_8);
        x += t.space_16;
        let search = header_button(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(unit, unit)),
            &Item { enabled: idle, ..item("header:search", tr!(app, "ui.touch.search"), "zoom") },
            None,
        );
        ctx.data_mut(|d| d.insert_temp(Id::unique("sc_ribbon_search"), search.rect));
        if search.clicked() {
            app.start("ui.palette");
        }
        x += unit + t.space_2;
        if header_button(
            ui,
            Rect::from_min_size(pos2(x, y), vec2(unit, unit)),
            &Item { enabled: idle, ..item("header:menu", tr!(app, "ui.touch.menu"), "dots") },
            None,
        )
        .clicked()
        {
            value.sheet = Some(Sheet::Menu);
            value.path.clear();
        }
        crate::scenario::publish_rect("tablet:header", layout.bar);
    });
    if let Some(bar) = layout.history {
        host.area(Id::unique("sc_tablet_history")).fixed_pos(bar.min).order(egui::Order::Background).constrain(false).show(&ctx, |ui| {
            ui.set_width(bar.width());
            ui.set_height(bar.height());
            Container::paint_frame(ui.painter(), frame, bar);
            ui.set_clip_rect(ui.clip_rect().intersect(bar));
            for (index, (id, label, run)) in
                [("undo", tr!(app, "ui.undo"), crate::toolbar::FileAction::Undo), ("redo", tr!(app, "ui.redo"), crate::toolbar::FileAction::Redo)]
                    .into_iter()
                    .enumerate()
            {
                let rect = Rect::from_min_size(
                    pos2(bar.left() + t.space_4 + index as f32 * (unit + t.space_2), bar.center().y - unit / 2.0),
                    vec2(unit, unit),
                );
                let row = Item { enabled: run.enabled(app), ..item(&format!("header:{id}"), label, id) };
                if header_button(ui, rect, &row, None).clicked() {
                    run.run(app);
                }
                crate::scenario::publish_target(&format!("appbar:{id}"), rect);
            }
            crate::scenario::publish_rect("tablet:history", bar);
        });
    }
    show_sheet(app, &ctx, &mut value);
    store(&ctx, value);
}

fn children(node: &Node) -> &[Node] {
    match &node.kind {
        NodeKind::Group { children, .. } | NodeKind::ActionSet { children, .. } | NodeKind::Menu { children, .. } => children,
        _ => &[],
    }
}
fn label(node: &Node) -> String {
    match &node.kind {
        NodeKind::Group { label, .. } | NodeKind::ActionSet { label, .. } => label.as_ref().map(resolve).unwrap_or_default(),
        NodeKind::Menu { label, .. } => resolve(label),
        _ => String::new(),
    }
}
fn find<'a>(node: &'a Node, id: &NodeId) -> Option<&'a Node> {
    if &node.id == id { Some(node) } else { children(node).iter().find_map(|child| find(child, id)) }
}

/// Preserve catalogue order and IDs. Full sections include every overflow
/// placement once; a family's primary is shown once in the pinned overview.
fn actions(node: &Node, full: bool) -> Vec<&Node> {
    fn walk<'a>(node: &'a Node, full: bool, seen: &mut BTreeSet<String>, out: &mut Vec<&'a Node>) {
        if let NodeKind::Action(action) = &node.kind {
            if matches!(action.availability, Availability::Hidden) || (!full && node.hints.priority == Some(Priority::Overflow)) {
                return;
            }
            if let ActionRef::Command { id, .. } = &action.action
                && seen.insert(id.clone())
            {
                out.push(node);
            }
        } else if let NodeKind::ActionSet { purpose: ActionSetPurpose::Split { default }, children, .. } = &node.kind {
            if full {
                for child in children {
                    walk(child, true, seen, out);
                }
            } else if let Some(primary) = children.iter().find(|child| &child.id == default) {
                walk(primary, false, seen, out);
            }
        } else if full || !matches!(node.kind, NodeKind::Menu { .. }) {
            for child in children(node) {
                walk(child, full, seen, out);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    walk(node, full, &mut seen, &mut out);
    out
}

pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let ctx = ui.ctx().clone();
    let mut value = state(&ctx);
    sync(app, &mut value);
    let content = app.shell.content.unwrap_or_else(|| ui.available_rect_before_wrap());
    let tucked = value.tucked || crate::browser::panel_open(app) || crate::timeline::panel_open(app);
    let mut content = content;
    if crate::status_bar::shown(app) {
        content.max.y = (content.bottom() - app.module_status_height()).max(content.top());
    }
    let icons_only = value.icons_only && value.section.is_none();
    let (rail, browser, history) = geometry(content, app.preferences.tablet_tools_right, tucked, icons_only);
    crate::scenario::publish_rect("tablet:tools", rail);
    let catalog = app.ribbon_catalog(&ctx);
    let mut activated = None;
    let host = Container::floating_card(Surface::Chrome);
    host.area(Id::unique("sc_touch_tools")).fixed_pos(rail.min).constrain(false).show(&ctx, |ui| {
        ui.set_width(rail.width());
        // Area remembers the collapsed size; ScrollArea's max_height alone
        // cannot expand that old allocation when the tool list is restored.
        ui.set_height(rail.height());
        ui.set_clip_rect(ui.clip_rect().intersect(rail));
        let mut tab = item("tools:tabs", crate::toolbar::ribbon_label(app, &app.ui.tab), "list");
        tab.selected = tucked;
        tab.selection_applicable = Some(
            catalog.as_ref().is_some_and(|catalog| actions(&catalog.root, true).iter().any(|node| node.hints.selection_applicable == Some(true))),
        );
        let head = Rect::from_min_size(
            rail.min,
            vec2(
                if tucked || icons_only { rail.width() } else { rail.width() - touch::target_size() - t.space_4 },
                if tucked { rail.height() } else { touch::target_size() },
            ),
        );
        let tab_response = if tucked {
            let response = touch::edge_tab_at(ui, Id::unique(("tablet", &tab.id)), &tab, head, app.preferences.tablet_tools_right);
            crate::scenario::publish_target("tablet:tools:tabs", head);
            response
        } else {
            button(ui, head, &tab)
        };
        if tab_response.clicked() {
            if tucked {
                value.tucked = false;
                if crate::browser::panel_open(app) {
                    app.start("view.browser");
                }
                if crate::timeline::panel_open(app) {
                    app.start("view.timeline");
                }
            } else {
                value.sheet = Some(Sheet::Tabs);
                value.path.clear();
            }
        }
        if tucked {
            return;
        }
        let hide = Rect::from_min_size(
            if icons_only { pos2(head.left(), head.bottom() + t.space_4) } else { pos2(head.right() + t.space_4, head.top()) },
            vec2(touch::target_size(), touch::target_size()),
        );
        if button(
            ui,
            hide,
            &item(
                "tools:hide",
                tr!(app, "ui.touch.hide_tools"),
                if app.preferences.tablet_tools_right { "panel_dock_right" } else { "panel_dock_left" },
            ),
        )
        .clicked()
        {
            value.tucked = true;
        }
        ui.advance_cursor_after_rect(Rect::from_min_max(rail.min, pos2(rail.right(), head.bottom().max(hide.bottom()) + t.space_8)));
        let Some(catalog) = catalog.as_ref() else { return };
        let Some(tab) = children(&catalog.root).first() else { return };
        if value.section.as_ref().is_some_and(|id| find(tab, id).is_none()) {
            value.section = None;
        }
        let selected = value.section.as_ref().and_then(|id| find(tab, id));
        let scroll = touch::scroll_area()
            .id_salt(("touch_tools", &app.ui.tab, &value.section))
            .max_height((rail.bottom() - ui.cursor().top()).max(0.0))
            .show(ui, |ui| {
                if let Some(section) = selected {
                    touch::card(ui, Id::unique(("touch_section_full", &section.id)), |ui| {
                        let back = item("tools:back", format!("‹ {}", label(section)), "");
                        if touch::action_row(ui, Id::unique("touch_section_back"), &back).clicked() {
                            value.section = None;
                        }
                        render_actions(ui, section, true, false, &mut activated);
                    });
                } else {
                    for section in children(tab) {
                        let all = actions(section, true);
                        if all.is_empty() {
                            continue;
                        }
                        let title = format!("{}  · {} ›", label(section), all.len());
                        if icons_only {
                            touch::icon_column(ui, Id::unique(("touch_section_icons", &section.id)), |ui| {
                                let head = touch::icon_button(
                                    ui,
                                    Id::unique(("touch_section_header", &section.id)),
                                    &item(section.id.as_str(), &title, "dots"),
                                );
                                if ui.clip_rect().contains_rect(head.rect) {
                                    crate::scenario::publish_target(&format!("tablet:section:{}", section.id), head.rect);
                                }
                                if head.clicked() {
                                    value.section = Some(section.id.clone());
                                }
                                render_actions(ui, section, false, true, &mut activated);
                            });
                            ui.add_space(t.space_8);
                            continue;
                        }
                        touch::card(ui, Id::unique(("touch_section", &section.id)), |ui| {
                            let head = touch::section_header(
                                ui,
                                Id::unique(("touch_section_header", &section.id)),
                                &item(section.id.as_str(), title, ""),
                                &label(section),
                                &format!("{} ›", all.len()),
                            );
                            if ui.clip_rect().contains_rect(head.rect) {
                                crate::scenario::publish_target(&format!("tablet:section:{}", section.id), head.rect);
                            }
                            if head.clicked() {
                                value.section = Some(section.id.clone());
                            }
                            render_actions(ui, section, false, false, &mut activated);
                        });
                        ui.add_space(t.space_8);
                    }
                }
            });
        crate::scenario::publish_rect("tablet:tools:scroll", scroll.inner_rect);
    });
    for (rect, id, label, icon, open) in [
        (browser, "view.browser", tr!(app, "ui.touch.browser"), "document_browser", crate::browser::panel_open(app)),
        (history, "view.timeline", tr!(app, "ui.touch.history"), "timeline_1d", crate::timeline::panel_open(app)),
    ] {
        host.area(Id::unique(("touch_disc", id))).fixed_pos(rect.min).constrain(false).show(&ctx, |ui| {
            let row = Item { selected: open, ..item(id, label, icon) };
            let response = touch::corner_disc_at(ui, Id::unique(("tablet", id)), &row, rect);
            crate::scenario::publish_target(&format!("tablet:{id}"), rect);
            if response.clicked() {
                app.start(id);
            }
        });
    }
    if let Some((id, rect)) = activated {
        app.activate_ribbon_node(&ctx, &id, Some(rect));
    }
    store(&ctx, value);
}

fn render_actions(ui: &mut egui::Ui, node: &Node, full: bool, icons_only: bool, activated: &mut Option<(NodeId, Rect)>) {
    for node in actions(node, full) {
        let NodeKind::Action(action) = &node.kind else { continue };
        let row = Item {
            enabled: matches!(action.availability, Availability::Enabled) && !action.busy,
            selected: action.pressed,
            checked: action.checked,
            selection_applicable: node.hints.selection_applicable,
            tip: match &action.availability {
                Availability::Disabled(why) => Some(resolve(why)),
                _ => action.help.as_ref().map(resolve),
            },
            ..item(node.id.as_str(), resolve(action.help.as_ref().unwrap_or(&action.label)), action.icon.as_ref().map_or("", |icon| &icon.0))
        };
        let id = Id::unique(("touch_command", &node.id));
        let response = if icons_only { touch::icon_button(ui, id, &row) } else { touch::action_row(ui, id, &row) };
        if ui.clip_rect().contains_rect(response.rect) {
            crate::scenario::publish_target(&format!("intent:{}", node.id), response.rect);
            if let ActionRef::Command { id, .. } = &action.action {
                crate::scenario::publish_target(&format!("toolbar:{id}"), response.rect);
            }
        }
        if response.clicked() {
            *activated = Some((node.id.clone(), response.rect));
        }
    }
}

fn sheet_rows(app: &SolveApp, sheet: Sheet) -> Vec<Item> {
    match sheet {
        Sheet::Documents => {
            let mut rows = crate::toolbar::file_rows(app);
            rows.push(Item::sep());
            rows.extend(crate::documents::tabs_info(app).into_iter().enumerate().map(|(i, (name, dirty))| Item {
                selected: i == app.docs.active,
                ..item(&format!("document:{i}"), format!("{name}{}", if dirty { " *" } else { "" }), "document_browser")
            }));
            rows.push(Item::sep());
            rows.extend(
                app.docs
                    .views
                    .views()
                    .iter()
                    .map(|view| Item { selected: view.id == app.docs.views.active().id, ..item(&format!("view:{}", view.id), &view.name, "home") }),
            );
            rows.push(item("view:new", tr!(app, "Open another view"), "plus"));
            rows.push(Item { enabled: app.docs.views.len() > 1, ..item("view:close", tr!(app, "design_view.close_view"), "close") });
            rows.push(item("document:close", tr!(app, "Close design"), "close"));
            rows
        }
        Sheet::Tabs => crate::workspace::visible_tabs(app)
            .into_iter()
            .map(|tab| Item {
                selected: app.ui.tab == tab,
                ..item(&format!("tab:{tab}"), crate::toolbar::ribbon_label(app, tab), crate::workspace::tab_icon(tab))
            })
            .collect(),
        Sheet::Workspace => {
            [("design", "ui.touch.design", "ws_design"), ("render", "ui.touch.render", "ws_render"), ("drawing", "ui.touch.drawing", "ws_drawing")]
                .into_iter()
                .map(|(id, label, icon)| Item { selected: workspace(app) == id, ..item(id, app.tr_by_id(label), icon) })
                .collect()
        }
        Sheet::Menu => vec![
            item("preferences", tr!(app, "ui.preferences"), "settings"),
            Item {
                selected: app.preferences.pencil_mode,
                ..item("input_mode", if app.preferences.pencil_mode { tr!(app, "ui.tablet.pencil") } else { tr!(app, "ui.tablet.finger") }, "edit")
            },
            Item { checked: Some(app.preferences.tablet_tools_right), ..item("tools_right", tr!(app, "prefs.tablet_tools_right"), "") },
            Item { checked: Some(app.preferences.tablet_auto_hide_tools), ..item("auto_hide", tr!(app, "prefs.tablet_auto_hide_tools"), "") },
            Item { enabled: crate::toolbar::FileAction::Undo.enabled(app), ..item("undo", tr!(app, "ui.undo"), "undo") },
            Item { enabled: crate::toolbar::FileAction::Redo.enabled(app), ..item("redo", tr!(app, "ui.redo"), "redo") },
        ],
    }
}

fn show_sheet(app: &mut SolveApp, ctx: &egui::Context, state: &mut State) {
    let Some(sheet) = state.sheet else { return };
    let t = Tokens::get();
    let title = match sheet {
        Sheet::Documents => tr!(app, "ui.file"),
        Sheet::Tabs => tr!(app, "ui.touch.tabs"),
        Sheet::Workspace => tr!(app, "ui.change_workspace"),
        Sheet::Menu => tr!(app, "ui.touch.menu"),
    };
    let rows = sheet_rows(app, sheet);
    let mut current = rows.as_slice();
    let mut heading = title.to_owned();
    for key in &state.path {
        if let Some(row) = current.iter().find(|row| &row.id == key) {
            heading.clone_from(&row.label);
            current = &row.children;
        } else {
            state.path.clear();
            break;
        }
    }
    let width = (t.space_24 * 18.0).min((ctx.content_rect().width() - t.space_16 * 2.0).max(touch::target_size()));
    let frame = touch::card_frame(ctx);
    let mut picked = None;
    let mut close = false;
    let modal = Container::new(ctx, Surface::Window).modal(Id::unique("sc_touch_sheet")).frame(frame).show(ctx, |ui| {
        ui.set_width(width);
        ui.horizontal(|ui| {
            ui.heading(&heading);
        });
        if sheet == Sheet::Menu {
            let mut selected = usize::from(state.icons_only);
            if touch::segmented(ui, Id::unique("touch_tool_labels"), &mut selected, &[tr!(app, "ui.touch.labels"), tr!(app, "ui.touch.icons_only")]) {
                state.icons_only = selected == 1;
            }
        }
        if !state.path.is_empty() && touch::action_row(ui, Id::unique("touch_sheet_back"), &item("back", tr!(app, "ui.touch.back"), "")).clicked() {
            state.path.pop();
        }
        let scroll = touch::scroll_area()
            .id_salt(("touch_sheet_scroll", &state.path))
            .max_height((ctx.content_rect().height() - touch::target_size() * 4.0).max(touch::target_size()))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = t.control_border_stroke(t.dialog_rule).width;
                for row in current {
                    if row.is_sep() {
                        ui.add_space(t.space_8);
                        continue;
                    }
                    if row.is_heading() {
                        ui_kit::section_heading(ui, &row.label);
                        continue;
                    }
                    let response = touch::action_row(ui, Id::unique(("touch_sheet_row", &row.id)), row);
                    if ui.clip_rect().contains_rect(response.rect) {
                        crate::scenario::publish_target(&format!("tablet:sheet:{}", row.id), response.rect);
                    }
                    if response.clicked() {
                        if row.children.is_empty() {
                            picked = Some(row.id.clone());
                        } else {
                            state.path.push(row.id.clone());
                        }
                    }
                }
            });
        crate::scenario::publish_rect("tablet:sheet:scroll", scroll.inner_rect);
        close =
            touch::action_button(ui, Id::unique("touch_sheet_close"), &item("close", tr!(app, "ui.touch.close"), ""), touch::ActionStyle::Secondary)
                .clicked();
    });
    if close || modal.should_close() {
        state.sheet = None;
        state.path.clear();
    }
    if let Some(id) = picked {
        state.sheet = None;
        state.path.clear();
        match sheet {
            Sheet::Documents => match id.as_str() {
                "document:close" => {
                    let index = app.docs.active;
                    crate::documents::close(app, index, false);
                }
                "view:new" => {
                    app.home.open = false;
                    crate::design_view_ui::handle(app, ctx, crate::app_bar::TabAction::NewView);
                }
                "view:close" => {
                    let id = app.docs.views.active().id;
                    crate::documents::view_close(app, id);
                }
                _ => {
                    if let Some(index) = id.strip_prefix("document:").and_then(|s| s.parse().ok()) {
                        crate::documents::switch(app, index);
                    } else if let Some(id) = id.strip_prefix("view:").and_then(|s| s.parse().ok()) {
                        app.home.open = false;
                        crate::documents::view_activate(app, id);
                    } else {
                        crate::toolbar::run_file_row(app, &id);
                    }
                }
            },
            Sheet::Tabs => {
                if let Some(tab) = id.strip_prefix("tab:") {
                    app.ui.tab = tab.into();
                    state.section = None;
                }
            }
            Sheet::Workspace => {
                if let Err(error) = crate::workspace::enter(app, &id) {
                    app.set_status(error, true);
                }
            }
            Sheet::Menu => match id.as_str() {
                "preferences" => crate::prefs::open_at(app, 0),
                "input_mode" => app.preferences.pencil_mode = !app.preferences.pencil_mode,
                "tools_right" => app.preferences.tablet_tools_right = !app.preferences.tablet_tools_right,
                "auto_hide" => app.preferences.tablet_auto_hide_tools = !app.preferences.tablet_auto_hide_tools,
                "undo" => crate::toolbar::FileAction::Undo.run(app),
                "redo" => crate::toolbar::FileAction::Redo.run(app),
                _ => {}
            },
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, rect_of};
    use serde_json::json;

    fn harness() -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.tablet_layout = true;
        h.app.set_ui_host(crate::UiHost::Touch);
        if crate::browser::panel_open(&h.app) {
            h.app.start("view.browser");
        }
        if crate::timeline::panel_open(&h.app) {
            h.app.start("view.timeline");
        }
        h.frames(5);
        h
    }
    fn click(h: &mut Harness, name: &str) {
        h.step(&json!({"click":{"handle":name}})).unwrap();
        h.frames(3);
    }

    #[test]
    fn tablet_chrome_keeps_touch_targets_inside_landscape_portrait_and_keyboard_space() {
        let mut h = harness();
        for (width, height) in [(1194, 834), (834, 1194), (744, 507), (320, 301)] {
            h.call("ui.resize", json!({"width":width,"height":height}));
            h.frames(5);
            let screen = h.ctx.content_rect();
            for id in [
                "tablet:header:home",
                "tablet:header:documents",
                "tablet:header:search",
                "tablet:header:menu",
                "tablet:view.browser",
                "tablet:view.timeline",
            ] {
                let r = rect_of(id).unwrap_or_else(|| panic!("missing {id} at {width}x{height}"));
                assert!(screen.contains_rect(r), "{id} {r:?} outside {screen:?}");
                assert!(r.width() >= 48.0 && r.height() >= 48.0, "{id}: {r:?}");
            }
            assert!(h.app.shell.cards.is_empty(), "a vertical rail is not a horizontal ribbon band");
            let tools = h.app.shell.workspace_panels["touch:tools"];
            assert!(crate::shell::covered(&h.app, tools.center()));
            assert!(!tools.intersects(rect_of("tablet:view.browser").unwrap()));
        }
    }

    #[test]
    fn touch_section_uses_live_catalog_and_starts_the_real_sketch_workflow() {
        let mut h = harness();
        click(&mut h, "tablet:section:catalog/model/sketch");
        assert!(state(&h.ctx).section.is_some());
        click(&mut h, "toolbar:sketch.create");
        assert!(h.app.dialog.is_some(), "plane picking starts through the command module");
        assert!(state(&h.ctx).tucked, "the list frees room when a tool starts");
        h.step(&json!({"click":{"plane":"XY"}})).unwrap();
        h.frames(5);
        assert!(h.app.session.active_sketch.is_some());
        assert_eq!(h.app.ui.tab, "SKETCH");
        assert!(state(&h.ctx).section.is_none(), "a contextual tab invalidates the old section");
        if state(&h.ctx).tucked {
            click(&mut h, "tablet:tools:tabs");
        }
        assert!(rect_of("toolbar:sketch.line").is_some());
    }

    #[test]
    fn tool_list_tuck_is_reversible_and_never_toggles_a_closed_browser() {
        let mut h = harness();
        assert!(rect_of("toolbar:sketch.create").is_some());
        click(&mut h, "tablet:tools:hide");
        assert!(state(&h.ctx).tucked);
        click(&mut h, "tablet:tools:tabs");
        assert!(!state(&h.ctx).tucked);
        assert!(!crate::browser::panel_open(&h.app));
        assert!(rect_of("toolbar:sketch.create").is_some());
    }

    #[test]
    fn catalog_pins_and_overflow_have_distinct_ids_but_each_command_appears_once() {
        let mut h = harness();
        let catalog = h.app.ribbon_catalog(&h.ctx).unwrap();
        let tab = children(&catalog.root).first().unwrap();
        for section in children(tab) {
            let rows = actions(section, true);
            let ids: Vec<_> = rows
                .iter()
                .filter_map(|n| {
                    if let NodeKind::Action(a) = &n.kind { if let ActionRef::Command { id, .. } = &a.action { Some(id) } else { None } } else { None }
                })
                .collect();
            assert_eq!(ids.len(), ids.iter().collect::<BTreeSet<_>>().len());
            for pin in actions(section, false) {
                assert!(rows.iter().any(|row| row.id == pin.id));
            }
        }
    }

    #[test]
    fn corner_buttons_stay_above_the_touch_status_line() {
        let mut h = harness();
        h.app.preferences.status_bar = true;
        h.frames(5);
        let bar = h.app.shell.status_bar.unwrap();
        for id in ["tablet:view.browser", "tablet:view.timeline"] {
            assert!(rect_of(id).unwrap().bottom() <= bar.top());
        }
        click(&mut h, "tablet:view.browser");
        assert!(crate::browser::panel_open(&h.app));
        click(&mut h, "tablet:view.browser");
        assert!(!crate::browser::panel_open(&h.app));
    }
    #[test]
    fn scrolling_the_tool_rail_does_not_orbit_or_start_a_model_command() {
        let mut h = harness();
        h.call("ui.resize", json!({"width":744,"height":507}));
        h.app.preferences.pencil_mode = true;
        h.app.preferences.touchscreen_navigation = true;
        h.frames(5);
        let rail = rect_of("tablet:tools").unwrap();
        let start = egui::pos2(rail.center().x, rail.bottom() - 24.0);
        let end = start - egui::vec2(0.0, 140.0);
        let camera = h.app.cam;
        let contact = |phase, pos| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos, force: None };
        let pointer =
            |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![contact(egui::TouchPhase::Start, start), egui::Event::PointerMoved(start), pointer(start, true)]);
        h.frame_with(vec![contact(egui::TouchPhase::Move, end), egui::Event::PointerMoved(end)]);
        h.frame_with(vec![contact(egui::TouchPhase::End, end), pointer(end, false)]);
        h.frames(3);
        assert_eq!(h.app.cam, camera, "a scroll on chrome never reaches camera navigation");
        assert!(h.app.tool.is_none() && h.app.dialog.is_none(), "scrolling never activates the row under the finger");
    }
}
